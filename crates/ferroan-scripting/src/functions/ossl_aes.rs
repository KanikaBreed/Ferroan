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
//   * Redistributions in binary form must reproduce the above copyright
//     notice, this list of conditions and the following disclaimer in the
//     documentation and/or other materials provided with the distribution.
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
// Cite LSLSystemAPI.cs 1-7 and 9-37. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// The full OpenSimulator terms are in licenses/OpenSimulator-BSD-3-Clause.txt.
//
// /*
//  * Copyright (c) 2006-2016, openmetaverse.co
//  * Copyright (c) Contributors, http://opensimulator.org/
//  * See CONTRIBUTORS.TXT for a full list of copyright holders.
//  * All rights reserved.
//  *
//  * - Redistribution and use in source and binary forms, with or without
//  *   modification, are permitted provided that the following conditions are met:
//  *
//  * - Redistributions of source code must retain the above copyright notice, this
//  *   list of conditions and the following disclaimer.
//  * - Neither the name of the openmetaverse.co nor the names
//  *   of its contributors may be used to endorse or promote products derived from
//  *   this software without specific prior written permission.
//  *
//  * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
//  * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//  * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
//  * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
//  * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
//  * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
//  * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
//  * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
//  * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
//  * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
//  * POSSIBILITY OF SUCH DAMAGE.
//  */
//
// The full openmetaverse.co terms are in licenses/OpenMetaverse-BSD-3-Clause.txt.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 11884-11917
//     (osAESEncrypt, osAESDecrypt, osAESEncryptTo, osAESDecryptFrom)
//   Source/OpenSim.Framework/Util.cs 1370-1480
//     (AESEncrypt, AESEncryptTo, AESEncryptString, AESDecrypt,
//      AESDecryptFrom, AESDecryptString)
//   OpenMetaverse.Types/UtilsConversions.cs 1990-2100, 2398-2444
//     (StringToBytesNoTerm, osUTF8Getbytes, osUTF8GetBytesCount)
//   OpenMetaverse.Types/UUID.cs 512-517, 1080-1084 (GetBytes, Random)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The C# source is not copied. Ferroan changes: Copyright (c) 2026 Ferroan
// contributors,
// SPDX-License-Identifier: MIT

//! The four `osAES` functions of P4.F1.15 (Q353).
//!
//! Each entry follows its Phlox body (`LSLSystemAPI.cs` 11884-11917, the
//! OSSL pure helpers ported from `OSSL_Api.cs` and ungated upstream) and the
//! `Util` bodies behind it (`Util.cs` 1370-1480). The key is SHA-256 of the
//! secret, the IV is MD5 of a random UUID's bytes when no IV string is given
//! and MD5 of the IV string otherwise (1395-1398), the cipher is AES-256-CBC
//! with PKCS7, and the encrypt text is the uppercase hex of the IV, a colon,
//! and the lowercase hex of the ciphertext (1418) — the format string is `:`
//! with no spaces, and the ` : ` the comment at 1388-1389 describes is
//! stale.
//!
//! The empty guards answer `""` before any work, with no shout: an empty
//! secret or plaintext from both the API and `Util` (11887, 11904,
//! 1392-1393), and `osAESEncryptTo` and `osAESDecryptFrom` also answer `""`
//! for an empty IV string (11904, 11913). A result that comes back empty
//! shouts the API's `ShoutError` text — `osAESEncrypt: Failed to encrypt!`,
//! `osAESDecrypt: Failed to Decrypt!`, `osAESEncryptTo: Failed to encrypt!`
//! or `osAESDecryptFrom: Failed to decrypt!`, the capitalisation each body
//! writes — and answers `""`, and the script keeps running. On the decrypt
//! side that is hex that does not parse or text with no colon (1448-1463).
//!
//! The decryptor has no catch (1474-1479): a wrong key or a bad payload
//! throws out of `ReadToEnd`, and the script dies with the kill shout the
//! pin's tick catch makes. The three throw texts are the .NET 10 messages,
//! probed against the runtime the pin runs on (docs/found/Q353.md): the
//! invalid padding, the partial block and the IV length. `aes.IV = iv` sits
//! outside the hex try (1470), so an IV part that parses to a length other
//! than 16 bytes kills there with the IV message.
//!
//! The strings the pin hashes go through `Utils.StringToBytesNoTerm`
//! (`UtilsConversions.cs` 2004-2015, the `osUTF8GetBytesCount` and
//! `osUTF8Getbytes` pair at 2398-2444 and 2032-2099), which is not
//! `Encoding.UTF8.GetBytes`: it skips a lone low surrogate and a high
//! surrogate whose next unit is not a low one, stops at a NUL character,
//! drops one trailing NUL from the count, and the write loop stops at the
//! first NUL it reaches, leaving the rest of the zeroed buffer. The port
//! walks the same two loops. The encrypt plaintext is different: the pin
//! writes it through a `StreamWriter`, whose .NET 10 default encoding is
//! UTF-8 without a BOM and whose encoder throws on a lone surrogate
//! (probed) — [`strict_utf8`] walks that encoder, and its kill text is the
//! runtime's, double backslash and all, carrying the index inside the
//! writer's 1024-char chunk (probed: the position in the chunk, or -1 for a
//! high surrogate its chunk's last slot pends over an unpairing next unit).
//! The decrypt answer comes back through a `StreamReader` (probed), which
//! detects the byte-order marks by default — UTF-32LE before UTF-16LE, then
//! UTF-16BE, UTF-32BE and UTF-8, no mark decoding as UTF-8 — and replaces
//! bytes that are not valid in the encoding it found; [`stream_reader_text`]
//! walks the same detection and the same replacement.
//!
//! The random IV is MD5 of a UUID's bytes: the pin's `UUID.Random()` is
//! `Guid.NewGuid()` reinterpreted (`UUID.cs` 1080-1084), a version-4 RFC
//! 4122 UUID whose `GetBytes()` hands the display-order bytes (probed), so
//! [`random_uuid_bytes`] takes 16 OS-random bytes and sets the same version
//! and variant bits. The plan puts `osAESEncrypt` on the non-bit-exact list
//! (PHASE4-FUNCTIONS-PURE.md section 1): the oracle compares the shape
//! `UPPERHEX:lowerhex` and a decrypt that returns the plaintext, and the
//! recording's `osAESEncryptTo` cases with a fixed IV string are the exact
//! texts.
//!
//! Every input is bounded before it is used: the shim's pure-string
//! boundary refuses an argument past `FERROAN_EXECUTOR_CHUNK_BYTES`
//! (`script.chunk-bytes`), and nothing here grows past twice its input plus
//! 65 bytes — the IV's 32 hex units, the colon and the doubled padded block —
//! so no new limit row is needed (docs/found/Q353.md).

use super::strings::units;

use crate::executor::Outcome;

use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
// `md-5` and `sha2` re-export the one `digest::Digest`; a single import puts
// the trait in scope for both `Md5::digest` and `Sha256::digest`.
use sha2::Digest as _;

/// The UTF-8 byte-order mark the pin's `StreamReader` strips from the start
/// of the decrypted text (probed: a plaintext of U+FEFF followed by "abc"
/// encrypts to bytes beginning `EF BB BF` and decrypts back to "abc").
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// The three .NET 10 `CryptographicException` messages the uncapped decrypt
/// leaves as kills, probed against the runtime the pin runs on
/// (docs/found/Q353.md). The pin's kill shout carries `e.Message`, the text
/// below verbatim.
const KILL_PADDING: &str = "Padding is invalid and cannot be removed.";
const KILL_INCOMPLETE_BLOCK: &str = "The input data is not a complete block.";
const KILL_IV_LENGTH: &str =
    "Specified initialization vector (IV) does not match the block size for this algorithm.";

