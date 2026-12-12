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
// The two RSA functions of P4.F1.10 follow llSignRSA (20749-20773) and
// llVerifyRSA (20775-20800). The C# source is not copied.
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
//! The PEM the pin reads is not strict RFC 7468 text: `ImportFromPem` locates
//! the block by its markers and leaves the body's layout alone, so the scan in
//! this module locates it the same way - a begin marker behind the one
//! whitespace character the runtime's scan allows, an end marker the input
//! ends at or a single character or whitespace follows, and an encrypted block
//! counted toward the count. The layouts that reads - a one-line body, any
//! column width, indentation, text around the block - and the ones it refuses
//! are measured on .NET 10.0.15 in `docs/found/Q344.md`, and the recording's
//! PEM-layout cases and marker-round cases pin the pin's own answers for them.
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
//! so the engine's quanta cannot interrupt it either. Two bounds close it, and
//! they bound different quantities: `RSA_KEY_MAX_BYTES` refuses a key argument
//! past 8,192 bytes before anything parses it, on `script.rsa-key-bytes`, which
//! bounds the parse, and `RSA_KEY_MAX_BITS` refuses a parsed key whose modulus
//! is past 4,096 bits, on `script.rsa-key-bits`, which bounds the exponentiation
//! after it. A byte bound alone does not bound the work, because a PEM is
//! compact relative to the key it names. Measured on .NET 10.0.15, a PKCS#8 PEM
//! is 1,703, 3,271, 4,831 and 6,391 bytes at 2,048, 4,096, 6,144 and 8,192 bits
//! and a SubjectPublicKeyInfo PEM is 450, 799, 1,144 and 1,490 for the same four
//! sizes, so the 8,192-byte cap admits every private key to roughly 10,550 bits
//! and every public key to roughly 47,800. Both refusals answer the type's zero,
//! which is what the pin's own catch answers for a PEM it refuses: the pin caps
//! nothing, and a refusal that stopped the script would answer differently from
//! the one it replaces. The measurements are in `docs/found/Q344.md` and the two
//! rows in `docs/LIMITS.md`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroan_diag::{Kind, SCRIPT_RSA_KEY_BITS, SCRIPT_RSA_KEY_BYTES, refuse};
use rsa::pkcs1::{DecodeRsaPrivateKey, DecodeRsaPublicKey};
use rsa::pkcs1v15::Pkcs1v15Sign;
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::traits::PublicKeyParts;
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::borrow::Cow;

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
/// (20754, 20780) and compares the result ordinally to each case label, so an
/// argument the pin accepts is one whose upper-case form is exactly one of the
/// five names. This compares ASCII case-insensitively instead, and the two are
/// not the same test: U+017F LATIN SMALL LETTER LONG S upper-cases to `S`, so
/// the pin accepts `ſha256` and signs with SHA256 while an ASCII comparison
/// refuses it.
///
/// `docs/found/Q344.md` records the scan that settles the difference. It walks
/// all 1,112,064 code points under the invariant, en-US and tr-TR cultures —
/// en-US being the one the oracle and the server set — and finds that no code
/// point's upper-case form changes length, so nothing expands, and that exactly
/// fourteen code points upper-case to one character of a name: the thirteen
/// ASCII ones plus **U+017F**. Taking the preimage of each name character by
/// character then gives sixty inputs the pin accepts, forty of which ASCII case
/// folding also accepts and **twenty it does not** — each of the five names with
/// `ſ` standing for its `S`, in each of the four case variants of the rest.
///
/// [`long_s_to_s`] closes that gap, and the scan makes it the whole of it:
/// mapping U+017F is the only difference between the two tests. The mapping is
/// done on bytes, which is exact because UTF-8 is self-synchronising — `0xC5`
/// can only begin a two-byte sequence whose second byte is in `0x80..=0xBF`, so
/// a `C5 BF` pair in the argument is U+017F and cannot be part of any other
/// character's encoding.
fn lookup_algorithm(name: &[u8]) -> Option<Algorithm> {
    // Only an argument holding a U+017F needs the mapping, so the common path
    // does not allocate. `windows` on a slice shorter than the window yields an
    // empty iterator rather than panicking.
    if name.windows(2).any(|pair| pair == [0xC5, 0xBF]) {
        let mapped = long_s_to_s(name);
        return lookup_algorithm_ascii(&mapped);
    }
    lookup_algorithm_ascii(name)
}

/// `name` with every U+017F replaced by `S`, which is what the pin's
/// `String.ToUpper` does to it and the only non-ASCII upper-casing that reaches
/// a name. Called by [`lookup_algorithm`] only once it has found a `C5 BF` pair,
/// so the result is never built for an argument without one.
fn long_s_to_s(name: &[u8]) -> Vec<u8> {
    let mut mapped = Vec::with_capacity(name.len());
    let mut i = 0;
    while i < name.len() {
        if name[i..].starts_with(&[0xC5, 0xBF]) {
            mapped.push(b'S');
            i += 2;
        } else {
            mapped.push(name[i]);
            i += 1;
        }
    }
    mapped
}