/// The four `ShoutError` texts, each exactly as its API body writes it —
/// note `Decrypt` capitalised in one and `decrypt` in the other (11888,
/// 11897, 11906, 11914).
const SHOUT_ENCRYPT: &str = "osAESEncrypt: Failed to encrypt!";
const SHOUT_DECRYPT: &str = "osAESDecrypt: Failed to Decrypt!";
const SHOUT_ENCRYPT_TO: &str = "osAESEncryptTo: Failed to encrypt!";
const SHOUT_DECRYPT_FROM: &str = "osAESDecryptFrom: Failed to decrypt!";

const UPPER_HEX: &[u8; 16] = b"0123456789ABCDEF";
const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";

/// What one API call answers.
#[derive(Debug)]
pub(crate) enum AesCall {
    /// The API's return text; the empty guard's `""` is an empty [`Self::Text`].
    Text(Vec<u8>),
    /// The API's `ShoutError` argument: the shim speaks
    /// `Script error: ` plus this text on DEBUG_CHANNEL and the call answers
    /// `""`, and the script keeps running (11888-11889).
    Shout(&'static str),
    /// The script dies; the text is the .NET exception message the pin's
    /// kill shout carries.
    Kill(String),
    /// An input length the cipher cannot take. Impossible: the key is a
    /// SHA-256 output and the IV is checked to 16 bytes before the cipher
    /// sees either. Reported as the call's internal error.
    Internal,
}

/// `osAESEncrypt(secret, plainText)` (11885-11891).
pub(crate) fn ossl_aes_encrypt(secret: &[u8], plain_text: &[u8]) -> AesCall {
    if secret.is_empty() || plain_text.is_empty() {
        return AesCall::Text(Vec::new());
    }
    match aes_encrypt_string(secret, plain_text, &[]) {
        Ok(text) if text.is_empty() => AesCall::Shout(SHOUT_ENCRYPT),
        Ok(text) => AesCall::Text(text),
        Err(AesFailure::Kill(message)) => AesCall::Kill(message),
        Err(AesFailure::Internal) => AesCall::Internal,
    }
}

/// `osAESDecrypt(secret, encryptedText)` (11893-11900).
pub(crate) fn ossl_aes_decrypt(secret: &[u8], encrypted_text: &[u8]) -> AesCall {
    if secret.is_empty() || encrypted_text.is_empty() {
        return AesCall::Text(Vec::new());
    }
    decrypt_call(secret, encrypted_text, &[], SHOUT_DECRYPT)
}

/// `osAESEncryptTo(secret, plainText, ivString)` (11902-11908).
pub(crate) fn ossl_aes_encrypt_to(secret: &[u8], plain_text: &[u8], iv_string: &[u8]) -> AesCall {
    if secret.is_empty() || plain_text.is_empty() || iv_string.is_empty() {
        return AesCall::Text(Vec::new());
    }
    match aes_encrypt_string(secret, plain_text, iv_string) {
        Ok(text) if text.is_empty() => AesCall::Shout(SHOUT_ENCRYPT_TO),
        Ok(text) => AesCall::Text(text),
        Err(AesFailure::Kill(message)) => AesCall::Kill(message),
        Err(AesFailure::Internal) => AesCall::Internal,
    }
}

/// `osAESDecryptFrom(secret, encryptedText, ivString)` (11910-11916).
pub(crate) fn ossl_aes_decrypt_from(
    secret: &[u8],
    encrypted_text: &[u8],
    iv_string: &[u8],
) -> AesCall {
    if secret.is_empty() || encrypted_text.is_empty() || iv_string.is_empty() {
        return AesCall::Text(Vec::new());
    }
    decrypt_call(secret, encrypted_text, iv_string, SHOUT_DECRYPT_FROM)
}

/// The decrypt APIs' shared tail: the `Util` call, the empty-result shout
/// and the kill. `osAESDecrypt` reaches this with the empty IV string, the
/// span `AESDecrypt` passes (1425-1429), so the IV comes from the text's hex.
fn decrypt_call(
    secret: &[u8],
    encrypted_text: &[u8],
    iv_string: &[u8],
    shout: &'static str,
) -> AesCall {
    match aes_decrypt_string(secret, encrypted_text, iv_string) {
        Ok(text) if text.is_empty() => AesCall::Shout(shout),
        Ok(text) => AesCall::Text(text),
        Err(AesFailure::Kill(message)) => AesCall::Kill(message),
        Err(AesFailure::Internal) => AesCall::Internal,
    }
}

/// `osAESEncrypt`'s boundary entry: the marker's `rust` body, which the
/// generated dispatch calls with the argument block's string slots and wraps
/// in the call's outcome (Q432b).
pub(crate) fn ossl_aes_encrypt_entry(secret: &[u8], plain_text: &[u8]) -> Outcome {
    aes_outcome(ossl_aes_encrypt(secret, plain_text))
}

/// `osAESDecrypt`'s boundary entry (Q432b).
pub(crate) fn ossl_aes_decrypt_entry(secret: &[u8], encrypted_text: &[u8]) -> Outcome {
    aes_outcome(ossl_aes_decrypt(secret, encrypted_text))
}

/// `osAESEncryptTo`'s boundary entry (Q432b).
pub(crate) fn ossl_aes_encrypt_to_entry(
    secret: &[u8],
    plain_text: &[u8],
    iv_string: &[u8],
) -> Outcome {
    aes_outcome(ossl_aes_encrypt_to(secret, plain_text, iv_string))
}

/// `osAESDecryptFrom`'s boundary entry (Q432b).
pub(crate) fn ossl_aes_decrypt_from_entry(
    secret: &[u8],
    encrypted_text: &[u8],
    iv_string: &[u8],
) -> Outcome {
    aes_outcome(ossl_aes_decrypt_from(secret, encrypted_text, iv_string))
}

/// One API answer onto the boundary's [`Outcome`]. The markers'
/// `result=outcome` lets these bodies carry their own texts: the shout takes
/// the `Script error: ` prefix `ShoutError` adds (LSLSystemAPI.cs 658-662),
/// the kill carries the .NET message the pin's `TerminateWithError` stops
/// with, and [`ferroan_pure_call`] stays the only writer of the caller's
/// `err`. The internal case — impossible in practice, the key is a SHA-256
/// output and the IV a checked 16 bytes — rides [`Outcome::Throw`]: the shim
/// raises a Lua error with `err` for the throw and the internal status
/// alike, so the text is the whole observable and there is no difference.
fn aes_outcome(call: AesCall) -> Outcome {
    match call {
        AesCall::Text(bytes) => Outcome::Str(bytes),
        AesCall::Shout(text) => Outcome::Shout(format!("Script error: {text}").into()),
        AesCall::Kill(message) => Outcome::Kill(message.into()),
        AesCall::Internal => {
            Outcome::Throw("osAES: the cipher could not take the key or the IV".into())
        }
    }
}

/// Why an inner body could not answer: the script dies with a kill, or an
/// impossible length reports the call's internal error.
enum AesFailure {
    /// The script dies; the .NET message.
    Kill(String),
    /// An impossible length; the call's internal error.
    Internal,
}

/// `Util.AESEncryptString` (Util.cs 1390-1419).
fn aes_encrypt_string(
    secret: &[u8],
    plain_text: &[u8],
    iv_string: &[u8],
) -> Result<Vec<u8>, AesFailure> {
    // The Util re-check the API guards already caught (1392-1393).
    if secret.is_empty() || plain_text.is_empty() {
        return Ok(Vec::new());
    }
    let iv: Vec<u8> = if iv_string.is_empty() {
        // MD5 of a random UUID's bytes (1396-1397).
        let uuid = random_uuid_bytes().ok_or(AesFailure::Internal)?;
        md5_bytes(&uuid)
    } else {
        md5_bytes(&string_to_bytes_no_term(&units(iv_string)))
    };
    let key = sha256_bytes(&string_to_bytes_no_term(&units(secret)));
    // The StreamWriter's strict UTF-8: a lone surrogate in the plaintext is
    // the encoder's exception, and the script dies with it (probed).
    let plain_bytes = strict_utf8(&units(plain_text))
        .map_err(|(code, index)| AesFailure::Kill(surrogate_kill_text(code, index)))?;
    let encryptor = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv)
        .map_err(|_| AesFailure::Internal)?;
    let cipher = encryptor.encrypt_padded_vec::<Pkcs7>(&plain_bytes);
    // `$"{Convert.ToHexString(iv)}:{Convert.ToHexString(encryptedText).ToLower()}"`
    // (1418): uppercase IV hex, the colon, lowercase cipher hex.
    let mut out = Vec::with_capacity(33 + cipher.len() * 2);
    push_hex(&mut out, &iv, UPPER_HEX);
    out.push(b':');
    push_hex(&mut out, &cipher, LOWER_HEX);
    Ok(out)
}

/// `Util.AESDecryptString` (Util.cs 1443-1480). The plaintext, or the kill
/// its uncapped decryptor and the `aes.IV` setter outside the try leave.
fn aes_decrypt_string(
    secret: &[u8],
    encrypted_text: &[u8],
    iv_string: &[u8],
) -> Result<Vec<u8>, AesFailure> {
    if secret.is_empty() || encrypted_text.is_empty() {
        return Ok(Vec::new());
    }
    // `IndexOf(':')`, the first one (1447-1449); text with no colon is the
    // empty result.
    let Some(sep) = encrypted_text.iter().position(|byte| *byte == b':') else {
        return Ok(Vec::new());
    };
    // The try (1452-1463): hex that does not parse is the empty result. The
    // colon is ASCII, so a byte index and the pin's unit index select the
    // same prefix whatever the text holds before it.
    let iv = if iv_string.is_empty() {
        match from_hex(&encrypted_text[..sep]) {
            Some(bytes) => bytes,
            None => return Ok(Vec::new()),
        }
    } else {
        md5_bytes(&string_to_bytes_no_term(&units(iv_string)))
    };
    let buffer = match from_hex(&encrypted_text[sep + 1..]) {
        Some(bytes) => bytes,
        None => return Ok(Vec::new()),
    };
    let key = sha256_bytes(&string_to_bytes_no_term(&units(secret)));
    // `aes.IV = iv` (1469) sits outside the try: a length other than 16
    // bytes — the empty part included — throws the runtime's message and
    // kills the script (probed).
    if iv.len() != 16 {
        return Err(AesFailure::Kill(KILL_IV_LENGTH.to_owned()));
    }
    // The decryptor has no catch (1474-1479). An empty buffer answers the
    // empty text (probed); a length that is not a whole number of blocks
    // throws the partial-block message out of ReadToEnd.
    if buffer.is_empty() {
        return Ok(Vec::new());
    }
    if !buffer.len().is_multiple_of(16) {
        return Err(AesFailure::Kill(KILL_INCOMPLETE_BLOCK.to_owned()));
    }
    let decryptor = cbc::Decryptor::<aes::Aes256>::new_from_slices(&key, &iv)
        .map_err(|_| AesFailure::Internal)?;
    match decryptor.decrypt_padded_vec::<Pkcs7>(&buffer) {
        // The StreamReader (1478): the byte-order marks it detects by default
        // decide the encoding, and bytes that are not valid in it are replaced
        // (probed, docs/found/Q353.md). Every recorded plaintext is valid
        // UTF-8 with no mark but the leading-BOM case, so the detection picks
        // UTF-8 there and the replacement never fires in the recording; a
        // wrong-key or crafted decrypt that happens to carry valid padding, or
        // a payload an outside encryptor wrote under another encoding, reaches
        // the rest.
        Ok(plain) => Ok(stream_reader_text(&plain)),
        // PKCS7 padding that is not padding: the message the pin's kill
        // shout carries (probed, and the recording's wrong-key case).
        Err(_) => Err(AesFailure::Kill(KILL_PADDING.to_owned())),
    }
}

/// The encoding the `StreamReader`'s byte-order-mark detection picks for a
/// decrypted payload, and the length of the mark it strips.
enum Detected {
    /// UTF-8, with or without its mark: the reader's default encoding.
    Utf8,
    /// UTF-16, little-endian first.
    Utf16(bool),
    /// UTF-32, little-endian first.
    Utf32(bool),
}

/// The `StreamReader` the pin's decrypt answers through (`Util.cs` 1478,
/// `new StreamReader(cryptoStream)` then `ReadToEnd`): it detects the
/// byte-order marks by default and decodes with the one it finds, replacing
/// bytes that are not valid in that encoding. The port walks the same
/// detection (probed, docs/found/Q353.md): the four-byte UTF-32 marks before
/// the two-byte UTF-16 ones — `FF FE 00 00` is UTF-32LE, not UTF-16LE with a
/// NUL unit — then UTF-8's mark, and a payload with no mark decodes as UTF-8,
/// the reader's default. The answer's UTF-8 bytes are what the call returns;
/// the decoded text is bounded by three times the decrypted bytes (the UTF-8
/// replacement's worst case), itself at most half the call's input, so the
/// `script.chunk-bytes` envelope still holds and no new limit row is needed.
fn stream_reader_text(plain: &[u8]) -> Vec<u8> {
    let (encoding, mark) = detect_bom(plain);
    let body = &plain[mark..];
    match encoding {
        Detected::Utf8 => String::from_utf8_lossy(body).into_owned().into_bytes(),
        Detected::Utf16(little) => decode_utf16(body, little),
        Detected::Utf32(little) => decode_utf32(body, little),
    }
}

/// The mark the detection strips and the encoding it picks (probed): the
/// checks cannot overlap except `FF FE 00 00` against `FF FE`, which the
/// four-byte UTF-32LE mark wins, as .NET's does.
fn detect_bom(plain: &[u8]) -> (Detected, usize) {
    if plain.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        (Detected::Utf32(true), 4)
    } else if plain.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        (Detected::Utf32(false), 4)
    } else if plain.starts_with(&[0xFF, 0xFE]) {
        (Detected::Utf16(true), 2)
    } else if plain.starts_with(&[0xFE, 0xFF]) {
        (Detected::Utf16(false), 2)
    } else if plain.starts_with(&UTF8_BOM) {
        (Detected::Utf8, UTF8_BOM.len())
    } else {
        (Detected::Utf8, 0)
    }
}

/// One UTF-16 code unit at `at`, in the encoding's byte order.
fn read_unit(body: &[u8], at: usize, little: bool) -> u16 {
    if little {
        u16::from_le_bytes([body[at], body[at + 1]])
    } else {
        u16::from_be_bytes([body[at], body[at + 1]])
    }
}

/// The `StreamReader`'s UTF-16 decode (probed): a paired surrogate is its
/// code point, an unpaired one is one U+FFFD with the unit consumed, and a
/// dangling final byte is one U+FFFD. The bytes go out through
/// [`push_utf8_code`], so no `char` conversion can fail on the units.
fn decode_utf16(body: &[u8], little: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 1 < body.len() {
        let unit = read_unit(body, i, little);
        i += 2;
        if (0xD800..0xDC00).contains(&unit) && i + 1 < body.len() {
            let next = read_unit(body, i, little);
            if (0xDC00..0xE000).contains(&next) {
                i += 2;
                // A paired surrogate is always 0x10000..=0x10FFFF.
                let code =
                    0x10000 + (((unit as u32) - 0xD800) << 10) + ((next as u32) - 0xDC00);
                push_utf8_code(&mut out, code);
                continue;
            }
        }
        if (0xD800..0xE000).contains(&unit) {
            push_utf8_code(&mut out, 0xFFFD);
            continue;
        }
        push_utf8_code(&mut out, unit as u32);
    }
    if i < body.len() {
        push_utf8_code(&mut out, 0xFFFD);
    }
    out
}