/// The five comparisons, over an argument already known to hold no U+017F.
fn lookup_algorithm_ascii(name: &[u8]) -> Option<Algorithm> {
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

/// The bytes the pin hashes for one `data` argument: `Encoding.UTF8.GetBytes` of
/// the same LSL string, at 20764 for the sign and 20791 for the verify. The shim
/// hands the engine's bytes of that string over unchanged - `pure_string` in
/// `executor.cpp` returns `lua_tolstring` and converts nothing - and a lone
/// surrogate travels as the three-byte UTF-8-style encoding `ED [A0-BF] [80-BF]`
/// that `functions/strings.rs` documents and writes, so the two byte strings
/// differ wherever the argument holds a surrogate unit, lone or paired. .NET's
/// encoder replaces an unpaired unit with U+FFFD, whose own encoding is
/// `EF BF BD`, and `fixtures/script-oracle/strings.txt` records the pin writing
/// exactly those three bytes for `iwInt2Char(55296)` on the chat path, which is
/// the measurement behind the mapping and not an inference from it.
///
/// A high surrogate immediately followed by a low one is the second departure,
/// and the seventh self-review round of 11 December found it: the pin's VM is a
/// C# interpreter that holds an LSL string as a .NET string and concatenates
/// with .NET's `+` (`Op_Concat`, `Interpreter.Actions.cs` 1747-1756), so
/// `iwInt2Char(55296) + iwInt2Char(56832)` is one valid pair inside one string
/// and the encoder writes the four bytes of U+10200, while the engine
/// concatenates the two units' three-byte encodings and hands six bytes over.
/// The mapping joins such a pair - a high whose next three bytes are a
/// well-formed low - into the four bytes of its code point before it maps; a
/// high that is not followed by a low (text behind it, another high, or the end
/// of the argument) stays U+FFFD. The probe at `.scratch/pairprobe` measured
/// the lone control, the pair, the pair behind a letter and two highs on
/// .NET 10.0.15, the recording's own key under both of its PEM encodings, and
/// the recorded case `sign_surrogate_pair` pins the pair's signature end to
/// end; no fixture of the thirty-three sets says a pair over the chat path, so
/// the say-side mapper joins for consistency and no recorded byte moves.
///
/// `ED` alone names no unit: it also leads the valid encodings of
/// U+D000-U+D7FF (`ED 9F 80` is U+D7C0) and invalid sequences besides, so the
/// guard's `0xA0..=0xBF` second-byte test is what limits the mapping to the
/// surrogate range. An `ED` the test does not name maps nothing, which
/// `a_lone_surrogate_hashes_the_bytes_the_pin_writes` asserts with a
/// non-surrogate `ED` datum among its cases. A lone unit maps three bytes to
/// three and a joined pair six to four, so the copy never grows and stays
/// inside `pure_string`'s 1 MiB cap. The shim's `strict_utf8_text` does the
/// same to the say and print records; this is the hashing side of it.
///
/// The return borrows the argument whenever no unit was mapped, which is not the
/// same as the argument holding no `ED`: a truncated unit and an `ED` that names no
/// unit both reach the loop and neither maps anything, and both come back borrowed.
/// `Cow`'s `PartialEq` compares the bytes two sides hold and not which variant
/// each holds, so a test asserting this has to assert the variant.
fn pin_data_bytes(data: &[u8]) -> Cow<'_, [u8]> {
    if !data.contains(&0xED) {
        return Cow::Borrowed(data);
    }
    let mut out = Vec::with_capacity(data.len());
    let mut mapped = false;
    let mut i = 0;
    while i < data.len() {
        if i + 2 < data.len()
            && data[i] == 0xED
            && (0xA0..=0xBF).contains(&data[i + 1])
            && (0x80..=0xBF).contains(&data[i + 2])
        {
            // The unit the three bytes name: `ED` fixes the top nibble at
            // 0xD, so the guard's second-byte test leaves D800-DFFF.
            let unit =
                0xD000 | (((data[i + 1] & 0x3F) as u32) << 6) | ((data[i + 2] & 0x3F) as u32);
            // A high surrogate whose next three bytes are a well-formed low
            // one is the pair the pin's .NET string holds as one code point,
            // and the pin's encoder writes its four UTF-8 bytes; join before
            // mapping, the way `strict_utf8_text` in `executor.cpp` does.
            if unit < 0xDC00 && i + 5 < data.len() && data[i + 3] == 0xED {
                let next =
                    0xD000 | (((data[i + 4] & 0x3F) as u32) << 6) | ((data[i + 5] & 0x3F) as u32);
                if (0xA0..=0xBF).contains(&data[i + 4])
                    && (0x80..=0xBF).contains(&data[i + 5])
                    && next >= 0xDC00
                {
                    let value = 0x10000 + (unit - 0xD800) * 0x400 + (next - 0xDC00);
                    out.push(0xF0 | ((value >> 18) & 0x07) as u8);
                    out.push(0x80 | ((value >> 12) & 0x3F) as u8);
                    out.push(0x80 | ((value >> 6) & 0x3F) as u8);
                    out.push(0x80 | (value & 0x3F) as u8);
                    i += 6;
                    mapped = true;
                    continue;
                }
            }
            out.extend_from_slice(&[0xEF, 0xBF, 0xBD]);
            i += 3;
            mapped = true;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    // An `ED` that names no unit maps nothing, and then `out` holds every byte of
    // the argument in order - it *is* the mapped form - so the argument is borrowed
    // back rather than copied. The caller's borrow claim is about this case as much
    // as about the early return above, and a test that compared only bytes could not
    // tell the two apart.
    if !mapped {
        return Cow::Borrowed(data);
    }
    Cow::Owned(out)
}

/// The digest of `data` for one algorithm, or `None` for `SHA224`, which the
/// pin's runtime does not have. `data` is the engine's bytes of the LSL string
/// and [`pin_data_bytes`] gives the bytes the pin hashes; both RSA entries read
/// the datum through here, so neither can reach a hash without the mapping.
fn digest_of(data: &[u8], algorithm: Algorithm) -> Option<Vec<u8>> {
    let data = pin_data_bytes(data);
    match algorithm {
        Algorithm::Sha1 => Some(hash_with::<Sha1>(&data)),
        Algorithm::Sha224 => None,
        Algorithm::Sha256 => Some(hash_with::<Sha256>(&data)),
        Algorithm::Sha384 => Some(hash_with::<Sha384>(&data)),
        Algorithm::Sha512 => Some(hash_with::<Sha512>(&data)),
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

/// The fixed prefixes of the two markers and the dash run that closes a label.
const PEM_BEGIN: &str = "-----BEGIN ";
const PEM_END: &str = "-----END ";
const PEM_DASHES: &str = "-----";

/// One PEM block the pin's block scan locates: the label between the begin
/// marker's two dash runs, and everything between the two markers, the begin
/// line's own remainder included.
struct PemBlock<'a> {
    label: &'a str,
    body: &'a str,
}

/// The four whitespace characters the runtime's scan allows around a marker:
/// the `" \t\n\r"` of `PemEncoding`'s encoders, checked before a begin marker
/// and after an end marker alike.
const PEM_WHITESPACE: &[u8] = b" \t\n\r";

/// The blocks `text` holds, in the order their begin markers sit.
///
/// `RSA.ImportFromPem` (20763, 20790) does not read PEM the way a strict
/// RFC 7468 reader does. It locates begin markers the way `PemEncoding.Find`
/// does - a marker is `-----BEGIN <label>-----`, recognised only at the start
/// of the input or when the one character before it is a space, a tab, a CR
/// or an LF, with the label running to the next `-----` - pairs each with the
/// exact `-----END <label>-----` that follows it, which need not start a
/// line, and takes everything between the two markers as the body. The end
/// marker must then end the input, hold exactly one further character
/// whatever that character is - the runtime's bound admits a single glued
/// character - or be followed by one of the four whitespace characters above;
/// a block that fails it is not a block, and the scan carries on past it, so
/// a valid block behind it still stands.
/// The body may hold any line width, any indentation and any amount of the
/// four characters [`decode_base64`] strips: what a block means is decided
/// after this scan, by the base64 decode and the label, not here. An unclosed
/// begin marker and a begin marker whose end marker never arrives hold no
/// block. The rules are the runtime's own - `PemEncoding.TryFindCore` of
/// dotnet/runtime `release/10.0`, quoted in `docs/found/Q344.md` - and the
/// scan over ~60 layout variants on .NET 10.0.15 is recorded there with the
/// recording's marker-round cases carrying the pin's answers for the three
/// marker rules.
fn pem_blocks(text: &str) -> Vec<PemBlock<'_>> {
    let mut blocks = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(PEM_BEGIN) {
        let begin = from + at;
        // Advance past this marker's prefix, which is where the runtime
        // resumes when the character before a marker is not whitespace. A
        // marker inside a block's own body is then found as another marker;
        // the runtime reaches the same marker by resuming at the first hyphen
        // of the body instead, and a body that decodes as base64 holds no
        // hyphen at all, so the two agree on what is found. The nested shape
        // is the case the agreement is about: the first hyphen of such a body
        // is the nested marker's own, which does not start "-----END ", so
        // the runtime refuses the wrapper there - "we're not a PreEB, so
        // resume searching there" - and locates the nested block, while this
        // port locates the wrapper too and finds the nested marker as another
        // one. The wrapper is never counted on either side: its body does not
        // decode. The unit test
        // `a_begin_marker_inside_a_block_body_is_found_by_both_sides` pins
        // the four measured shapes and docs/found/Q344.md records the probe
        // behind them.
        from = begin + PEM_BEGIN.len();
        // A marker counts only at the start of the input or when the one
        // character before it is whitespace - not merely when the rest of its
        // line is: text and a space before the marker on one line is the
        // shape the runtime reads and this port used to refuse.
        let bytes = text.as_bytes();
        if begin > 0 && !PEM_WHITESPACE.contains(&bytes[begin - 1]) {
            continue;
        }
        // The label runs to the next dashes; a marker those never close holds
        // no label and no block.
        let label_at = begin + PEM_BEGIN.len();
        let Some(dashes) = text[label_at..].find(PEM_DASHES) else {
            continue;
        };
        let label = &text[label_at..label_at + dashes];
        let body_at = label_at + dashes + PEM_DASHES.len();
        // The block ends at the exact end marker for that label, searched
        // after the begin marker; a `-----END ` that is not this label's is
        // stepped over and becomes part of the body.
        let mut search = body_at;
        while let Some(at) = text[search..].find(PEM_END) {
            let end = search + at;
            let label_at_end = end + PEM_END.len();
            if text[label_at_end..].starts_with(label)
                && text[label_at_end + label.len()..].starts_with(PEM_DASHES)
            {
                // The end marker must end the input, hold exactly one further
                // character whatever it is, or be followed by whitespace. The
                // runtime counts UTF-16 code units here - `ImportFromPem`
                // reads a `ReadOnlySpan<char>` - so one non-ASCII character
                // still holds, its bytes being a single unit. A block that
                // fails is not a block and the scan carries on past it, from
                // the next begin marker the same way it carries on past every
                // other marker, which is what makes a glued `|v2` behind an
                // end marker refuse that block and leave a valid one behind
                // it standing.
                let marker_end = label_at_end + label.len() + PEM_DASHES.len();
                let mut units = text[marker_end..].encode_utf16();
                let holds = match (units.next(), units.next()) {
                    (None, _) => true,
                    (Some(_), None) => true,
                    // The four whitespace characters as UTF-16 code units:
                    // space, tab, CR and LF.
                    (Some(first), Some(_)) => matches!(first, 0x20 | 0x09 | 0x0D | 0x0A),
                };
                if holds {
                    blocks.push(PemBlock {
                        label,
                        body: &text[body_at..end],
                    });
                }
                break;
            }
            search = label_at_end;
        }
    }
    blocks
}

/// The label the runtime knows as the encrypted PKCS#8 block. Its import
/// callback answers no action for it, and `PemKeyHelpers.ImportPem` counts it
/// separately: beside an importable block - in either order - or a second
/// time, it throws the ambiguous-key exception, and alone it throws the
/// encrypted-key one. [`single_candidate`] therefore refuses an argument that
/// holds one at all.
const ENCRYPTED_PRIVATE_KEY: &str = "ENCRYPTED PRIVATE KEY";

/// The four labels a block must carry to count as a key candidate at all.
/// `ENCRYPTED PRIVATE KEY` is not among them; [`ENCRYPTED_PRIVATE_KEY`] is
/// the label the count refuses on, and the runtime source that settles it is
/// quoted in `docs/found/Q344.md`.
fn is_key_label(label: &str) -> bool {
    matches!(
        label,
        "PRIVATE KEY" | "RSA PRIVATE KEY" | "PUBLIC KEY" | "RSA PUBLIC KEY"
    )
}

/// The one block `text` offers as a key, or `None` when the argument holds no
/// key, more than one, or an encrypted block.
///
/// A block counts toward the count when its label is one of the four above or
/// [`ENCRYPTED_PRIVATE_KEY`], and its body base64-decodes. Whether the DER
/// inside is a key is not asked here, and both halves of that are measured:
/// an empty-body block beside a real one raises "The input contains multiple
/// keys", while a block whose body is not base64 at all leaves a real block
/// beside it importing. The count is `PemKeyHelpers.ImportPem`'s, which the
/// runtime source and the recording's encrypted-count cases carry: an
/// importable block beside another importable one, beside or behind an
/// encrypted one in either order, or two encrypted blocks, all throw the
/// ambiguous-key exception, and an encrypted block alone throws the
/// encrypted-key one - every one of them the empty string or the zero the
/// caller's catch answers. The parse below is where a wrong format is
/// refused.
fn single_candidate(text: &str) -> Option<PemBlock<'_>> {
    let mut found: Option<PemBlock<'_>> = None;
    let mut encrypted = false;
    for block in pem_blocks(text) {
        if decode_base64(block.body.as_bytes()).is_none() {
            continue;
        }
        if is_key_label(block.label) {
            if found.is_some() || encrypted {
                return None;
            }
            found = Some(block);
        } else if block.label == ENCRYPTED_PRIVATE_KEY {
            if found.is_some() || encrypted {
                return None;
            }
            encrypted = true;
        }
    }
    if encrypted {
        // The encrypted block alone: the runtime's encrypted-key throw, which
        // the caller's catch turns into the zero it turns every refusal into.
        return None;
    }
    found
}

/// What `RSA.ImportFromPem` (20763, 20790) answers, as two functions and not one
/// enum: a private label gives a key with its public half, a public label gives
/// a public key only, and a PEM the runtime cannot read throws — which the
/// caller's catch turns into `""` or `0`. The four labels are the ones .NET's
/// `ImportFromPem` reads — measured on .NET 10.0.15 over the recording's own
/// pair, and pinned by the recording's four `*_pkcs1_*` cases and the unit
/// test `the_pkcs1_labels_parse_and_answer_what_the_pin_answers`; an encrypted
/// PKCS#8 is not among them, and [`single_candidate`] refuses an argument
/// holding one - beside a key or alone - as the pin's `ImportPem` does.
///
/// The block is located the way the pin locates it - [`pem_blocks`] and
/// [`single_candidate`] - and then the label decides the DER format, as it did
/// under the strict readers this replaced: `PRIVATE KEY` is PKCS#8,
/// `RSA PRIVATE KEY` PKCS#1, and a layout the strict readers refused (a
/// one-line body, a 76-column wrap, an indented body, trailing text behind the
/// end marker's whitespace) is one the pin reads, and so is this.
///
/// The two are separate because `RsaPrivateKey` is 344 bytes here and
/// `RsaPublicKey` 96, and an enum holding both is 344 on every call whether the
/// key it carries is private or public. `clippy::large_enum_variant` is right
/// about that, and the fix is not to box a field but to stop carrying both.
fn import_private(pem: &[u8]) -> Option<RsaPrivateKey> {
    // A PEM is ASCII by construction; the bytes are not decoded here, so a
    // non-UTF-8 argument cannot be a PEM and answers `None` either way.
    let text = std::str::from_utf8(pem).ok()?;
    let block = single_candidate(text)?;
    let der = decode_base64(block.body.as_bytes())?;
    match block.label {
        "PRIVATE KEY" => RsaPrivateKey::from_pkcs8_der(&der).ok(),
        "RSA PRIVATE KEY" => RsaPrivateKey::from_pkcs1_der(&der).ok(),
        // `single_candidate` offers only the four key labels, and the two
        // public ones are not private keys.
        _ => None,
    }
}

/// The public half of what `ImportFromPem` read. `llVerifyRSA` imports the same
/// argument as `llSignRSA` does, so a private PEM verifies as well as signs:
/// a private label parses as the private form and gives the key's public
/// parameters, which is what the pin's `VerifyData` reads off the one key it
/// imported. The two public labels parse as the public forms.
fn import_public(pem: &[u8]) -> Option<RsaPublicKey> {
    let text = std::str::from_utf8(pem).ok()?;
    let block = single_candidate(text)?;
    let der = decode_base64(block.body.as_bytes())?;
    match block.label {
        "PUBLIC KEY" => RsaPublicKey::from_public_key_der(&der).ok(),
        "RSA PUBLIC KEY" => RsaPublicKey::from_pkcs1_der(&der).ok(),
        "PRIVATE KEY" => RsaPrivateKey::from_pkcs8_der(&der)
            .ok()
            .map(|key| key.to_public_key()),
        "RSA PRIVATE KEY" => RsaPrivateKey::from_pkcs1_der(&der)
            .ok()
            .map(|key| key.to_public_key()),
        _ => None,
    }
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

/// The largest modulus this port exponentiates, in bits.
///
/// The byte bound above bounds the argument's text; this bounds the parsed key,
/// and the two are not the same quantity because a PEM is compact relative to
/// the key it names. Measured on .NET 10.0.15: a PKCS#8 PEM is 1,703, 3,271,
/// 4,831 and 6,391 bytes at 2,048, 4,096, 6,144 and 8,192 bits, and a
/// SubjectPublicKeyInfo PEM is 450, 799, 1,144 and 1,490 for the same four, so
/// the 8,192-byte cap admits a private key to roughly 10,550 modulus bits and a
/// public one to roughly 47,800. The exponentiation is superlinear in the
/// modulus, one script thread serves every script in the region and the engine's
/// quanta cannot interrupt a native call, so the byte cap alone does not bound
/// the work a key argument can buy. 4,096 bits admits both key sizes .NET
/// documents and the one the pin's own framework creates at an explicit size
/// (`OpenSim.Framework/Util.cs` 1507, `RSA.Create(2048)`), and it is trippable
/// from inside the byte cap, which is what makes it testable at all. The rows
/// are in `docs/LIMITS.md` and the measurements in `docs/found/Q344.md`.
const RSA_KEY_MAX_BITS: usize = 4096;

/// False when `key`'s modulus is past [`RSA_KEY_MAX_BITS`], reporting the bound
/// hit with the modulus's own bit length as the observed value. Checked after
/// the parse and before the exponentiation: the parse is linear in the argument,
/// which [`key_within_bound`] already bounded, and what follows it is not.
fn key_bits_within_bound(key: &impl PublicKeyParts) -> bool {
    let bits = key.n().bits();
    if bits > RSA_KEY_MAX_BITS {
        refuse(
            SCRIPT_RSA_KEY_BITS,
            Kind::Hard,
            RSA_KEY_MAX_BITS as u64,
            bits as u64,
            "script.rsa",
        );
        return false;
    }
    true
}

/// `llSignRSA` (LSLSystemAPI.cs 20749-20773): the base64 of the PKCS#1 v1.5
/// signature over `data` with the key the PEM names, or the empty string for
/// every answer the pin's catch gives. `data` arrives as the engine's bytes of
/// the LSL string the shim handed over; the pin hashes `Encoding.UTF8.GetBytes`
/// of that same string (20764), which is those bytes everywhere but where the
/// string holds a lone surrogate, and [`pin_data_bytes`] closes the one
/// difference before [`digest_of`] hashes.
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
    if !key_bits_within_bound(&key) {
        return Vec::new();
    }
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

/// `llVerifyRSA` (LSLSystemAPI.cs 20775-20800): 1 when the pin's `VerifyData`
/// answers true, and 0 for a false answer and for every exception its catch
/// swallows — an algorithm the switch does not name, `SHA224`, a PEM it refuses,
/// a signature that will not base64-decode, or a signature the key rejects.
/// The script goes on after any of them. Its `data` argument is hashed through
/// the same [`pin_data_bytes`] the sign takes, at 20791 rather than 20764.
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
    if !key_bits_within_bound(&key) {
        return 0;
    }
    match key.verify(padding, &hashed, &decoded) {
        Ok(()) => 1,
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The one encode trait the label test needs, imported here and not at the
    // module top: the non-test build never calls it.
    use rsa::pkcs8::EncodePrivateKey;

    /// The throwaway 6,144-bit key `a_key_past_the_bit_bound_is_refused_and_reported`
    /// trips, verbatim as .NET 10.0.15 exported it. Generated for this row with
    /// `RSA.Create(6144)` and `ExportPkcs8PrivateKeyPem`, measured there at 4,831
    /// bytes over a 768-byte modulus, and disclosed in `docs/found/Q344.md` beside
    /// the recording's own 2,048-bit pair.
    const WIDE_KEY_PEM: &str = r#"-----BEGIN PRIVATE KEY-----
MIINwgIBADANBgkqhkiG9w0BAQEFAASCDawwgg2oAgEAAoIDAQCuFq1W5Wznuyed
G3qO6Q6QJyKiauK66cmp5E4r5qhXQtfTBM8ZWKOOetnDUy0MNY/ydVkL2HuAEzwz
CdpyOn59DxuUV2DoSL/z+aFiPjP03vnykKN0rkI1Kfb8O0/32heWkdAWpl35J0Lu
SpMhm+5rCsFmoCwolJX9i1F4PT9AtEvrnS89DCAQhSwLYqMo8fZswjY0h/+Vc3Po
U4DLCo8h85MA8fI9tFPQPuJFJYJlArP47DmVWVtdst2TqxlFf7rzQadzz3Wtvicw
PJKC6593hDvreyqvtIt1RspkOqCgupD+bzAG1mxE0f2mIzA7tbIBAvvkXEWtIYZ7
vHVd5dSgjZm/JbUAbyJOq4TGJ/Si+IGiG2Vnx0YDcB7/ZF+LAbaFBjT5/Gqh4JKN
+yFV82nuwrTrS2kzh/zFnqDn++2Undr3MWA/bqt4Xxkfd0dYKHf6lKFHTFUpYhVh
aJeWj4nEtnFpsZXHgTcH/XBnNlQfOb7/b/VO9lfxk3bMxZ8lgLtG53VMJRFEylUm
6moxofARIA7owrSdBm54aXnizsMKxcnKX3LHMeUpvEnxf4pz0pb+a23HiMBV/buG
M3yBmjiLIyDyVA7kgkInPcIHaTEl9FOGxvop7Hz8vh3YFFKk2K0WWVTUdaTysYJ7
mmxE3swcT4jTFyopJ9Y9LwrpLZHpYcGV+5oVcoaYBaM35d6gYJ5MJNxdxfSV3IS/
M521CMU6xvtBtKpwvNW2l9Em0gni3WexfeTm6aTVK551O3Yf4Ft6PulmEypyYcMc
Ut0z/3V+D8+3dMpeDpP2YttQuq/06VO1flmHUgX9YiaiqPFL2Mwf7i7/HpXGu0yV
YbqQmhctC/akBDnFETtorIe4jpcMDv6BDGg+n/ahqP57A+GWJpj5LPaoenliDIkr
HTdFQptqLuQ/qDg7o3FNZmGNi0TeuEJsND0ZcfVYBLp1utKB+qxbVvCK32z9lm/1
5KrY6NNc6sDrflLXVG81YK9R1H5qR5+MiMpm+2vac+Pv0+1iK+kCAwEAAQKCAwAZ
c01CD+Zc9lpzOGoxbFbpsh75GaEt7DHEOZFID796ilYdDm3saa33jXQ6fvVt/IKf
0pIDDlH3xlgdqgoaevy08bl5dVDAhKozU8JJJ4jW+qYV1RlgXH1nYkwuUcl+FY8v
Pv/p38aLPzckuRhLaI1xbrAZfb8W66oF2BE//8w4fGNA/cjDJvulDqMCwxfRS5ZY
Dgh4o4003x0J0PNaO5/zObW7BKQCa1N5dUgFDdfDRqLi+D3u3JJj31tPVEssguDk
4StG3gR5Mvxtq91LcIDuqxFLesUhzMY6je/WuU90T/IUkFK4HS7U3NI1MJ3DjOuK
BFKo7uhsyCLuAf4yjQAJvMnGTQ/qEVU1pROTGJJGJQhml5S6mEJfDEwr0BO7sbNq
PR8PkNxR8A/c2+LiuuQ4uJRUdcDafL3ych9Z6tWvzWgOjVRh0Z8VyOlWVUzD0Z7A
rmvpjXpBw4oWpIDMzQ06CeYIqqKX+Qb/jwiYvjOMIRgQJeD5+z+eHI3Yn+eFRw1c
MWxYD/9mYHbtnaWl4zd1apyAvM4sTzqhnuSdm5d0J3uIM6qImT8xLoPxhcMA1Byy
VBoAtzbNOHRSwkDbEOTouvVbKxVVKCSKc1mN5AVyCPDrDVKUGjAO9Ve8MletGuOT
ec46WlaKJ10NnDAyjAU4HVkdMZ5He+aZuRLN5w06OCk9uVNsrwi9U4Sv0O94nxsZ
YwDZlmOhgB9zFXz5nUz3TL7OnOZa22HmpVqMC9h3N9bd4F+Mklz2FdXht1UsSIy2
pdoA6Pr03Q2sORZ6hgGfNCL9qSqpU5mJo1EoFBMu468OlPQAwsLOYWDDZZRl0QMO
qosoiq1KL5k9LkKT+nov6Pt89McMtazOrtdNhfZedoh8eg5lyiEiAwjl59O8ytuZ
ZC+SZIed57OdM5JQXe2UxgfQaVxMSrknb5N882vNVGp4oCKZhrNmX4tzRtrTb4tq
5SD7noDlreCpqCv8kny1NHVrpScp02ZhpC8rFojWOzIZ9cIoAsBgc6MWiUpEB0UC
ggGBANf1zdAbWCUWrm5/Gdkg7AVtrtr8i7unXJOJDLs05UQ4zlMjoB7r/7jNSTdI
gWE4X+OEBfgxODtbNZt4lRLTeHNVzQzYmNNfxGkdfTUASzlwYdKHKulHA6J8qfcf
TUfdu6ay1zafC4+MJYVu1uHFo77QvQF+BaLm2R5V9Al2gUb35ol8rEs/0Px5PVg1
hLvadAMw+OSWeYpjjrBlqNZgBjmYmgenK4MX0Dpk0NZ72b1LAzkB911O8AO5gT6o
smm96FuqfNB3eUpFef3+SPfH/ey98UDSuNSVmHqVR/rKpLLjc1j4qawVJ1PSYFOK
KPkT2aZGZ3lLLLnWeWDlduJhR1kSQ40bhL62NWnrz3OYbXWCf9qqNj9ftRKCsmmS
v/FjVI9y4Ri8imka2noup0QjWPz/msC/4Jm5R1t/5WofHXU/3DdKwOncMND/ana5
+Kuof0rhFvnCKW+Ptnx/x3JPWbafOLg7H0B+/GviqQ1TirjW4yDYhJ/jE+8Cwyf/
3MSaVwKCAYEAzl2Bt4Guer0nvzehlei7WgKJOCSdnXCE89NarZgTD6g3x7wA7bI/
5u9Yy0UaQ6gKvSaCG1puJdLRSX0qW03zss5Ctl0ssEpWjlPkEGI8ad+KPwYvdVEd
ujHiIsrBB4QaYzBYQiX8Xr1kT2g3IKrrR90wsoD5vmMG9p34vCDly7YnhfKe3CsH
ktS6N+1KbxOE4LeMrCj0iqMt7EH/eYSvmR3B43Zlyqz9hZ/Z/L9XsKOSJFZ7f/zV
PmMEuSw3w8TZ537lw5D0Tpzz4C/mrOgiAYxhLkyOrZ3+GIRelKtCyDZLLdfHzgSV
UDu2CvnqPx6YOaVhGrz/RXZNNl6BV8hfHVe94sWmov4vloCljlOM1v+8zKGoV5Je
CddeuFAWwI/ZLkgZgCKPHifowVwEzBPMVYWFqAY497zBYxdv6dgiXmA5LuJKoVJ2
jsww2Iu1rYl9SpZlxWQ3mzR8Z97YiGMX6u7g7t8yA2gvxfoWo6/LFe6F1BXpHtg0
xy7gOLVXvAO/AoIBgAzAqRym4Lef9UD1JHOb7BQN/AtWanH0WhUkPKo5X2h96kEi
k2wAB6PEC5TGJU22ZIMs4qVbUrS+mBXMMxFfh3dYE7m0eKHSv+htI12j3M1Rg5VJ
AhGwbdiEgAzlvkyGHXSkjuzcy3P4lKaievHuF9NGxEJ4TKDn/N47uSNt6ghkzypD
QHFZHWArUKIK1wG4zqz5kVj+QcMYSe7EsgmmtfdkuYPGLV2aZGNuXJ6txZfV/CS7
pv3NkYLGy4kFsTNpUXVIRgKRa4olPCTxhSGMn8QBG2P2jY+QHebvNcbrfHpL0B3q
4SoWPbJHdAS63dyHfYzCD44sEEIRFi3QnwqTMAFkgLSucVJJtDHDCQcMczpDMIWb
E4T+g9TJ/vsY/VilwvKNmBk72PiH62rXomz1oWWfOmYzbnHlbP9MOCHiIH0x/jEN
qwKkTAWrb3//T13jn1CupgqtmoDJ/b6wVPi9EtEj6deHNjs6xHEie1UcH872cYcZ
Agvm/uBYS2nrRAAgFQKCAYBgq1TUjZ8aR/mSjZDYFImPBJka/6wF0Gu3fE6B+zcS
oo5eticJMfLVT1GdBuXiw5kkOiHAhoAKn9MCRevNkZqTLCP8IXGJs4kQayPuuNXs
EpdEJrWckz8FtdBk0+3Qg4WI6WCuu/SYvMd8mykX2HkW1Pq248wZ73GXnTCjkBWV
c+LX0GuyX0XQ9m21PScdGVupmNIA476KIx6kCdaPKiTH6TSmRRQx+Q9ZxSPsTgXZ
7QXMl+aKcfnCm8fepmQJBPG+i6c+EW0gVk23uzinzqX/a68qbRp5IgWhnoBfzEog
V66n7ujeDS+UwiPoyGF+5+oPNvVh/R7nfx90VJjqciZ8LFn7HPOObtwD+IeVQHY9
UNc0VJXzT9FVctogJQRDeB8YmxW2/HlmevOBgIWOw8d4WG/f4epVwsokjRoTxPd0
lkazO7YSE/sNsYFAL1IP1NQoWIOcD/Isdk3AqpdsbF8L4pLj0xIunmOiriBk1Tih
MXbnfswRct5mYAMRDYHnxSkCggGBAIIOWR1rBygyLViTZCHNUmX9hhWp6IhxstHF
sAJhGYtA7DI1nZLVTHr7FkOqzpQNYFsoLTXerzhFkkkJ3aCQoUA3BFAqAbpaU8oe
Rk0ufScssQdhaGRkZR8wb43cGMd0a9ca6eMzyRr+41xNhejcEoWsinOwn4tLwkIT
fjUCqHRTYAs6LVqeR/XaI3PH453cT0AmrlITOjij7YGCvd9IN67ur9CAe1unGtOv
s09Qr8qE2YKjbCsVmL79BKsLQuvSkFx3qjkNfO1eiHmF2271mpyU9leLgWKlNtZb
tsqRLQeZ3q3i4NP/8mRzScdtuFGdZNeGXonir1H9ca3y5HCAGzP90uWZfsDr/3Ub
8XsMVhaHzxflJK16HBNEsciaonWfMVg7+HAYj4J0dK9Ee64TFMNWxrzDJx9nkOGL
eYPJ/9cyzUci1uorhy79ZrfYkiFrVkKCSO7AZPme/2koS6p1uB1Fe0bP9OaQCBJA
EMkkQDqKsOxBWZl4xyoXgXzQFpd1Ww==
-----END PRIVATE KEY-----
"#;

    /// The generated recording script `tests/rsa_colour.rs` replays, included
    /// here so the unit test can tie its PKCS#1 constants to the blocks the
    /// recorded cases actually ran. The replay checks the recording's digest
    /// and its `script` line against this file; this is the same bytes, read
    /// at compile time the way the replay reads them.
    const RSA_COLOUR_LSL: &str = include_str!("../../../../fixtures/script-oracle/rsa-colour.lsl");

    /// The PEM text the generated script's `string <name> = "..." + "...";`
    /// declaration carries, rebuilt the way the replayed script reads it: the
    /// quoted literals concatenated and their `\n` escapes turned into line
    /// breaks. The declaration is one line and its literals hold only base64,
    /// the marker dashes and `\n`, so splitting on the quote and unescaping
    /// that one sequence is exact; the trailing assertion says so rather than
    /// assuming it.
    fn lsl_pem_declaration(name: &str) -> String {
        let marker = format!("string {name} = ");
        let line = RSA_COLOUR_LSL
            .lines()
            .find(|l| l.contains(&marker))
            .expect("the generated fixture declares the name");
        let rest = line.split_once(&marker).expect("the line matched above").1;
        let rest = rest.trim_end_matches(';');
        // `"lit" + "lit" + ...`: the split puts the literal contents at the
        // odd indices and the `" + "` joins at the even ones, so skip the
        // leading empty piece and step by two from there.
        let parts: Vec<&str> = rest.split('"').collect();
        assert!(
            parts.len() >= 3,
            "the {name} declaration holds no string literals"
        );
        let mut out = String::new();
        for part in parts.iter().skip(1).step_by(2) {
            out.push_str(&part.replace("\\n", "\n"));
        }
        assert!(
            !out.contains('\\'),
            "the {name} declaration holds an escape this reader does not know"
        );
        out
    }

    /// The recording's throwaway 2048-bit pair under the private PKCS#1 label, as
    /// .NET 10.0.15's `ExportRSAPrivateKeyPem` exported it. The unit test below
    /// reads both PKCS#1 labels through the port's public API; the pin's own
    /// answers for the same blocks are the recording's four `*_pkcs1_*` cases,
    /// and `docs/found/Q344.md` records the probe that measured them. The
    /// test's first two assertions rebuild both blocks from the generated
    /// `fixtures/script-oracle/rsa-colour.lsl` and compare them against these
    /// constants, so the unit test and the recorded cases cannot run on
    /// different key bytes.
    const PKCS1_PRIV_PEM: &str = r#"-----BEGIN RSA PRIVATE KEY-----
MIIEpAIBAAKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JL
m3XDsRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL
+VVhEN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJ
yr2N+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V
6/5HRly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVV
jUMWcuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQABAoIBAAXubExkkQ+qVLkw
/OY3FtyMS/fH4+LKf5xlHZ4TGD0DRmyyR7myLzEFqPtHU2PbpANF3ouMJejtrig9
KnCrFFZs8BtMoImaBV14zqgB0mwMM/1u0AdxKxncgJ7qDsx9dmV6vFqMU9ehaAmX
00+1KfbYXi9SDGbJTefuzlbMuRSRrWPpdDfF1A6xEoDX0hlNaLb0DuQ1GdCwFCDu
nXu8cZyHWbHbIV7RwZDlOhSU98fNbfmDBZOsEMTTaVMeS6YyfadS2RppmCz3sw8v
pGjkMAICHn/698IWf+YWLA+RvRfTtfA5eCOYt6WE2v9WiEt69NziSPwq0NLiZ6QR
eQVA8oECgYEA7hUFkrsKG3z7VAu+FMYh66Z/nw6m9rVT8hOCl4Xm8UuvA3llr66B
n8jO0L3YIxWs9lnsc6qwRW/n+676CkhPZpVkN2RCmhaY8SEW3YAwve91+T7ZQS4C
Qxvp2MVSRXrYbxVglS1h6bEE49av08Gb02ZZLie9jUaBEXfUXTP8msMCgYEAtp5U
svyudJIGsMgcEw8rEtD8GmBKwPluMiPRucF7loOiK35AM//IQla2uotJo5XBlEy+
LDi1wPSAM+LPJZZNdtJk8kQDgc6BIebwXoRXx91kAuqoBwwbwFs71AFgNngvzsDu
xvdcj9RDI0+ApijqGm755RbbTdyvStYr/SUAUdECgYEAmcw6rW7mOJukP8bWI9Va
VEBacQWmFflNITQ5SGjXp0ic5kGlzreMRQwTjgUVepSmBv5QIOhCtphz48JFBB9y
K3KWKrI51BCE/D/D5ZLJ6eim7TwMXG68R13g0oelffy9lATbP4LxnWUdI5GsQ77u
SsHzGj3R1VGWTxJ5vTu4EsECgYBhxcNzUPXWU5hhbcIaMjTNjjZrqMJdLy5giezv
lzekDjX1M1MMhBWj7ulGVuzGOJe73pqy8mndNQquvPBLH3258Es7qk52YSmiDRME
h7a3u0CgjyIHI+R3yGDv0QzCHPb7qzAsNqPIHc0USqyGScGNBX2luecQeOchGinT
DsxtAQKBgQC98EKayJQ9GkIsYsFjdUo72sXYjO7TipblC7GJa94CXm95VJwJjDPs
f6K4nqa8GIb91+/7FVfCQq13Jsg98INjHlRasX+UNtExElG6zKofNtJZ2a8uL/SB
dVO9lqnxiCQbQKqq5tCwKtrUuH/aydJOB3e7OrQQnWCX4/1J2E3tMA==
-----END RSA PRIVATE KEY-----"#;

    /// The same pair under the public PKCS#1 label, as .NET 10.0.15's
    /// `ExportRSAPublicKeyPem` exported it.
    const PKCS1_PUB_PEM: &str = r#"-----BEGIN RSA PUBLIC KEY-----
MIIBCgKCAQEAqdYxtRz5lVy+cqKjepXRst1AE2avUjrJvcb1WdPJm9F/U2JLm3XD
sRXJ4W63QGf121hXIdseXUftsUWlYj06D7ZIrwOPmE+zK40Il3PKEv6pekYL+VVh
EN4B0Fa3zowW4LgsnWFxGNX/QwEsxuA+MGaRoyWM2BqnG0gENMb9A0SGRsZJyr2N
+CNZa7CbvrJrrAEqS94UUJHTFQH/lDHTWX25b+kuQZAq5dn8xMZ1VGoWY31V6/5H
Rly0XwI58kTj3zUIbC1YIe8JsLrz9Qfc1zNXk4Xn4vLWnMf2QSCHOEod4sVVjUMW
cuegicWY1SS0GfMBLPKJGKIxLxOfjTIMMwIDAQAB
-----END RSA PUBLIC KEY-----"#;

    /// The bound refuses a key past `RSA_KEY_MAX_BYTES`, and the refusal is
    /// visible: `ferroan_diag::metrics` counts every hit by id, so the test
    /// asserts the answer is the type's zero - which is what the pin's catch
    /// answers for a PEM it refuses - and that the counter for this id climbs
    /// once on the sign call and once on the verify call.
    ///
    /// The per-call counts are what make this test mean anything. The body is
    /// base64 that is not a key, so both answers are the zero with or without
    /// the bound, and asserting only that the counter *appears* lets the sign
    /// call answer for the verify one: deleting `key_within_bound` from
    /// `verify_rsa` and not from `sign_rsa` leaves an "appears" assertion green.
    /// Snapshotting between the two calls does not. The counts are absolute and
    /// therefore sound only because the first assertion below requires this id
    /// to be absent beforehand and the bit-bound test raises a different id, so
    /// no parallel neighbour in this binary can move either.
    #[test]
    fn a_key_past_the_bound_is_refused_and_reported() {
        let before = ferroan_diag::metrics();
        assert!(
            !before.contains("script.rsa-key-bytes"),
            "the counter is process-global and another test raised it"
        );
        let hits = |text: &str| -> Option<u64> {
            text.lines()
                .find(|l| l.starts_with("ferroan_limit_hits_total{limit=\"script.rsa-key-bytes\""))
                .and_then(|l| l.rsplit(' ').next()?.parse().ok())
        };
        let over = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            "A".repeat(RSA_KEY_MAX_BYTES)
        );
        assert!(over.len() > RSA_KEY_MAX_BYTES, "the trip case is not over");
        assert!(sign_rsa(b"data", over.as_bytes(), b"SHA256").is_empty());
        let after_sign = ferroan_diag::metrics();
        assert_eq!(
            hits(&after_sign),
            Some(1),
            "the sign call did not report the byte bound"
        );
        assert_eq!(verify_rsa(b"data", b"", over.as_bytes(), b"SHA256"), 0);
        let after_verify = ferroan_diag::metrics();
        assert_eq!(
            hits(&after_verify),
            Some(2),
            "the verify call did not report the byte bound"
        );
        // Just inside the cap the bound does not fire, so the counter does not
        // climb again for the same call: one over-cap key, one hit.
        let under = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            "A".repeat(RSA_KEY_MAX_BYTES - 256)
        );
        assert!(under.len() <= RSA_KEY_MAX_BYTES, "the control is over");
        assert!(sign_rsa(b"data", under.as_bytes(), b"SHA256").is_empty());
        assert_eq!(hits(&after_verify), hits(&ferroan_diag::metrics()));
    }

    /// A key past [`RSA_KEY_MAX_BITS`] and inside [`RSA_KEY_MAX_BYTES`], so the
    /// bit bound and not the byte bound is what refuses it, and the refusal is
    /// reported: both answers are the type's zero and the counter for
    /// `script.rsa-key-bits` climbs once on the sign call and once on the verify
    /// call, for the reason spelled out in the byte-bound test above. The verify
    /// call does reach the bound rather than stopping earlier: `decode_base64`
    /// of an empty signature is `Some` of nothing, and `import_public` takes
    /// the public half of a private label, so the 6,144-bit fixture is parsed
    /// and `key_bits_within_bound` is what fires.
    ///
    /// The byte-cap assertion is what makes this non-vacuous about *which* bound
    /// fired. Without it a key past both caps would let the byte bound answer for
    /// the bit bound, and the answers would be the zero either way; with it the
    /// fixture is known to be 4,831 bytes against an 8,192-byte cap, so the only
    /// bound that can have refused is the bit one, and the counter is the only
    /// evidence that it did.
    ///
    /// The control - that a key inside both caps is not refused - is not here but
    /// in the replay: `tests/rsa_colour.rs` signs and verifies with the
    /// recording's own 2,048-bit key and compares every said line, so a bound
    /// that refused every key would empty the sixty-seven RSA cases and fail.
    #[test]
    fn a_key_past_the_bit_bound_is_refused_and_reported() {
        let pem = WIDE_KEY_PEM.as_bytes();
        assert!(
            pem.len() <= RSA_KEY_MAX_BYTES,
            "the byte cap would fire first, so this would not test the bit bound"
        );
        let before = ferroan_diag::metrics();
        assert!(
            !before.contains("script.rsa-key-bits"),
            "the counter is process-global and another test raised it"
        );
        let hits = |text: &str| -> Option<u64> {
            text.lines()
                .find(|l| l.starts_with("ferroan_limit_hits_total{limit=\"script.rsa-key-bits\""))
                .and_then(|l| l.rsplit(' ').next()?.parse().ok())
        };
        assert!(sign_rsa(b"data", pem, b"SHA256").is_empty());
        let after_sign = ferroan_diag::metrics();
        assert_eq!(
            hits(&after_sign),
            Some(1),
            "the sign call did not report the bit bound"
        );
        assert_eq!(verify_rsa(b"data", b"", pem, b"SHA256"), 0);
        let after_verify = ferroan_diag::metrics();
        assert_eq!(
            hits(&after_verify),
            Some(2),
            "the verify call did not report the bit bound"
        );
        // The parse happened and the modulus is the width it is measured to be.
        // A PEM that failed to import would answer the zero without ever reaching
        // the bound, so this pair pins the fixture rather than the comparison.
        let imported = import_private(pem);
        assert!(imported.is_some(), "the fixture PEM does not import");
        if let Some(key) = imported {
            assert_eq!(
                key.n().bits(),
                6144,
                "the fixture is not the 6,144-bit key the measurement says"
            );
        }
    }

    /// The two PKCS#1 labels the module doc claims `ImportFromPem` reads, on
    /// both sides, against what the probe measured on .NET 10.0.15 and the
    /// recording now carries: `import_private` parses `RSA PRIVATE KEY` as
    /// PKCS#1 and `import_public` parses `RSA PUBLIC KEY` and the public half
    /// of `RSA PRIVATE KEY`; the sign path answers the signature the PKCS#8
    /// label answers byte for byte - the same key, datum and algorithm under
    /// PKCS#1 v1.5 is deterministic - and the empty string from a public
    /// label, which is what the pin's `SignData` refusal becomes; and both
    /// public forms verify the chained signature 1. The recording's four
    /// `*_pkcs1_*` cases pin the same four answers against the pin itself,
    /// and the first two assertions below tie the constants to the fixture's
    /// own declarations, so both sides run on the same key bytes.
    #[test]
    fn the_pkcs1_labels_parse_and_answer_what_the_pin_answers() {
        // The constants are the fixture's blocks. The recorded cases ran the
        // declarations the generated `.lsl` carries and the replay runs that
        // source, so a drift in either copy - a re-export that reached one
        // side and not the other, a regenerated fixture - would leave this
        // test and the replay green on different key bytes while the claim
        // that the pin answered for *these* blocks stood. Rebuild both
        // declarations from the fixture and compare; the fixture's blocks
        // end with the line break the script's string carries and the
        // constants do not.
        assert_eq!(
            lsl_pem_declaration("privKeyPkcs1"),
            format!("{PKCS1_PRIV_PEM}\n"),
            "PKCS1_PRIV_PEM is not the fixture's privKeyPkcs1 block"
        );
        assert_eq!(
            lsl_pem_declaration("pubKeyPkcs1"),
            format!("{PKCS1_PUB_PEM}\n"),
            "PKCS1_PUB_PEM is not the fixture's pubKeyPkcs1 block"
        );

        // The parse: the private label imports, and the public half of the
        // private label is the same key the public label carries.
        let priv_key = import_private(PKCS1_PRIV_PEM.as_bytes())
            .expect("the PKCS#1 private label does not import");
        assert_eq!(
            priv_key.n().bits(),
            2048,
            "the fixture is not the 2,048-bit key the probe measured"
        );
        let pub_key = import_public(PKCS1_PUB_PEM.as_bytes())
            .expect("the PKCS#1 public label does not import");
        assert_eq!(pub_key.n(), priv_key.n());
        let priv_public = import_public(PKCS1_PRIV_PEM.as_bytes())
            .expect("the private label's public half does not import");
        assert_eq!(priv_public.n(), pub_key.n());

        // The sign side: the private label answers a signature, and the same
        // key under the PKCS#8 label - re-encoded from the imported key -
        // answers the same bytes. A public label answers the empty string,
        // the pin's own refusal for a key with no private half.
        let sig = sign_rsa(b"data", PKCS1_PRIV_PEM.as_bytes(), b"SHA256");
        assert!(!sig.is_empty(), "the PKCS#1 private label did not sign");
        let pkcs8 = priv_key.to_pkcs8_der().expect("re-encode as PKCS#8");
        let pkcs8_pem = pem_of("PRIVATE KEY", pkcs8.as_bytes());
        assert_eq!(
            sign_rsa(b"data", pkcs8_pem.as_bytes(), b"SHA256"),
            sig,
            "the PKCS#8 label answers a different signature than the PKCS#1 one"
        );
        assert!(
            sign_rsa(b"data", PKCS1_PUB_PEM.as_bytes(), b"SHA256").is_empty(),
            "a public label signed on the sign side"
        );

        // The verify side: the chained signature verifies against both public
        // forms, the public block directly and the private block through its
        // public half.
        assert_eq!(
            verify_rsa(b"data", &sig, PKCS1_PUB_PEM.as_bytes(), b"SHA256"),
            1
        );
        assert_eq!(
            verify_rsa(b"data", &sig, PKCS1_PRIV_PEM.as_bytes(), b"SHA256"),
            1
        );
    }

    /// One PEM block: the label between the markers and the DER base64-encoded
    /// under it at 64 columns. The scan in [`pem_blocks`] reads any layout, so
    /// the wrap is the canonical form and not a requirement.
    fn pem_of(label: &str, der: &[u8]) -> String {
        let mut out = format!("-----BEGIN {label}-----\n");
        for chunk in STANDARD.encode(der).as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
            out.push('\n');
        }
        out.push_str(&format!("-----END {label}-----\n"));
        out
    }

    // The byte-exact comparison against the pin is the recording replay in
    // `crates/ferroan-scripting/tests/rsa_colour.rs`, which needs the engine
    // and the fixture PEM the recording names. The unit facts above and the
    // layout scan below parse the 6,144-bit fixture but exponentiate nothing;
    // every one of the tests below is a path the pin answers without a
    // signature, and each would go red on a wrong implementation.

    /// A PEM the runtime cannot read imports nowhere, whatever its bytes: no
    /// block at all, a block whose body decodes to something that is not the
    /// DER its label names, and bytes that are not text all refuse.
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

    /// The layouts the independent review of 10 December asked the port to
    /// read, over the 6,144-bit fixture the bit-bound test holds: the block
    /// scan reads every layout the pin's own `ImportFromPem` reads and refuses
    /// the ones it refuses. Every expectation here is one the probe measured
    /// on .NET 10.0.15 for the matching variant - the tables are in
    /// `docs/found/Q344.md` - and the recording's PEM-layout cases are the
    /// pin's own answers for the same layouts over the 2,048-bit pair.
    #[test]
    fn the_block_scan_reads_the_layouts_the_pin_reads() {
        let lines: Vec<&str> = WIDE_KEY_PEM.lines().collect();
        assert_eq!(lines[0], "-----BEGIN PRIVATE KEY-----");
        let last = lines.last().expect("the fixture is not empty");
        assert_eq!(*last, "-----END PRIVATE KEY-----");
        let body = lines[1..lines.len() - 1].concat();
        assert!(body.len() > 64, "the fixture's body is not multi-line");

        // The layouts the scan reads. The canonical two-line fixture is the
        // control; the one-line body, the 76-column wrap and the indented body
        // are the three the strict readers refused, and text around the block -
        // trailing text and no trailing newline at all - CRLF endings and an
        // indented begin line join them.
        let canonical = WIDE_KEY_PEM;
        assert!(import_private(canonical.as_bytes()).is_some(), "canonical");
        let one_line = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n");
        assert!(
            import_private(one_line.as_bytes()).is_some(),
            "one-line body"
        );
        assert!(
            import_public(one_line.as_bytes()).is_some(),
            "one-line body"
        );
        let mut width76 = String::from("-----BEGIN PRIVATE KEY-----\n");
        for chunk in body.as_bytes().chunks(76) {
            width76.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
            width76.push('\n');
        }
        width76.push_str("-----END PRIVATE KEY-----\n");
        assert!(
            import_private(width76.as_bytes()).is_some(),
            "width-76 body"
        );
        // The review's table carries one more row the fixtures never covered:
        // the key with no newline after the end marker, which the pin signs.
        // The scan asks nothing of the text after the block, so it reads this
        // one too.
        let no_trailing = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----");
        assert!(
            import_private(no_trailing.as_bytes()).is_some(),
            "no trailing newline"
        );
        let indented_body: String = lines[1..lines.len() - 1]
            .iter()
            .map(|l| format!("  {l}\n"))
            .collect();
        let indented =
            format!("-----BEGIN PRIVATE KEY-----\n{indented_body}-----END PRIVATE KEY-----\n");
        assert!(
            import_private(indented.as_bytes()).is_some(),
            "indented body"
        );
        let trailing = format!("{one_line}trailing text after the block\n");
        assert!(
            import_private(trailing.as_bytes()).is_some(),
            "trailing text"
        );
        let leading = format!("text before\n{one_line}");
        assert!(
            import_private(leading.as_bytes()).is_some(),
            "text on its own line"
        );
        let crlf = one_line.replace('\n', "\r\n");
        assert!(
            import_private(crlf.as_bytes()).is_some(),
            "CRLF line endings"
        );
        let all_indented = format!("  {one_line}");
        assert!(
            import_private(all_indented.as_bytes()).is_some(),
            "indented begin line"
        );

        // The refusals. Two blocks in one argument are the runtime's "The
        // input contains multiple keys"; an empty-body block counts toward
        // that count while a block whose body is not base64 at all does not,
        // which is the one pair of answers that looks backwards until the
        // probe's tables are read.
        let two = format!("{one_line}{one_line}");
        assert!(import_private(two.as_bytes()).is_none(), "two blocks");
        assert!(import_public(two.as_bytes()).is_none(), "two blocks");
        let junk_then_real =
            format!("-----BEGIN PRIVATE KEY-----\n####\n-----END PRIVATE KEY-----\n{one_line}");
        assert!(
            import_private(junk_then_real.as_bytes()).is_some(),
            "a block whose body is not base64 does not count"
        );
        let empty_then_real =
            format!("-----BEGIN PRIVATE KEY-----\n-----END PRIVATE KEY-----\n{one_line}");
        assert!(
            import_private(empty_then_real.as_bytes()).is_none(),
            "an empty-body block counts, and the pair refuses"
        );

        // The end marker must be the begin label's, and the label must be one
        // of the four.
        let mismatched_end =
            format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PUBLIC KEY-----\n");
        assert!(
            import_private(mismatched_end.as_bytes()).is_none(),
            "mismatched end marker"
        );
        let unknown_label = one_line.replace("PRIVATE KEY", "CERTIFICATE");
        assert!(
            import_private(unknown_label.as_bytes()).is_none(),
            "unknown label"
        );

        // Text glued to the begin marker's own line is not the one whitespace
        // character the scan allows before it - text and a space on the same
        // line is, and the marker-rule test below carries both halves. A
        // marker whose own closing dash run never comes reads a label that
        // runs on to the end marker's dashes and absorbs the body, so what it
        // holds is no key label; the extra-dashes marker closes at its own
        // first dash run and leaves the rest to a body that is not base64.
        let same_line = format!("text before{one_line}");
        assert!(
            import_private(same_line.as_bytes()).is_none(),
            "text before the marker"
        );
        let unclosed = format!("-----BEGIN PRIVATE KEY\n{body}\n-----END PRIVATE KEY-----\n");
        assert!(
            import_private(unclosed.as_bytes()).is_none(),
            "unclosed begin marker"
        );
        let extra_dashes =
            format!("-----BEGIN PRIVATE KEY--------\n{body}\n-----END PRIVATE KEY-----\n");
        assert!(
            import_private(extra_dashes.as_bytes()).is_none(),
            "extra dashes"
        );

        // A body holding a vertical tab, a form feed or an NBSP refuses: the
        // four characters the scan's decode strips are a space, a tab, a CR
        // and an LF, and the other three are measured refusals on .NET.
        for other in ['\u{b}', '\u{c}', '\u{a0}'] {
            let mid = body.len() / 2;
            let poisoned = format!(
                "-----BEGIN PRIVATE KEY-----\n{}{other}{}\n-----END PRIVATE KEY-----\n",
                &body[..mid],
                &body[mid..]
            );
            assert!(
                import_private(poisoned.as_bytes()).is_none(),
                "a {other:?} in the body refuses"
            );
        }
    }

    /// The marker and count rules of the independent review of 11 December:
    /// the one character allowed before a begin marker, what the end marker
    /// may be followed by, and the encrypted block's place in the count. Every
    /// expectation here is one the .NET 10.0.15 probe measured for the
    /// matching recorded case - `sign_prefixed_marker`,
    /// `sign_cr_before_marker`, `sign_glued_before_marker`,
    /// `sign_glued_after_end`, `sign_glued_one_after_end`,
    /// `sign_glued_block_then_valid`, `sign_encrypted_plus_key`,
    /// `sign_key_plus_encrypted`, `sign_two_encrypted` and
    /// `sign_encrypted_only`. The first eight are recorded on the verify
    /// side too; the two encrypted-alone shapes are sign-side only, because
    /// every import refusal answers 0 through `llVerifyRSA`'s catch, so a
    /// twin there would record the same 0 the side's existing refusals
    /// already record. `docs/found/Q344.md` records the runtime source and
    /// the probe behind each. The two non-ASCII glued-character expectations
    /// are probe-only:
    /// the runtime counts UTF-16 code units after the end marker, and the
    /// recording keeps its cases ASCII.
    #[test]
    fn the_marker_rules_and_the_encrypted_count_are_the_runtime_s() {
        let lines: Vec<&str> = WIDE_KEY_PEM.lines().collect();
        let body = lines[1..lines.len() - 1].concat();
        let one_line = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n");
        let tight = one_line
            .strip_suffix('\n')
            .expect("the one-line layout ends in a newline")
            .to_string();
        let encrypted = one_line.replace("PRIVATE KEY", "ENCRYPTED PRIVATE KEY");
        assert!(
            encrypted.starts_with("-----BEGIN ENCRYPTED PRIVATE KEY-----")
                && encrypted.ends_with("-----END ENCRYPTED PRIVATE KEY-----\n"),
            "the relabelled block is not the encrypted shape"
        );

        // The one character before the marker: whitespace imports, text
        // glued to the marker refuses. The runtime checks the single code
        // unit before the marker against " \t\n\r", so a space, a tab, a CR
        // and an LF all import and anything else does not.
        for lead in ["key: ", "  key: ", " ", "\r", "\t", "\n", "text\n"] {
            assert!(
                import_private(format!("{lead}{one_line}").as_bytes()).is_some(),
                "a {lead:?} before the marker imports"
            );
        }
        for lead in ["key:", "text before", "x"] {
            assert!(
                import_private(format!("{lead}{one_line}").as_bytes()).is_none(),
                "glued {lead:?} before the marker refuses"
            );
        }

        // After the end marker: the input ends, exactly one further code unit
        // remains whatever it is, or whitespace follows. A refused block is no
        // block and the scan carries on past it, so the valid twin behind it
        // still stands.
        assert!(
            import_private(tight.as_bytes()).is_some(),
            "no trailing newline"
        );
        assert!(
            import_private(format!("{tight}|").as_bytes()).is_some(),
            "one glued character imports"
        );
        assert!(
            import_private(format!("{tight}é").as_bytes()).is_some(),
            "one glued non-ASCII character imports: the runtime counts UTF-16 code units"
        );
        assert!(
            import_private(format!("{tight}|v2").as_bytes()).is_none(),
            "two glued characters refuse"
        );
        assert!(
            import_private(format!("{tight}é2").as_bytes()).is_none(),
            "two glued code units refuse"
        );
        assert!(
            import_private(format!("{tight}|v2\n{one_line}").as_bytes()).is_some(),
            "the scan carries on past a refused block"
        );
        assert!(
            import_private(format!("{one_line}|v2").as_bytes()).is_some(),
            "text behind the end marker's newline imports"
        );

        // The encrypted count: an encrypted block with a base64 body counts
        // beside a key in either order, twice over, and alone; one whose body
        // is not base64 does not count.
        assert!(
            import_private(format!("{encrypted}{one_line}").as_bytes()).is_none(),
            "an encrypted block beside a key refuses"
        );
        assert!(
            import_private(format!("{one_line}{encrypted}").as_bytes()).is_none(),
            "a key beside an encrypted block refuses"
        );
        assert!(
            import_public(format!("{encrypted}{one_line}").as_bytes()).is_none(),
            "the pair refuses on the public import too"
        );
        assert!(
            import_private(format!("{encrypted}{encrypted}").as_bytes()).is_none(),
            "two encrypted blocks refuse"
        );
        assert!(
            import_private(encrypted.as_bytes()).is_none(),
            "an encrypted block alone refuses"
        );
        let empty_encrypted =
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\n-----END ENCRYPTED PRIVATE KEY-----\n";
        assert!(
            import_private(format!("{empty_encrypted}{one_line}").as_bytes()).is_none(),
            "an empty encrypted body counts, as an empty body always does"
        );
        let junk_encrypted =
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\n####\n-----END ENCRYPTED PRIVATE KEY-----\n";
        assert!(
            import_private(format!("{junk_encrypted}{one_line}").as_bytes()).is_some(),
            "an encrypted block whose body is not base64 does not count"
        );
    }

    /// A begin marker inside a block's own body: the shape where the two
    /// scan resumes differ and the found sets still agree. The runtime takes
    /// the first hyphen after the begin marker's dashes and, unless it starts
    /// `-----END `, refuses the wrapper and resumes at that hyphen - the
    /// nested marker's own, base64 holding none - so it locates the nested
    /// block and `ImportPem` counts it. This port resumes at the marker's
    /// prefix, locates the wrapper too, finds the nested marker as another
    /// marker, and never counts the wrapper, its body not decoding. The four
    /// answers are the pin's, measured on .NET 10.0.15 by the probe at
    /// `.scratch/nestprobe`; docs/found/Q344.md records the round and the
    /// rejection of the finding that claimed a divergence here.
    #[test]
    fn a_begin_marker_inside_a_block_body_is_found_by_both_sides() {
        let lines: Vec<&str> = WIDE_KEY_PEM.lines().collect();
        assert_eq!(
            lines[0], "-----BEGIN PRIVATE KEY-----",
            "the constant's head"
        );
        assert_eq!(
            lines[lines.len() - 1],
            "-----END PRIVATE KEY-----",
            "the constant's tail"
        );
        let body = lines[1..lines.len() - 1].join("\n");
        let open = "-----BEGIN CERTIFICATE-----\n";
        let close = "-----END CERTIFICATE-----\n";

        // The finding's shape: the nested block preceded by a line break,
        // its end marker followed by a newline. The pin signs with the
        // control's exact signature.
        let nested_direct = format!("{open}{WIDE_KEY_PEM}{close}");
        assert!(
            import_private(nested_direct.as_bytes()).is_some(),
            "a nested key after a line break imports: the runtime refuses the wrapper at the first hyphen and finds the nested block"
        );

        // Base64 body lines before the nested block: base64 holds no
        // hyphen, so the first hyphen in the body is still the nested
        // marker's and the trace is the same.
        let with_body = format!("{open}{body}\n{WIDE_KEY_PEM}{close}");
        assert!(
            import_private(with_body.as_bytes()).is_some(),
            "a nested key behind base64 body lines imports"
        );

        // A clean certificate - valid base64 body, no nested marker - with
        // the key block after its end marker: the certificate is a block
        // the runtime locates, a label the count skips, and the key behind
        // it imports.
        let clean_cert = format!("{open}{body}\n-----END CERTIFICATE-----\n{WIDE_KEY_PEM}");
        assert!(
            import_private(clean_cert.as_bytes()).is_some(),
            "the key behind a clean certificate imports, the certificate skipped in the count"
        );

        // The nested marker glued to text: the one preceding character is
        // not whitespace, so neither the runtime's one-character rule nor
        // the port's precursor check recognises it, and the wrapper's body
        // is not base64. Both sides find no key.
        let glued = format!("{open}key{WIDE_KEY_PEM}{close}");
        assert!(
            import_private(glued.as_bytes()).is_none(),
            "a glued nested marker refuses: NoPemFound on the pin, no candidate here"
        );

        // The end-to-end answer, anchored to the reference rather than to
        // the code under test: the literal is the pin's own - .NET 10.0.15
        // signing "nested data" over this file's PKCS1_PRIV_PEM key with
        // SHA256 and PKCS#1 v1.5, measured by the probe at
        // `.scratch/sigprobe`, whose log also shows the same key answering
        // the same bytes under the recording's PKCS#8 encoding and on a
        // second PKCS#1 call: PKCS#1 v1.5 signing is deterministic, as the
        // recording's repeat case already establishes. A shared extraction
        // or signing bug on both port paths cannot answer the literal. The
        // nested block needs its newline: the constant carries no trailing
        // one, and without it the wrapper's dashes would glue two characters
        // behind the end marker, which the trailing rule refuses on both
        // sides. The scan constant above - the 6,144-bit key the bound test
        // trips, importable and not signable - is why the sign comparison
        // runs on the pkcs1 label test's control.
        const NESTED_SIG: &[u8] = b"as8nzEP5Vs6ADlir+sfrc7UyVG1S48otapdcT24Nm1LPuBOHQ0GsQIsTRJRyWHqBqEZQHL4XYqtRaMOeoJ8nIcqNmxtZlUfQ8kY2BhfcPjTRKKdIe4MFcOCInpm6g3ihLIFFsime1JN1F0tCwKjb5QP7gb0Znef5AElLdfv3+Lp2tuiVqb9Qg5/jdT6N0dLZH3GwKQQc+XCm+8Ib8i2vGX9i7Q3lR0cTQf5tu1Hd10FmrXIfZJETgRFHQZhV8+sgDkud9BcRgk/ArBhSESyigge97yiXLEFqQK+ZSZLsVKZuzf5QWY05ev0qikflmD4aJWw/4NudBhJvdXwwsnSteQ==";
        let nested_pkcs1 = format!("{open}{PKCS1_PRIV_PEM}\n{close}");
        assert_eq!(
            sign_rsa(b"nested data", nested_pkcs1.as_bytes(), b"SHA256").as_slice(),
            NESTED_SIG,
            "the nested shape answers the pin's measured signature for this key and data"
        );
        assert_eq!(
            sign_rsa(b"nested data", PKCS1_PRIV_PEM.as_bytes(), b"SHA256").as_slice(),
            NESTED_SIG,
            "the bare key answers the same literal"
        );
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
    /// matches, which is what the pin's `ToUpper` plus `default` arm does. The
    /// one non-ASCII input the pin does take is U+017F, and
    /// [`the_long_s_form_of_every_name_is_accepted`] below covers it.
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

    /// U+017F LATIN SMALL LETTER LONG S in UTF-8. Written as bytes rather than
    /// as a character so nothing depends on a non-ASCII literal surviving a
    /// copy, and the probe that measured the mapping keeps its source pure
    /// ASCII for the same reason.
    const LONG_S: &[u8] = &[0xC5, 0xBF];

    /// The five names as the two switches spell them. Each begins with the one
    /// letter the scan found U+017F can stand for, and each has exactly two
    /// letters after it, which is why there are four case variants per name.
    const NAMES: [&[u8]; 5] = [b"SHA1", b"SHA224", b"SHA256", b"SHA384", b"SHA512"];

    /// The algorithm each name in [`NAMES`] is, in the same order.
    const NAMES_ALGORITHMS: [Algorithm; 5] = [
        Algorithm::Sha1,
        Algorithm::Sha224,
        Algorithm::Sha256,
        Algorithm::Sha384,
        Algorithm::Sha512,
    ];

    /// The twenty inputs the pin accepts and an ASCII comparison refuses, which
    /// is the whole of the difference between the two tests: each name with
    /// U+017F standing for its `S`, in each of the four case variants of the two
    /// letters after it. The scan is in `docs/found/Q344.md`, and it measured
    /// that no other code point reaches a name, so there is no twenty-first.
    ///
    /// Every assertion here goes red if the mapping in [`lookup_algorithm`] is
    /// removed, because all twenty then answer `None`. It also goes red if the
    /// mapping over-reaches, which [`the_long_s_mapping_takes_nothing_else`]
    /// covers from the other side.
    #[test]
    fn the_long_s_form_of_every_name_is_accepted() {
        let mut accepted = 0;
        for (name, expected) in NAMES.iter().zip(NAMES_ALGORITHMS.iter()) {
            for first in *b"Hh" {
                for second in *b"Aa" {
                    let mut input = Vec::with_capacity(name.len());
                    input.extend_from_slice(LONG_S);
                    input.push(first);
                    input.push(second);
                    input.extend_from_slice(&name[3..]);
                    let context = format!("{input:?} should upper-case to {name:?}");
                    assert_eq!(lookup_algorithm(&input), Some(*expected), "{context}");
                    // Both switches go through the one comparison, so both must
                    // take it. The sign switch does not name SHA224, which makes
                    // that the only one of the twenty it refuses.
                    assert_eq!(verify_algorithm(&input), Some(*expected), "{context}");
                    assert_eq!(
                        sign_algorithm(&input),
                        if *expected == Algorithm::Sha224 {
                            None
                        } else {
                            Some(*expected)
                        },
                        "{context}"
                    );
                    accepted += 1;
                }
            }
        }
        assert_eq!(accepted, 20, "the scan measured twenty divergent inputs");
    }

    /// The mapping takes U+017F and nothing else. Every input here is one the
    /// scan's whole-string stage measured as refused by both tests: U+017F where
    /// the name has no `S`, a stray lead byte that is not U+017F, the
    /// look-alikes (sharp s, the st ligature, both fullwidth letters, the kelvin
    /// sign), and the plain refusals. A byte-level mapping is only safe because
    /// no other code point's UTF-8 encoding contains a `C5 BF` pair, which the
    /// scan's stage 1 establishes over all 1,112,064 code points; the stray-byte
    /// cases below are what that would look like if it did not hold.
    #[test]
    fn the_long_s_mapping_takes_nothing_else() {
        let refused: &[&[u8]] = &[
            // U+017F alone, after a name, and at both ends of one.
            b"\xC5\xBF",
            b"SHA1\xC5\xBF",
            b"\xC5\xBFsha256\xC5\xBF",
            // A stray lead byte with no continuation is not U+017F, and a
            // truncated tail must not be mapped either.
            b"\xC5HA256",
            b"SHA256\xC5",
            b"SHA256\xC5\xBF\xBF",
            // The look-alikes: none upper-cases into a name.
            "\u{00DF}ha256".as_bytes(),
            "\u{FB06}ha256".as_bytes(),
            "\u{FF33}HA256".as_bytes(),
            "\u{FF53}ha256".as_bytes(),
            "\u{212A}SHA256".as_bytes(),
            "\u{00DF}".as_bytes(),
            // The plain refusals, restated so this test stands on its own.
            b"SHA255",
            b"SHA-256",
            b"SHA 256",
            b"SHA256 ",
            b" SHA256",
            b"SHA2562",
            b"SHA25",
            b"",
            b"z",
            b"MD5",
        ];
        for input in refused {
            assert_eq!(lookup_algorithm(input), None, "{input:?}");
            assert_eq!(sign_algorithm(input), None, "{input:?}");
            assert_eq!(verify_algorithm(input), None, "{input:?}");
        }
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

    /// The one place the engine's bytes and the pin's differ: a lone surrogate.
    /// [`digest_of`] is the seam both RSA entries read the datum through, so the
    /// wiring is checked there rather than by signing, which would need a key
    /// this module does not hold; the recording's two `sign_lone_surrogate*`
    /// cases are the pin's own answer for it. Each assertion below is an edge of
    /// the mapping - a unit mapped wherever it sits, two in a row, the argument's
    /// tail, a truncated unit and an `ED` that names no unit, all left alone, and
    /// a datum with none borrowed rather than copied.
    #[test]
    fn a_lone_surrogate_hashes_the_bytes_the_pin_writes() {
        let lone = [0xED, 0xA0, 0x80];
        let replacement = [0xEF, 0xBF, 0xBD];
        assert_eq!(&*pin_data_bytes(&lone), replacement.as_slice());
        assert_eq!(
            &*pin_data_bytes(b"a\xED\xA0\x80b"),
            b"a\xEF\xBF\xBDb".as_slice()
        );
        assert_eq!(
            &*pin_data_bytes(b"x\xED\xA0\x80"),
            [b'x', 0xEF, 0xBF, 0xBD].as_slice()
        );
        // Two units in a row, neither of them a pair: a high followed by
        // another high, each alone, maps to two replacements. The joined
        // shape - a high whose next three bytes are a well-formed low - is
        // the pair case, and `a_surrogate_pair_hashes_the_joined_bytes_the_pin_writes`
        // holds it.
        assert_eq!(
            &*pin_data_bytes(&[0xED, 0xA0, 0x80, 0xED, 0xA1, 0x80]),
            [0xEF, 0xBF, 0xBD, 0xEF, 0xBF, 0xBD].as_slice()
        );
        // `Cow`'s `PartialEq` compares the bytes the two sides hold and not which
        // variant each holds, so an `assert_eq!` against `Cow::Borrowed` is also
        // satisfied by an `Owned` result and would not notice a mapping that always
        // copied. The borrow is the claim here, so it is asserted as a variant, and
        // the content is still compared beside it.
        for datum in [&b"\xED\xA0"[..], &b"\xED\x9F\x80"[..], &b""[..]] {
            let got = pin_data_bytes(datum);
            assert!(
                matches!(got, Cow::Borrowed(_)),
                "a datum with no lone surrogate is borrowed, not copied: {datum:?}"
            );
            assert_eq!(&*got, datum);
        }
        for algorithm in [
            Algorithm::Sha1,
            Algorithm::Sha256,
            Algorithm::Sha384,
            Algorithm::Sha512,
        ] {
            assert_eq!(
                digest_of(&lone, algorithm),
                digest_of(&replacement, algorithm),
                "{algorithm:?}"
            );
        }
        assert_eq!(digest_of(&lone, Algorithm::Sha224), None);
    }

    /// A high surrogate immediately followed by a low one is one code point to
    /// the pin's encoder and two replacement characters to a per-triple
    /// mapping: the pin's VM holds an LSL string as a .NET string and
    /// concatenates with .NET's `+`, so the pair is valid inside it and
    /// `GetBytes` writes its four bytes, while the engine hands the two units'
    /// three-byte encodings over. The literals are the probe's own -
    /// `.scratch/pairprobe`, log `.scratch/logs/q344-pairprobe.log`, measured
    /// on .NET 10.0.15 over the recording's key under both of its PEM
    /// encodings, with the recording's `sign_lone_surrogate` answer as the
    /// probe's self-check - and `sign_surrogate_pair` in the recording pins
    /// the pair end to end.
    #[test]
    fn a_surrogate_pair_hashes_the_joined_bytes_the_pin_writes() {
        // The engine's bytes of `iwInt2Char(55296) + iwInt2Char(56832)`:
        // D800 and DE00, one unit at a time.
        let pair = [0xED, 0xA0, 0x80, 0xED, 0xB8, 0x80];
        // U+10200, the four bytes the pin's encoder writes for the pair.
        let joined = [0xF0, 0x90, 0x88, 0x80];
        assert_eq!(&*pin_data_bytes(&pair), joined.as_slice());
        // The join is a copy, not the borrow: a mapped pair was written.
        assert!(matches!(pin_data_bytes(&pair), Cow::Owned(_)));
        // Text behind the pair: the join stops at the pair's six bytes.
        let mut pair_text = pair.to_vec();
        pair_text.push(b'x');
        assert_eq!(
            &*pin_data_bytes(&pair_text),
            [0xF0, 0x90, 0x88, 0x80, b'x'].as_slice()
        );
        // Two highs: the second unit is not a low, so neither joins and each
        // maps alone, as the lone-unit test's two-units case holds.
        let two_highs = [0xED, 0xA0, 0x80, 0xED, 0xA1, 0x80];
        assert_eq!(
            &*pin_data_bytes(&two_highs),
            [0xEF, 0xBF, 0xBD, 0xEF, 0xBF, 0xBD].as_slice()
        );
        // A lone low, with no high in front of it, maps alone as before.
        assert_eq!(
            &*pin_data_bytes(&[0xED, 0xB0, 0x80]),
            [0xEF, 0xBF, 0xBD].as_slice()
        );
        // A high at the end of the argument has no next three bytes to pair
        // with and stays U+FFFD.
        assert_eq!(
            &*pin_data_bytes(b"z\xED\xA0\x80"),
            [b'z', 0xEF, 0xBF, 0xBD].as_slice()
        );
        // The digest is the joined bytes' digest, per algorithm.
        for algorithm in [
            Algorithm::Sha1,
            Algorithm::Sha256,
            Algorithm::Sha384,
            Algorithm::Sha512,
        ] {
            assert_eq!(
                digest_of(&pair, algorithm),
                digest_of(&joined, algorithm),
                "{algorithm:?}"
            );
        }
        // The end-to-end answers, anchored to the probe's measured literals
        // over this file's PKCS1_PRIV_PEM control key - the probe shows the
        // recording's PKCS#8 encoding answering the same bytes for every
        // shape, and a shared extraction or signing bug on both port paths
        // cannot answer the literal.
        const PAIR_SIG: &[u8] = b"lW2ndXsxvx9RXtkOCJR1cALQjkHjCbqXV0jfP64WLggOJ74Hkn6pJoyROpk1RQ/Zp0eujxpS+UDKC83A6fNoVxCXPjGd3R/QGsRK5CNtD0JnS7FuKPcO9Uo1zQ83A+P6zpTfud4C98Re0H1OwMgYDnG7OVJw0KcpByg9VMNw+HPaXsOhRCenk0o/tcQeu/P3goiGdLV760MAJ1MmRVzDAaXL9qDeJeAxWXGBzK5px+EvJGea4shIHuitS3zzM/TtcXPdf0ua75HX8KkReCO+IaMJ9S+hlm5/dR3cBZ7DRM9qexZbrFj2q5gewkQi35+e5IfzH+SiWGzv7gaJtSv/Lw==";
        const PAIR_TEXT_SIG: &[u8] = b"otlTWQ1txYnCp9CIBeIP3cNcyfEkQgxfpQsMnfCWSDGgGIgHbo4Dq0EbTW7m5BCc7V6l73zcwYoWjouCukhCoCLPhkQvUiNVuW1jPdLXnIEhqHqoatL4grgLeXTsMZ27LxreLuGv/HH3e5ixmLPZ9haLCI2EAvGlTdltCFrXiZqJ/ME8KRpQo6AejBAB9qHMoroUlHf6ch+eHa9i1rxaUcj8bB0c447mmcRTUGPS97SyitiWHkTMPNm1RKKJBCaIQlp10vZhqm759sQ2K/oxDhqwEAqe1jQe/OMaEbJb9LOGNOsFlKnRC/LzY4zIgB1Lvk9b/CT5OemEK5M4jtNlsQ==";
        const TWO_HIGHS_SIG: &[u8] = b"WNNl2bORPweZ0BQqsZhGcneKtRFDEI5V6AYROFx8livocjsRsNzv0n70yD9y8+zH2YA6FBDAzMPtlnVKCBS41p8thjXNmDRCtcI+qpLobF3Y9FcKs/8kVZGHcj17O3HtbInofbGuIZrW+0eYMgGKKjOANji6EdD1gbIhtrgwbndkwX5TkEE22GsPrAPBjbEwu5eBU6FGLCgFlnkyYUhBZ7K8JsfJ96Kp7xjxecaPsV7RgY62RiFRNUXC42ubg/4S3JiOgXpb2dPcjKTaIlS2orH6/QhBJCWCA0IsFGRZOqeMn7aA55uVyzsFggAbG7I4qULCtC/f4IiK3GeZMXXc2g==";
        assert_eq!(
            sign_rsa(&pair, PKCS1_PRIV_PEM.as_bytes(), b"SHA256").as_slice(),
            PAIR_SIG,
            "the pair signs the four bytes the pin's encoder writes for it"
        );
        assert_eq!(
            sign_rsa(&pair_text, PKCS1_PRIV_PEM.as_bytes(), b"SHA256").as_slice(),
            PAIR_TEXT_SIG,
            "the pair behind a letter answers the probe's literal for that shape"
        );
        assert_eq!(
            sign_rsa(&two_highs, PKCS1_PRIV_PEM.as_bytes(), b"SHA256").as_slice(),
            TWO_HIGHS_SIG,
            "two highs answer the probe's literal for two replacements"
        );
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