/// One UTF-32 code unit at `at`, in the encoding's byte order.
fn read_unit32(body: &[u8], at: usize, little: bool) -> u32 {
    if little {
        u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]])
    } else {
        u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]])
    }
}

/// The `StreamReader`'s UTF-32 decode (probed): a code point that is not a
/// surrogate and not past U+10FFFF is the character (U+FFFE and U+FFFF,
/// non-characters, pass through), anything else is one U+FFFD for the unit,
/// and a dangling run of one to three bytes is one U+FFFD.
fn decode_utf32(body: &[u8], little: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 4 <= body.len() {
        let value = read_unit32(body, i, little);
        i += 4;
        if value > 0x10FFFF || (0xD800..0xE000).contains(&value) {
            push_utf8_code(&mut out, 0xFFFD);
        } else {
            push_utf8_code(&mut out, value);
        }
    }
    if i < body.len() {
        push_utf8_code(&mut out, 0xFFFD);
    }
    out
}

/// The `StreamWriter`'s char buffer: the pin's `AESEncryptString` writes the
/// plaintext through one `StreamWriter` over the crypto stream, and the writer
/// hands its 1024-char buffer to the encoder one chunk at a time (probed), so
/// the exception's index is the position inside a chunk, not the string's.
const WRITER_CHAR_BUFFER: usize = 1024;

/// The `StreamWriter`'s strict UTF-8 of the units: a valid pair encodes, a
/// lone surrogate is the encoder's exception. The error carries the code unit
/// and the index the exception names — the unit's position inside its writer
/// chunk, or -1 for a high surrogate a chunk's last slot pends over a next
/// unit that does not pair with it ([`encoder_error_index`]).
fn strict_utf8(units: &[u16]) -> Result<Vec<u8>, (u16, i64)> {
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0usize;
    while i < units.len() {
        let c = units[i];
        if (0xD800..0xDC00).contains(&c) {
            if i + 1 < units.len() && (0xDC00..0xE000).contains(&units[i + 1]) {
                let code =
                    0x10000 + (((c as u32) - 0xD800) << 10) + ((units[i + 1] as u32) - 0xDC00);
                push_utf8_code(&mut out, code);
                i += 2;
                continue;
            }
            return Err((c, encoder_error_index(units, i, true)));
        }
        if (0xDC00..0xE000).contains(&c) {
            return Err((c, encoder_error_index(units, i, false)));
        }
        push_utf8_code(&mut out, c as u32);
        i += 1;
    }
    Ok(out)
}

/// The exception's index for the lone surrogate at the units' absolute index
/// `i`: its position inside the writer's 1024-char chunk. A high surrogate in
/// a chunk's last slot that the walk reached without a pairing unit after it
/// is the exception: the encoder holds that surrogate over the chunk boundary
/// and, finding the next chunk's first unit unpairable, throws with no index
/// in that chunk (-1, probed). A low surrogate never pends, and a chunk's last
/// slot in the final chunk has nothing after it, so both carry their position.
fn encoder_error_index(units: &[u16], i: usize, high: bool) -> i64 {
    let position = (i % WRITER_CHAR_BUFFER) as i64;
    if high && position == (WRITER_CHAR_BUFFER - 1) as i64 && i + 1 < units.len() {
        -1
    } else {
        position
    }
}

/// The encoder's kill text, in the .NET 10 wording the probe recorded — the
/// resource carries two literal backslashes before the `u`, the code unit
/// prints as four uppercase hex digits, and the index is the writer chunk's
/// position (the probe's pending case prints -1).
fn surrogate_kill_text(code: u16, index: i64) -> String {
    format!(
        "Unable to translate Unicode character \\\\u{code:04X} at index {index} \
         to specified code page."
    )
}

/// One UTF-8 code point, the encoder's own encoding of it. The callers pass
/// a non-surrogate or a paired one, so every value is encodable.
fn push_utf8_code(out: &mut Vec<u8>, code: u32) {
    if code < 0x80 {
        out.push(code as u8);
    } else if code < 0x800 {
        out.push(0xC0 | (code >> 6) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    } else if code < 0x10000 {
        out.push(0xE0 | (code >> 12) as u8);
        out.push(0x80 | ((code >> 6) & 0x3F) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    } else {
        out.push(0xF0 | (code >> 18) as u8);
        out.push(0x80 | ((code >> 12) & 0x3F) as u8);
        out.push(0x80 | ((code >> 6) & 0x3F) as u8);
        out.push(0x80 | (code & 0x3F) as u8);
    }
}

/// `Utils.StringToBytesNoTerm` (UtilsConversions.cs 2004-2015) over the
/// units: [`os_utf8_get_bytes_count`] sizes a zeroed buffer and
/// [`os_utf8_getbytes`] fills it, the two loops the pin runs, quirks and
/// all — a lone low surrogate skipped, a high surrogate whose next unit is
/// not a low one skipped with it, a dangling high surrogate stopping the
/// count, one trailing NUL dropped from the count, and the write loop
/// stopping at the first NUL character it reaches.
fn string_to_bytes_no_term(units: &[u16]) -> Vec<u8> {
    let (nbytes, srclen) = os_utf8_get_bytes_count(units);
    let mut out = vec![0u8; nbytes];
    os_utf8_getbytes(units, srclen, &mut out);
    out
}

/// `osUTF8GetBytesCount(str, out maxsource)` (2398-2444): the byte count and
/// the source length the write loop walks.
fn os_utf8_get_bytes_count(units: &[u16]) -> (usize, usize) {
    let mut nbytes = 0usize;
    let mut lastc = 0u16;
    let mut i = 0usize;
    while i < units.len() {
        let c = units[i];
        i += 1;
        if c <= 0x7F {
            lastc = c;
            nbytes += 1;
            continue;
        }
        if c < 0x800 {
            lastc = c;
            nbytes += 2;
            continue;
        }
        if (0xD800..0xE000).contains(&c) {
            if c >= 0xDC00 {
                // A lone low surrogate: ignored, and `lastc` keeps its
                // earlier value (2421-2422).
                continue;
            }
            if i == units.len() {
                // A high surrogate at the very end: the count stops (2423).
                break;
            }
            let low = units[i];
            i += 1;
            if !(0xDC00..=0xDFFF).contains(&low) {
                // The high and the unit after it are both ignored (2425).
                continue;
            }
            lastc = low;
            nbytes += 4;
            continue;
        }
        lastc = c;
        nbytes += 3;
    }
    // `if (i > 0 && lastc == 0) { --nbytes; --i; }` (2437-2441): one
    // trailing NUL is the terminator the "NoTerm" name drops. The guard also
    // needs `nbytes > 0`: when every unit was an unpaired surrogate none set
    // `lastc` or `nbytes`, so the count stands at 0 and the reference's
    // `--nbytes` runs on it — a negative array length its `StringToBytesNoTerm`
    // slips past (its guard is `nbytes == 0`) and throws. The port drops
    // nothing on an empty count, which is what the fixed C# would do
    // (docs/found/Q353.md).
    if i > 0 && lastc == 0 && nbytes > 0 {
        return (nbytes - 1, i - 1);
    }
    (nbytes, i)
}

/// `osUTF8Getbytes(source, srclenght, destiny, maxdstlen)` (2032-2099): the
/// write half, into the zeroed buffer the count sized.
fn os_utf8_getbytes(units: &[u16], srclen: usize, out: &mut [u8]) {
    let mut src = 0usize;
    let mut dst = 0usize;
    while src < srclen && dst < out.len() {
        let c = units[src];
        src += 1;
        if c == 0 {
            // The write loop stops at a NUL character (2051-2052); the rest
            // of the buffer stays zeroed, as the pin's does.
            break;
        }
        if c <= 0x7F {
            out[dst] = c as u8;
            dst += 1;
            continue;
        }
        if c < 0x800 {
            if dst + 2 > out.len() {
                break;
            }
            out[dst] = 0xC0 | (c >> 6) as u8;
            out[dst + 1] = 0x80 | (c & 0x3F) as u8;
            dst += 2;
            continue;
        }
        if (0xD800..0xE000).contains(&c) {
            if c >= 0xDC00 {
                continue;
            }
            if src >= srclen || dst + 4 > out.len() {
                break;
            }
            let low = units[src];
            src += 1;
            if !(0xDC00..=0xDFFF).contains(&low) {
                continue;
            }
            // `(a << 10) + c - 0x35fdc00` (2081): the pair's code point,
            // which the count charged four bytes for. A pair this loop accepts
            // is always 0x10000..=0x10FFFF, so the subtraction stays in range
            // and the four bytes the count reserved are exactly these.
            let code = (((c as u32) << 10) + low as u32) - 0x35FDC00;
            out[dst] = 0xF0 | (code >> 18) as u8;
            out[dst + 1] = 0x80 | ((code >> 12) & 0x3F) as u8;
            out[dst + 2] = 0x80 | ((code >> 6) & 0x3F) as u8;
            out[dst + 3] = 0x80 | (code & 0x3F) as u8;
            dst += 4;
            continue;
        }
        if dst + 3 > out.len() {
            break;
        }
        out[dst] = 0xE0 | (c >> 12) as u8;
        out[dst + 1] = 0x80 | ((c >> 6) & 0x3F) as u8;
        out[dst + 2] = 0x80 | (c & 0x3F) as u8;
        dst += 3;
    }
}

/// Two bytes of hex per byte, through the given table:
/// `Convert.ToHexString` (uppercase) and its `.ToLower()` (1418).
fn push_hex(out: &mut Vec<u8>, bytes: &[u8], table: &[u8; 16]) {
    for byte in bytes {
        out.push(table[(byte >> 4) as usize]);
        out.push(table[(byte & 0x0F) as usize]);
    }
}

/// `Convert.FromHexString` (1456-1457, 1460): an even number of hex
/// characters and nothing else. The grammar the probe recorded — whitespace,
/// a sign, a `0x` prefix and any non-hex character are refused, uppercase
/// is accepted, and the empty string is the empty array. The pin's two
/// call sites catch the refusal and answer the empty result.
fn from_hex(text: &[u8]) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.chunks(2) {
        out.push((hex_nibble(pair[0])? << 4) | hex_nibble(pair[1])?);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn md5_bytes(bytes: &[u8]) -> Vec<u8> {
    md5::Md5::digest(bytes).to_vec()
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    sha2::Sha256::digest(bytes).into()
}

/// The random IV's UUID bytes: 16 OS-random bytes with the version-4 and
/// RFC 4122 variant bits `Guid.NewGuid` sets (`UUID.Random()` reinterprets
/// one, UUID.cs 1080-1084; the probe read the display order out of
/// `GetBytes()`). A failure to draw the bytes is reported, never panicked
/// on: the call answers its internal error and the script dies with the
/// shim's text, where the pin's `Guid.NewGuid` cannot fail.
fn random_uuid_bytes() -> Option<[u8; 16]> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pin's own output for a fixed IV, from the probe that ran the
    /// verbatim `Util` methods on .NET 10.0.15 (docs/found/Q353.md):
    /// `AESEncryptString("secret", "Hello, AES!", "lane-l-fixed-iv")`. The
    /// IV is MD5 of the IV string's UTF-8 and the key SHA-256 of the
    /// secret's, so this text pins the whole derivation chain.
    const FIXED_TEXT: &str = "0F6577FF4D4B8987EEACB7747699F44F:105a3c4e7226397de60fa6608b13d789";

    fn text(call: AesCall) -> Vec<u8> {
        match call {
            AesCall::Text(bytes) => bytes,
            other => panic!("expected a text answer, got {other:?}"),
        }
    }

    /// The boundary mapping behind the four `result=outcome` markers
    /// (Q432b): the text rides through, the shout takes the `Script error: `
    /// prefix `ShoutError` adds, the kill's .NET message rides bare, and the
    /// impossible internal case rides the throw — the shim raises its Lua
    /// error with `err` for both statuses, so the text is the observable.
    #[test]
    fn the_boundary_entries_map_every_answer_kind() {
        match aes_outcome(AesCall::Text(b"abc".to_vec())) {
            Outcome::Str(bytes) => assert_eq!(bytes, b"abc"),
            _ => panic!("a text answer became another outcome"),
        }
        match aes_outcome(AesCall::Shout(SHOUT_ENCRYPT)) {
            Outcome::Shout(text) => {
                assert_eq!(text, "Script error: osAESEncrypt: Failed to encrypt!")
            }
            _ => panic!("a shout answer became another outcome"),
        }
        match aes_outcome(AesCall::Kill(
            "Padding is invalid and cannot be removed.".to_string(),
        )) {
            Outcome::Kill(text) => {
                assert_eq!(text, "Padding is invalid and cannot be removed.")
            }
            _ => panic!("a kill answer became another outcome"),
        }
        match aes_outcome(AesCall::Internal) {
            Outcome::Throw(text) => {
                assert_eq!(text, "osAES: the cipher could not take the key or the IV")
            }
            _ => panic!("the internal answer became another outcome"),
        }
        // One entry end to end at the unit level: the pin's own recorded
        // fixed-IV text, through the entry the generated dispatch calls.
        match ossl_aes_encrypt_to_entry(b"secret", b"Hello, AES!", b"lane-l-fixed-iv") {
            Outcome::Str(bytes) => assert_eq!(bytes, FIXED_TEXT.as_bytes()),
            _ => panic!("the fixed-IV entry became another outcome"),
        }
    }

    /// The engine's three-byte UTF-8-style encoding of a lone surrogate
    /// (`ED [A0-BF] [80-BF]`), the form [`super::super::strings::units`]
    /// decodes back to the unit. A Rust string or byte literal cannot hold a
    /// surrogate, so the tests build the bytes.
    fn lone_sur(code: u16) -> [u8; 3] {
        [
            0xED,
            0xA0 | (((code >> 6) & 0x1F) as u8),
            0x80 | ((code & 0x3F) as u8),
        ]
    }

    #[test]
    fn the_fixed_iv_text_is_the_pins() {
        let call = ossl_aes_encrypt_to(b"secret", b"Hello, AES!", b"lane-l-fixed-iv");
        assert_eq!(text(call), FIXED_TEXT.as_bytes());
        // Deterministic: the same call answers the same text.
        assert_eq!(
            text(ossl_aes_encrypt_to(
                b"secret",
                b"Hello, AES!",
                b"lane-l-fixed-iv"
            )),
            FIXED_TEXT.as_bytes()
        );
    }

    #[test]
    fn the_decrypt_returns_the_plaintext_of_the_pins_text() {
        let plain = text(ossl_aes_decrypt_from(
            b"secret",
            FIXED_TEXT.as_bytes(),
            b"lane-l-fixed-iv",
        ));
        assert_eq!(plain, b"Hello, AES!");
    }

    #[test]
    fn the_round_trip_holds_for_non_ascii_plaintext() {
        // "héllo ✓" built the way a script builds it: UTF-8 bytes.
        let plain = "h\u{e9}llo \u{2713}";
        let secret = "s\u{e9}cret".as_bytes();
        let enc = text(ossl_aes_encrypt_to(secret, plain.as_bytes(), b"iv-string"));
        let back = text(ossl_aes_decrypt_from(secret, &enc, b"iv-string"));
        assert_eq!(back, plain.as_bytes());
    }

    #[test]
    fn the_round_trip_holds_for_an_astral_pair() {
        // The probe's surrogate-pair case: an astral character encrypts and
        // decrypts through the pin untouched.
        let mut plain = Vec::new();
        plain.extend_from_slice("x".as_bytes());
        plain.extend_from_slice("\u{1F680}".as_bytes());
        plain.extend_from_slice("y".as_bytes());
        let enc = text(ossl_aes_encrypt(b"s", &plain));
        let back = text(ossl_aes_decrypt(b"s", &enc));
        assert_eq!(back, plain);
    }

    #[test]
    fn the_random_iv_encrypt_answers_the_shape_and_decrypts() {
        for _ in 0..8 {
            let enc = text(ossl_aes_encrypt(b"lane-lane", b"shape case"));
            let enc = std::str::from_utf8(&enc).expect("the text is ASCII");
            let (iv, cipher) = enc.split_once(':').expect("one colon");
            assert_eq!(iv.len(), 32, "the IV is 16 bytes of uppercase hex");
            assert!(
                iv.chars()
                    .all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c))
            );
            assert!(!cipher.is_empty() && cipher.len().is_multiple_of(32));
            assert!(
                cipher
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            );
            // "shape case" is ten bytes: PKCS7 pads to the one 16-byte block,
            // 32 hex characters.
            assert_eq!(cipher.len(), 32);
            let back = text(ossl_aes_decrypt(b"lane-lane", enc.as_bytes()));
            assert_eq!(back, b"shape case");
        }
        // Two calls answer different texts: the IV is fresh each time.
        let first = text(ossl_aes_encrypt(b"s", b"x"));
        let second = text(ossl_aes_encrypt(b"s", b"x"));
        assert_ne!(first, second);
    }

    #[test]
    fn the_empty_guards_answer_empty_without_a_shout() {
        assert!(text(ossl_aes_encrypt(b"", b"x")).is_empty());
        assert!(text(ossl_aes_encrypt(b"s", b"")).is_empty());
        assert!(
            text(ossl_aes_decrypt(
                b"",
                b"00000000000000000000000000000000:00"
            ))
            .is_empty()
        );
        assert!(text(ossl_aes_decrypt(b"s", b"")).is_empty());
        assert!(text(ossl_aes_encrypt_to(b"", b"x", b"iv")).is_empty());
        assert!(text(ossl_aes_encrypt_to(b"s", b"", b"iv")).is_empty());
        assert!(text(ossl_aes_encrypt_to(b"s", b"x", b"")).is_empty());
        assert!(
            text(ossl_aes_decrypt_from(
                b"",
                b"00000000000000000000000000000000:00",
                b"iv"
            ))
            .is_empty()
        );
        assert!(text(ossl_aes_decrypt_from(b"s", b"", b"iv")).is_empty());
        assert!(
            text(ossl_aes_decrypt_from(
                b"s",
                b"00000000000000000000000000000000:00",
                b""
            ))
            .is_empty()
        );
    }

    #[test]
    fn the_shout_cases_answer_empty_and_name_the_text() {
        let iv32 = "00000000000000000000000000000000";
        // No colon.
        assert!(matches!(
            ossl_aes_decrypt(b"s", b"nocolon"),
            AesCall::Shout(SHOUT_DECRYPT)
        ));
        // A non-hex character in the cipher part.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{iv32}:000g0000").as_bytes()),
            AesCall::Shout(SHOUT_DECRYPT)
        ));
        // An odd-length cipher part.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{iv32}:000").as_bytes()),
            AesCall::Shout(SHOUT_DECRYPT)
        ));
        // The first colon rules: a second one is a non-hex character.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{iv32}:3031:3233").as_bytes()),
            AesCall::Shout(SHOUT_DECRYPT)
        ));
        // An empty cipher part decrypts to nothing, which is the empty
        // result and the shout.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{iv32}:").as_bytes()),
            AesCall::Shout(SHOUT_DECRYPT)
        ));
        // The From variants carry their own texts.
        assert!(matches!(
            ossl_aes_decrypt_from(b"s", b"nocolon", b"iv"),
            AesCall::Shout(SHOUT_DECRYPT_FROM)
        ));
    }

    #[test]
    fn the_wrong_key_kills_with_the_pads_message() {
        // The probe's combination: a well-formed payload under the right
        // secret, decrypted under "wrong1" — the padding of the garbage it
        // answers is invalid, deterministically.
        let good = text(ossl_aes_encrypt_to(
            b"right-secret",
            b"Hello, AES!",
            b"lane-l-fixed-iv",
        ));
        assert!(matches!(
            ossl_aes_decrypt_from(b"wrong1", &good, b"lane-l-fixed-iv"),
            AesCall::Kill(message) if message == KILL_PADDING
        ));
    }

    #[test]
    fn the_bad_payloads_kill_with_their_messages() {
        let iv32 = "00000000000000000000000000000000";
        // A partial block: the length is not a whole number of blocks.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{iv32}:0000000000000000").as_bytes()),
            AesCall::Kill(message) if message == KILL_INCOMPLETE_BLOCK
        ));
        // An IV part that is not 16 bytes: the setter outside the try.
        assert!(matches!(
            ossl_aes_decrypt(b"s", b"00:00"),
            AesCall::Kill(message) if message == KILL_IV_LENGTH
        ));
        // The empty IV part is the empty array, and the setter refuses it.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!(":{iv32}").as_bytes()),
            AesCall::Kill(message) if message == KILL_IV_LENGTH
        ));
        // A 32-byte IV part: the setter refuses it too.
        assert!(matches!(
            ossl_aes_decrypt(b"s", format!("{}:0000000000000000", "0".repeat(64)).as_bytes()),
            AesCall::Kill(message) if message == KILL_IV_LENGTH
        ));
    }

    #[test]
    fn the_uppercase_hex_grammar_decrypts() {
        // FromHexString accepts uppercase: the whole payload uppercased
        // still decrypts (the probe's uppercase-IV-hex case).
        let upper = FIXED_TEXT.to_uppercase();
        let plain = text(ossl_aes_decrypt_from(
            b"secret",
            upper.as_bytes(),
            b"lane-l-fixed-iv",
        ));
        assert_eq!(plain, b"Hello, AES!");
    }

    #[test]
    fn the_leading_bom_is_stripped_on_decrypt() {
        // The probe's case: a plaintext of U+FEFF "abc" answers "abc" —
        // the encrypt wrote the BOM's bytes as the character, and the
        // StreamReader stripped the leading one.
        let mut plain = Vec::new();
        plain.extend_from_slice("\u{FEFF}abc".as_bytes());
        let enc = text(ossl_aes_encrypt_to(b"s", &plain, b"iv"));
        let back = text(ossl_aes_decrypt_from(b"s", &enc, b"iv"));
        assert_eq!(back, b"abc");
    }

    /// The bytes a probe fed .NET 10's `StreamReader` and `StreamWriter`
    /// (docs/found/Q353.md), from their hex.
    fn probe_bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("probe hex"))
            .collect()
    }

    #[test]
    fn the_decrypt_detection_matches_the_stream_readers() {
        // The pin's `new StreamReader(cryptoStream)` detects the marks by
        // default and decodes with the one it finds (probed on .NET 10 through
        // that exact path, docs/found/Q353.md). Each case is the probe's own
        // bytes and its own answer: UTF-32LE before UTF-16LE — `FF FE 00 00`
        // is the UTF-32LE mark, not UTF-16LE with a NUL unit — then UTF-16BE,
        // UTF-32BE and UTF-8, and no mark decoding as UTF-8.
        // UTF-16LE and UTF-16BE.
        assert_eq!(stream_reader_text(&probe_bytes("FFFE41004200")), b"AB");
        assert_eq!(stream_reader_text(&probe_bytes("FEFF00410042")), b"AB");
        // UTF-32LE and UTF-32BE.
        assert_eq!(stream_reader_text(&probe_bytes("FFFE000041000000")), b"A");
        assert_eq!(
            stream_reader_text(&probe_bytes("0000FEFF00000041")),
            b"A"
        );
        // UTF-8 with its mark, without one, and a mark-only payload.
        assert_eq!(stream_reader_text(&probe_bytes("EFBBBF41")), b"A");
        assert_eq!(stream_reader_text(b"ABC"), b"ABC");
        assert!(stream_reader_text(&probe_bytes("FFFE")).is_empty());
        assert!(stream_reader_text(&probe_bytes("FFFE0000")).is_empty());
        assert!(stream_reader_text(&probe_bytes("EFBBBF")).is_empty());
        // A mid-stream mark is a character, not stripped again.
        assert_eq!(
            stream_reader_text(&probe_bytes("EFBBBF41EFBBBF42")),
            "A\u{FEFF}B".as_bytes()
        );
        // The decoders' replacement counts: an unpaired UTF-16 surrogate is
        // one U+FFFD with its unit consumed and the next unit decoded on, a
        // dangling final byte is one U+FFFD, an invalid UTF-32 code point (a
        // surrogate or past U+10FFFF) is one U+FFFD for the unit, a dangling
        // UTF-32 run is one U+FFFD, and a non-character passes through.
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE00D8004100")),
            "\u{FFFD}\u{4100}\u{FFFD}".as_bytes()
        );
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE41")),
            "\u{FFFD}".as_bytes()
        );
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE000000D80000")),
            "\u{FFFD}".as_bytes()
        );
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE000000001100")),
            "\u{FFFD}".as_bytes()
        );
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE0000410000")),
            "\u{FFFD}".as_bytes()
        );
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE0000FEFF0000")),
            "\u{FFFE}".as_bytes()
        );
        // A valid astral pair in UTF-16LE decodes to its code point.
        assert_eq!(
            stream_reader_text(&probe_bytes("FFFE00D800DC4100")),
            "\u{10000}A".as_bytes()
        );
    }

    #[test]
    fn a_utf16_payload_decrypts_end_to_end() {
        // The detection is wired into the real decrypt path. This builds a
        // UTF-16LE payload container the way `aes_encrypt_string` does —
        // SHA-256 of the secret, MD5 of the IV string, AES-256-CBC with PKCS7,
        // the uppercase-IV hex the recording pins against the pin's own output
        // in `the_fixed_iv_text_is_the_pins` — over the probe's bytes, and
        // feeds it through `ossl_aes_decrypt_from`. The encrypt side cannot
        // produce such a container (it UTF-8-encodes its plaintext), so the
        // payload arrives from outside the region, which is the case the
        // detection exists for.
        use cbc::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
        let secret = b"s";
        let iv_string = b"iv";
        let payload = probe_bytes("FFFE41004200"); // UTF-16LE "AB"
        let iv = md5_bytes(&string_to_bytes_no_term(&units(iv_string)));
        let key = sha256_bytes(&string_to_bytes_no_term(&units(secret)));
        let encryptor =
            cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv).expect("a 32-byte key and IV");
        let cipher = encryptor.encrypt_padded_vec::<Pkcs7>(&payload);
        let mut encrypted = Vec::new();
        push_hex(&mut encrypted, &iv, UPPER_HEX);
        encrypted.push(b':');
        push_hex(&mut encrypted, &cipher, LOWER_HEX);
        assert_eq!(
            text(ossl_aes_decrypt_from(secret, &encrypted, iv_string)),
            b"AB"
        );
    }

    #[test]
    fn the_lone_surrogate_plaintext_kills_with_the_encoder_text() {
        // The probe: "a\ud800b" through the StreamWriter. The message
        // carries two literal backslashes and the unit's index.
        let mut plain = vec![b'a'];
        plain.extend_from_slice(&lone_sur(0xD800)); // the engine's UTF-8-style encoding
        plain.extend_from_slice(b"b");
        assert!(matches!(
            ossl_aes_encrypt(b"s", &plain),
            AesCall::Kill(message)
                if message == "Unable to translate Unicode character \\\\uD800 at index 1 to specified code page."
        ));
        // A lone low surrogate at index 0.
        let mut low = lone_sur(0xDC00).to_vec();
        low.extend_from_slice(b"xy");
        assert!(matches!(
            ossl_aes_encrypt(b"s", &low),
            AesCall::Kill(message)
                if message == "Unable to translate Unicode character \\\\uDC00 at index 0 to specified code page."
        ));
        // A high surrogate at the very end.
        assert!(matches!(
            ossl_aes_encrypt(b"s", b"tail\xED\xA0\x80"),
            AesCall::Kill(message)
                if message == "Unable to translate Unicode character \\\\uD800 at index 4 to specified code page."
        ));
    }

    #[test]
    fn the_encoder_kill_index_is_the_writer_chunks_position() {
        // The pin writes the plaintext through one `StreamWriter` over the
        // crypto stream, and the writer hands its 1024-char buffer to the
        // encoder one chunk at a time (probed on .NET 10 through the verbatim
        // `AESEncryptString` path, docs/found/Q353.md): the exception names
        // the position inside the chunk, not the string's. A high surrogate in
        // a chunk's last slot that the next unit does not pair with is pended
        // across the boundary and thrown with no index (-1); a lone low
        // surrogate, and a high surrogate that is the final chunk's last unit,
        // carry their position. A pair straddling the boundary encodes.
        fn kill(plain: &[u8]) -> String {
            match ossl_aes_encrypt(b"s", plain) {
                AesCall::Kill(message) => message,
                other => panic!("expected the encoder's kill, got {other:?}"),
            }
        }
        fn index_of(message: &str) -> &str {
            message
                .split_once(" at index ")
                .and_then(|(_, rest)| rest.split(' ').next())
                .expect("the message names an index")
        }
        fn build(prefix: usize, mid: [u8; 3], suffix: &[u8]) -> Vec<u8> {
            let mut out = vec![b'a'; prefix];
            out.extend_from_slice(&mid);
            out.extend_from_slice(suffix);
            out
        }

        // A lone high surrogate at 1500, the last unit: 1500 mod 1024 = 476.
        assert_eq!(index_of(&kill(&build(1500, lone_sur(0xD800), b""))), "476");
        // A lone low surrogate at 3000, the last unit: 3000 mod 1024 = 952.
        assert_eq!(index_of(&kill(&build(3000, lone_sur(0xDC00), b""))), "952");
        // A high surrogate in a chunk's last slot (1023) with a non-pairing
        // unit after it: the exception carries no index. The same at 2047.
        assert_eq!(
            index_of(&kill(&build(1023, lone_sur(0xD800), b"y"))),
            "-1"
        );
        assert_eq!(
            index_of(&kill(&build(2047, lone_sur(0xD800), b"y"))),
            "-1"
        );
        // A high surrogate that is the final chunk's last unit carries its
        // position: 1023 for a 1024-unit string and for a 2048-unit one.
        assert_eq!(
            index_of(&kill(&build(1023, lone_sur(0xD800), b""))),
            "1023"
        );
        assert_eq!(
            index_of(&kill(&build(2047, lone_sur(0xD800), b""))),
            "1023"
        );
        // A lone low surrogate in a chunk's last slot carries its position,
        // not -1: only a high surrogate pends across the boundary.
        assert_eq!(
            index_of(&kill(&build(1023, lone_sur(0xDC00), b"y"))),
            "1023"
        );
        // A high surrogate in a chunk's last slot followed by another high
        // (not a low): still no index.
        assert_eq!(
            index_of(&kill(&build(1023, lone_sur(0xD800), &lone_sur(0xD800)))),
            "-1"
        );

        // A pair straddling the boundary encodes: the plaintext answers text,
        // not the kill, and decrypts back to itself.
        let mut pair = vec![b'a'; 1023];
        pair.extend_from_slice("\u{1F600}".as_bytes());
        pair.extend_from_slice(b"b");
        let enc = match ossl_aes_encrypt_to(b"s", &pair, b"iv") {
            AesCall::Text(bytes) => bytes,
            other => panic!("a straddling pair must encode, got {other:?}"),
        };
        assert_eq!(text(ossl_aes_decrypt_from(b"s", &enc, b"iv")), pair);
    }

    #[test]
    fn the_secret_and_iv_keep_a_lone_surrogate_as_the_pin_drops_it() {
        // The probe: StringToBytesNoTerm("a\ud800b") is the one byte 0x61 —
        // the high surrogate and the unit after it are skipped. A secret
        // that way encrypts under the truncated key, and the text answers.
        let mut secret = vec![b'a'];
        secret.extend_from_slice(&lone_sur(0xD800));
        secret.extend_from_slice(b"b");
        let enc = text(ossl_aes_encrypt_to(&secret, b"x", b"iv"));
        // The same answer the plain "a" secret gives: the bytes hashed are
        // identical.
        assert_eq!(enc, text(ossl_aes_encrypt_to(b"a", b"x", b"iv")));
        // An IV string that way takes the same path.
        let mut iv = vec![b'i'];
        iv.extend_from_slice(&lone_sur(0xD800));
        iv.extend_from_slice(b"v");
        let enc2 = text(ossl_aes_encrypt_to(b"s", b"x", &iv));
        assert_eq!(enc2, text(ossl_aes_encrypt_to(b"s", b"x", b"i")));
    }

    #[test]
    fn a_surrogate_only_secret_and_iv_count_zero_bytes_without_underflowing() {
        // A secret or IV string whose every unit is an unpaired surrogate
        // counts zero bytes. The reference's `--nbytes` runs on that zero
        // count and its `StringToBytesNoTerm` guards `nbytes == 0`, which the
        // -1 slips past, so the C# allocates `new byte[-1]` and throws; the
        // port guards the drop on `nbytes > 0`, so an empty count drops
        // nothing and the empty material is what hashes — what the fixed C#
        // would do (TB296, docs/found/Q353.md). Before the guard the count
        // underflowed a `usize`: a panic under debug and overflow-checks, a
        // wrap to `usize::MAX` and an abort in release.
        let sur = lone_sur(0xD800).to_vec();

        // The empty-material key: a NUL-only secret also counts zero bytes
        // and the empty guard does not fire on it (one byte), so the
        // surrogate-only secret and the NUL-only secret hash the same empty
        // bytes and give the same deterministic text under a fixed IV string.
        assert_eq!(
            text(ossl_aes_encrypt_to(&sur, b"x", b"iv")),
            text(ossl_aes_encrypt_to(b"\0", b"x", b"iv")),
        );

        // The fixed-IV text round-trips under the same surrogate-only secret.
        let enc = text(ossl_aes_encrypt_to(&sur, b"x", b"iv"));
        assert!(!enc.is_empty());
        assert_eq!(text(ossl_aes_decrypt_from(&sur, &enc, b"iv")), b"x");

        // A surrogate-only IV string takes the same zero-count path on the IV
        // side: the IV is MD5 of the empty bytes and the text still round-trips.
        let enc2 = text(ossl_aes_encrypt_to(b"s", b"x", &sur));
        assert!(!enc2.is_empty());
        assert_eq!(text(ossl_aes_decrypt_from(b"s", &enc2, &sur)), b"x");

        // The random-IV `osAESEncrypt` and its `osAESDecrypt` answer too.
        let enc3 = text(ossl_aes_encrypt(&sur, b"x"));
        assert!(!enc3.is_empty());
        assert_eq!(text(ossl_aes_decrypt(&sur, &enc3)), b"x");
    }

    #[test]
    fn the_string_to_bytes_walk_matches_the_pins_loops() {
        // The probe: "a\ud800b" hashes as the one byte 0x61.
        let mut lone = vec![b'a'];
        lone.extend_from_slice(&lone_sur(0xD800));
        lone.extend_from_slice(b"b");
        assert_eq!(string_to_bytes_no_term(&units(&lone)), vec![0x61]);
        // A NUL in the middle: the count charges it, the write stops at it,
        // and the buffer's rest stays zeroed.
        assert_eq!(
            string_to_bytes_no_term(&units(b"a\0b")),
            vec![0x61, 0x00, 0x00]
        );
        // A string that starts with a NUL answers all zeros: the write
        // breaks at the first character.
        assert_eq!(
            string_to_bytes_no_term(&units(b"\0ab")),
            vec![0x00, 0x00, 0x00]
        );
        // One trailing NUL is the terminator the name drops.
        assert_eq!(string_to_bytes_no_term(&units(b"ab\0")), vec![0x61, 0x62]);
        // A valid pair encodes to its four bytes.
        let mut pair = vec![b'x'];
        pair.extend_from_slice("\u{1F680}".as_bytes());
        assert_eq!(
            string_to_bytes_no_term(&units(&pair)),
            b"x\xF0\x9F\x9A\x80".to_vec()
        );
        // A lone low surrogate is skipped, the units after it walk on.
        let mut low = vec![b'a'];
        low.extend_from_slice(&lone_sur(0xDC00));
        low.extend_from_slice(b"bc");
        assert_eq!(string_to_bytes_no_term(&units(&low)), b"abc".to_vec());
    }

    #[test]
    fn the_hex_grammar_matches_from_hex_string() {
        assert_eq!(from_hex(b"41"), Some(vec![0x41]));
        assert_eq!(from_hex(b""), Some(vec![]));
        assert_eq!(from_hex(b"ABCD"), Some(vec![0xAB, 0xCD]));
        assert_eq!(from_hex(b"ab cd"), None);
        assert_eq!(from_hex(b"414"), None);
        assert_eq!(from_hex(b"4g"), None);
        assert_eq!(from_hex(b" 41"), None);
        assert_eq!(from_hex(b"+41"), None);
        assert_eq!(from_hex(b"0x41"), None);
        assert_eq!(from_hex(b"-41"), None);
    }

    #[test]
    fn the_strict_utf8_walk_matches_the_encoder() {
        // A pair encodes; a lone surrogate is the error with its index.
        let ok = strict_utf8(&[0x78, 0xD83D, 0xDE80, 0x79]).expect("a pair encodes");
        assert_eq!(ok, "x\u{1F680}y".as_bytes());
        assert_eq!(strict_utf8(&[0x61, 0xD800, 0x62]), Err((0xD800, 1)));
        assert_eq!(strict_utf8(&[0xDC00]), Err((0xDC00, 0)));
        assert_eq!(strict_utf8(&[0x61, 0xDFFF]), Err((0xDFFF, 1)));
    }
}
