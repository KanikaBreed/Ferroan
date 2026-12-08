// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from dotnet/runtime v10.0.14:
//   src/libraries/System.Private.Uri/src/System/UriExt.cs (CreateThis, InitializeUri,
//     CheckForUnicodeOrEscapedUnreserved)
//   src/libraries/System.Private.Uri/src/System/Uri.cs (ParseScheme,
//     ParseSchemeCheckImplicitFile, CheckSchemeSyntax, PrivateParseMinimal,
//     CheckAuthorityHelper)
//   src/libraries/System.Private.Uri/src/System/UriSyntax.cs (the built-in syntax flags)
//   src/libraries/System.Private.Uri/src/System/UriEnumTypes.cs (ParsingError)
//   src/libraries/System.Private.Uri/src/System/DomainNameHelper.cs (IsValid)
//   src/libraries/System.Private.Uri/src/System/UncNameHelper.cs (IsValid)
//   src/libraries/System.Private.Uri/src/System/IPv6AddressHelper.cs (InternalIsValid)
//   src/libraries/Common/src/System/Net/IPv4AddressHelper.Common.cs (IsValid,
//     IsValidCanonical, ParseNonCanonical)
// The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether `new Uri(text, UriKind.RelativeOrAbsolute)` accepts a string.
//!
//! OpenMetaverse builds an `OSDUri` with that constructor when it reads a
//! URI from XML (`XmlLLSD.cs` 755), binary (`BinaryLLSD.cs` 295) or notation
//! (`NotationLLSD.cs` 297) LLSD. A string the constructor throws on fails the
//! whole read. Only the accept or reject decision is followed here, on
//! Linux (Unix path rules) with the default switches. Everything .NET does
//! only to build the canonical form is left out, and the stored text stays
//! the input.
//!
//! The walk is the constructor's: find the scheme or an implicit file path,
//! fall back to a relative URI on the errors that allow it, then check the
//! authority (user info, IPv6, IPv4, DNS or IDN, UNC host, port) against the
//! scheme's syntax flags. The input is handled as UTF-16 code units, as .NET
//! counts them. Every step is a forward scan, so the work is linear in the
//! input length.

use unicode_general_category::{GeneralCategory, get_general_category};

use crate::{Budget, LlsdError};

/// `ParsingError`. The order matters: everything up to
/// `LastErrorOkayForRelativeUris` lets `RelativeOrAbsolute` fall back to a
/// relative URI; the rest throw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ParsingError {
    None,
    BadFormat,
    BadScheme,
    BadAuthority,
    EmptyUriString,
    LastErrorOkayForRelativeUris,
    SchemeLimit,
    MustRootedPath,
    BadHostName,
    BadPort,
    BadAuthorityTerminator,
    /// Not a `ParsingError`: a file host made only of bidi controls strips to
    /// nothing, and `EnsureParseRemaining` then throws
    /// `IndexOutOfRangeException` (checked with the probe).
    EmptyFileHostAfterBidiStrip,
}

impl ParsingError {
    fn relative_ok(self) -> bool {
        self <= ParsingError::LastErrorOkayForRelativeUris
    }
}

// `UriSyntaxFlags` bits that take part in the accept decision. Path, query
// and canonicalization bits only shape the canonical form and are omitted.
const MUST_HAVE_AUTHORITY: u32 = 0x1;
const OPTIONAL_AUTHORITY: u32 = 0x2;
const MAY_HAVE_USER_INFO: u32 = 0x4;
const MAY_HAVE_PORT: u32 = 0x8;
const ALLOW_EMPTY_HOST: u32 = 0x80;
const ALLOW_UNC_HOST: u32 = 0x100;
const ALLOW_DNS_HOST: u32 = 0x200;
const ALLOW_IPV4_HOST: u32 = 0x400;
const ALLOW_IPV6_HOST: u32 = 0x800;
const ALLOW_AN_INTERNET_HOST: u32 = ALLOW_DNS_HOST | ALLOW_IPV4_HOST | ALLOW_IPV6_HOST;
const ALLOW_ANY_OTHER_HOST: u32 = 0x1000;
const FILE_LIKE_URI: u32 = 0x2000;
const MAIL_TO_LIKE_URI: u32 = 0x4000;
const V1_UNKNOWN_URI: u32 = 0x10000;
const ALLOW_DOS_PATH: u32 = 0x100000;
const ALLOW_IDN: u32 = 0x4000000;

const HTTP: u32 = MUST_HAVE_AUTHORITY
    | MAY_HAVE_USER_INFO
    | MAY_HAVE_PORT
    | ALLOW_UNC_HOST
    | ALLOW_AN_INTERNET_HOST
    | ALLOW_IDN;
/// ftp, gopher, nntp and telnet differ from http only in path and query bits.
const FTP: u32 = HTTP;
const FILE: u32 = MUST_HAVE_AUTHORITY
    | ALLOW_EMPTY_HOST
    | ALLOW_UNC_HOST
    | ALLOW_AN_INTERNET_HOST
    | FILE_LIKE_URI
    | ALLOW_DOS_PATH
    | ALLOW_IDN;
/// `UnixFileUri` drops only `ConvertPathSlashes`; vsmacros only query bits.
const VSMACROS: u32 = FILE;
const NEWS: u32 = 0;
const LDAP: u32 = MUST_HAVE_AUTHORITY
    | ALLOW_EMPTY_HOST
    | ALLOW_UNC_HOST
    | ALLOW_AN_INTERNET_HOST
    | MAY_HAVE_USER_INFO
    | MAY_HAVE_PORT
    | ALLOW_IDN;
const MAILTO: u32 = ALLOW_EMPTY_HOST
    | ALLOW_UNC_HOST
    | ALLOW_AN_INTERNET_HOST
    | MAY_HAVE_USER_INFO
    | MAY_HAVE_PORT
    | MAIL_TO_LIKE_URI
    | ALLOW_IDN;
const NET_PIPE: u32 = MUST_HAVE_AUTHORITY | ALLOW_AN_INTERNET_HOST | ALLOW_IDN;
const NET_TCP: u32 = NET_PIPE | MAY_HAVE_PORT;
const UNKNOWN_V1: u32 = V1_UNKNOWN_URI
    | OPTIONAL_AUTHORITY
    | MAY_HAVE_USER_INFO
    | MAY_HAVE_PORT
    | ALLOW_EMPTY_HOST
    | ALLOW_UNC_HOST
    | ALLOW_AN_INTERNET_HOST
    | ALLOW_DOS_PATH
    | ALLOW_IDN;

/// `Uri.SchemeLengthLimit`.
const SCHEME_LENGTH_LIMIT: usize = 1024;
/// `UncNameHelper.MaximumInternetNameLength`.
const MAXIMUM_INTERNET_NAME_LENGTH: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostType {
    NotParsed,
    Parsed,
}

/// The `Uri.Flags` bits the decision reads.
#[derive(Default)]
struct UriFlags {
    implicit_file: bool,
    unix_path: bool,
    dos_path: bool,
    unc_path: bool,
    authority_found: bool,
}

const fn u(c: char) -> u16 {
    c as u16
}

fn is_lws(c: u16) -> bool {
    matches!(c, 0x20 | 0x0A | 0x0D | 0x09)
}

fn is_ascii_letter(c: u16) -> bool {
    matches!(c, 0x41..=0x5A | 0x61..=0x7A)
}

fn is_ascii_digit(c: u16) -> bool {
    (0x30..=0x39).contains(&c)
}

fn is_ascii_hex(c: u16) -> bool {
    hex_value(c) != 0xFF
}

fn is_slash(c: u16) -> bool {
    c == u('/') || c == u('\\')
}

/// `HexConverter.FromChar`: 0 to 15, or 0xFF.
fn hex_value(c: u16) -> u32 {
    match c {
        0x30..=0x39 => u32::from(c - 0x30),
        0x41..=0x46 => u32::from(c - 0x41 + 10),
        0x61..=0x66 => u32::from(c - 0x61 + 10),
        _ => 0xFF,
    }
}

/// `char.IsLetter` on one UTF-16 code unit: a surrogate half is not a letter.
fn is_letter(c: u16) -> bool {
    char::from_u32(u32::from(c)).is_some_and(|c| {
        matches!(
            get_general_category(c),
            GeneralCategory::UppercaseLetter
                | GeneralCategory::LowercaseLetter
                | GeneralCategory::TitlecaseLetter
                | GeneralCategory::ModifierLetter
                | GeneralCategory::OtherLetter
        )
    })
}

/// `UriHelper.IsBidiControlCharacter`: U+200E, U+200F and U+202A to U+202E.
fn is_bidi_control(c: u16) -> bool {
    (0x200E..=0x202E).contains(&c) && !(0x2010..=0x2029).contains(&c)
}

/// The code unit at `i`, or 0 past the end, as the NUL after a pinned .NET
/// string reads.
fn at(s: &[u16], i: usize) -> u16 {
    s.get(i).copied().unwrap_or(0)
}

/// Whether `new Uri(text, UriKind.RelativeOrAbsolute)` returns rather than
/// throws on .NET 10.0.14 for Linux, outside any budget (the tests' entry
/// point).
#[cfg(test)]
pub(crate) fn uri_accepts(text: &str) -> bool {
    let s: Vec<u16> = text.encode_utf16().collect();
    accepts(&s)
}

/// Whether `new Uri(text, UriKind.RelativeOrAbsolute)` returns, inside a
/// parse: the UTF-16 copy is charged to `budget` before it is allocated,
/// and given back after.
pub(crate) fn uri_accepts_within(text: &str, budget: &mut Budget) -> Result<bool, LlsdError> {
    budget.with_utf16_units(text, accepts)
}

/// Whether `new Uri(text, UriKind.RelativeOrAbsolute)` returns, on the
/// UTF-16 units of a .NET string a reader already holds.
pub(crate) fn uri_accepts_units(s: &[u16]) -> bool {
    accepts(s)
}

/// `CreateThis` and `InitializeUri` for `UriKind.RelativeOrAbsolute`.
fn accepts(s: &[u16]) -> bool {
    let mut flags = UriFlags::default();
    let (syntax, idx) = match parse_scheme(s, &mut flags) {
        Ok(found) => found,
        // No syntax: a relative URI when the error allows one.
        Err(err) => return err.relative_ok(),
    };
    // An implicit file path wins as relative, except a DOS path and a UNC
    // path written with two leading backslashes.
    if flags.implicit_file
        && !flags.dos_path
        && ((s.len() >= 2 && (s[0] != u('\\') || s[1] != u('\\'))) || flags.unix_path)
    {
        return true;
    }
    let has_unicode = has_unicode_or_escaped_unreserved(s);
    // Every built-in syntax is simple, so `PrivateParseMinimal` decides.
    // The errors that allow a relative URI make it one.
    let err = parse_minimal(s, &mut flags, syntax, idx, has_unicode);
    err == ParsingError::None || err.relative_ok()
}

/// `CheckForUnicodeOrEscapedUnreserved`: a code unit above 0x7F, or a `%`
/// escape that is not a valid ASCII byte or that escapes an unreserved
/// character.
fn has_unicode_or_escaped_unreserved(s: &[u16]) -> bool {
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if c == u('%') {
            if i + 2 < s.len() {
                let (a, b) = (hex_value(s[i + 1]), hex_value(s[i + 2]));
                // An invalid pair decodes to U+FFFF, which is not ASCII.
                if (a | b) == 0xFF {
                    return true;
                }
                let value = (a << 4) | b;
                if value > 0x7F || is_unreserved(value as u16) {
                    return true;
                }
                i += 2;
            }
        } else if c > 0x7F {
            return true;
        }
        i += 1;
    }
    false
}

/// `UriHelper.Unreserved`.
fn is_unreserved(c: u16) -> bool {
    is_ascii_letter(c) || is_ascii_digit(c) || matches!(c, 0x2D | 0x2E | 0x5F | 0x7E)
}

/// `String.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)` for an
/// ASCII lowercase prefix.
fn starts_with_ignore_case(s: &[u16], prefix: &str) -> bool {
    s.len() >= prefix.len()
        && prefix
            .bytes()
            .zip(s)
            .all(|(p, &c)| ordinal_upper(c) == u16::from(p.to_ascii_uppercase()))
}

/// The uppercase mapping `OrdinalIgnoreCase` compares, for the code units
/// that can match an ASCII letter. Only ASCII lowercase does: .NET does not
/// fold U+0131 or U+017F onto `I` or `S` here (checked with the probe).
fn ordinal_upper(c: u16) -> u16 {
    match c {
        0x61..=0x7A => c - 0x20,
        _ => c,
    }
}

/// `ParseScheme`: the syntax flags and the index after the scheme (or where
/// an implicit file path starts), or the error.
fn parse_scheme(s: &[u16], flags: &mut UriFlags) -> Result<(u32, usize), ParsingError> {
    if s.is_empty() {
        return Err(ParsingError::EmptyUriString);
    }
    if starts_with_ignore_case(s, "https:") {
        return Ok((HTTP, 6));
    }
    if starts_with_ignore_case(s, "http:") {
        return Ok((HTTP, 5));
    }
    parse_scheme_check_implicit_file(s, flags)
}

/// `ParseSchemeCheckImplicitFile`, with the Unix rules.
fn parse_scheme_check_implicit_file(
    s: &[u16],
    flags: &mut UriFlags,
) -> Result<(u32, usize), ParsingError> {
    let len = s.len();
    let mut i = 0;
    while i < len && is_lws(s[i]) {
        i += 1;
    }
    // A Unix path: one `/` not followed by another slash.
    if i < len && s[i] == u('/') && (i + 1 >= len || !is_slash(s[i + 1])) {
        flags.unix_path = true;
        flags.implicit_file = true;
        flags.authority_found = true;
        return Ok((FILE, i));
    }
    let colon = s
        .get(i..)
        .and_then(|rest| rest.iter().position(|&c| c == u(':')));
    // At least three characters, and at least one before the colon.
    if i + 2 >= len || colon == Some(0) {
        return Err(ParsingError::BadFormat);
    }
    if s[i + 1] == u(':') || s[i + 1] == u('|') {
        if is_ascii_letter(s[i]) {
            if is_slash(s[i + 2]) {
                flags.dos_path = true;
                flags.implicit_file = true;
                flags.authority_found = true;
                return Ok((FILE, i));
            }
            return Err(ParsingError::MustRootedPath);
        }
        return Err(if s[i + 1] == u(':') {
            ParsingError::BadScheme
        } else {
            ParsingError::BadFormat
        });
    }
    if is_slash(s[i]) {
        if is_slash(s[i + 1]) {
            flags.unc_path = true;
            flags.implicit_file = true;
            flags.authority_found = true;
            i += 2;
            while i < len && is_slash(s[i]) {
                i += 1;
            }
            return Ok((FILE, i));
        }
        return Err(ParsingError::BadFormat);
    }
    let Some(colon) = colon else {
        return Err(ParsingError::BadFormat);
    };
    let syntax = check_scheme_syntax(&s[i..i + colon])?;
    Ok((syntax, i + colon + 1))
}

/// `CheckSchemeSyntax`: a built-in scheme (compared ignoring case), or a
/// valid scheme name under the unknown-scheme syntax.
fn check_scheme_syntax(scheme: &[u16]) -> Result<u32, ParsingError> {
    let is = |name: &str| scheme.len() == name.len() && starts_with_ignore_case(scheme, name);
    let known = match scheme.len() {
        2 if is("ws") => Some(HTTP),
        3 if is("wss") => Some(HTTP),
        3 if is("ftp") => Some(FTP),
        4 if is("http") => Some(HTTP),
        4 if is("file") => Some(FILE),
        4 if is("uuid") || is("news") => Some(NEWS),
        4 if is("nntp") => Some(FTP),
        4 if is("ldap") => Some(LDAP),
        5 if is("https") => Some(HTTP),
        6 if is("mailto") => Some(MAILTO),
        6 if is("gopher") || is("telnet") => Some(FTP),
        7 if is("net.tcp") => Some(NET_TCP),
        8 if is("net.pipe") => Some(NET_PIPE),
        _ => None,
    };
    if let Some(syntax) = known {
        return Ok(syntax);
    }
    let scheme_char = |c: u16| {
        is_ascii_letter(c) || is_ascii_digit(c) || c == u('+') || c == u('-') || c == u('.')
    };
    if scheme.is_empty() || !is_ascii_letter(scheme[0]) || !scheme.iter().all(|&c| scheme_char(c)) {
        return Err(ParsingError::BadScheme);
    }
    if scheme.len() > SCHEME_LENGTH_LIMIT {
        return Err(ParsingError::SchemeLimit);
    }
    // The table also holds vsmacros; any other name gets the unknown syntax.
    if scheme.len() == 8 && starts_with_ignore_case(scheme, "vsmacros") {
        return Ok(VSMACROS);
    }
    Ok(UNKNOWN_V1)
}

/// `PrivateParseMinimal`: check everything up to the path.
fn parse_minimal(
    s: &[u16],
    flags: &mut UriFlags,
    syntax: u32,
    mut idx: usize,
    has_unicode: bool,
) -> ParsingError {
    let has = |bits: u32| syntax & bits != 0;
    let mut length = s.len();
    // Trailing white space is cut back towards `idx`. The loop stops one
    // short when it reaches `idx`, as .NET's does.
    if length > idx && is_lws(s[length - 1]) {
        length -= 1;
        while length != idx {
            length -= 1;
            if !is_lws(s[length]) {
                break;
            }
        }
        length += 1;
    }
    if flags.unix_path {
        return ParsingError::None;
    }
    // A DOS path or UNC share after the scheme, for syntaxes that allow both
    // an empty host and a DOS path.
    if has(ALLOW_EMPTY_HOST) && has(ALLOW_DOS_PATH) && !flags.implicit_file && idx + 1 < length {
        let mut i = idx;
        while i < length && is_slash(s[i]) {
            i += 1;
        }
        if has(FILE_LIKE_URI) || i - idx <= 3 {
            if i - idx >= 2 {
                flags.authority_found = true;
            }
            if i + 1 < length && (s[i + 1] == u(':') || s[i + 1] == u('|')) && is_ascii_letter(s[i])
            {
                if i + 2 >= length || !is_slash(s[i + 2]) {
                    if has(FILE_LIKE_URI) {
                        return ParsingError::MustRootedPath;
                    }
                } else {
                    flags.dos_path = true;
                    if has(MUST_HAVE_AUTHORITY) {
                        flags.authority_found = true;
                    }
                    idx = if i != idx && i - idx != 2 { i - 1 } else { i };
                }
            } else if has(FILE_LIKE_URI)
                && i - idx >= 2
                && i - idx != 3
                && i < length
                && s[i] != u('?')
                && s[i] != u('#')
            {
                flags.unc_path = true;
                idx = i;
            } else if has(FILE_LIKE_URI) && i - idx == 3 && s[i - 1] == u('/') {
                // file:/// becomes the Unix file syntax with the same bits.
                flags.unix_path = true;
                flags.authority_found = true;
                idx += 2;
            }
        }
    }
    // Decide on the authority.
    if flags.unc_path || flags.dos_path || flags.unix_path {
    } else if idx + 2 <= length {
        let (first, second) = (s[idx], s[idx + 1]);
        if has(MUST_HAVE_AUTHORITY) {
            if is_slash(first) && is_slash(second) {
                flags.authority_found = true;
                idx += 2;
            } else {
                return ParsingError::BadAuthority;
            }
        } else if has(OPTIONAL_AUTHORITY)
            && (flags.authority_found || (first == u('/') && second == u('/')))
        {
            flags.authority_found = true;
            idx += 2;
        } else if !has(MAIL_TO_LIKE_URI) {
            return ParsingError::None;
        }
    } else if has(MUST_HAVE_AUTHORITY) {
        return ParsingError::BadAuthority;
    } else if !has(MAIL_TO_LIKE_URI) {
        return ParsingError::None;
    }
    if flags.dos_path {
        return ParsingError::None;
    }
    let (end, err) = check_authority(s, idx, length, flags, syntax, has_unicode);
    if err != ParsingError::None {
        return err;
    }
    if end < length && s[end] == u('\\') && !flags.implicit_file && !has(ALLOW_DOS_PATH) {
        return ParsingError::BadAuthorityTerminator;
    }
    ParsingError::None
}

/// `CheckAuthorityHelper`: user info, host and port. Returns where the path
/// starts and the error.
fn check_authority(
    s: &[u16],
    mut idx: usize,
    length: usize,
    flags: &mut UriFlags,
    syntax: u32,
    has_unicode: bool,
) -> (usize, ParsingError) {
    let has = |bits: u32| syntax & bits != 0;
    let not_implicit_file = !flags.implicit_file;
    let mut end = length;
    let mut start = idx;

    // An empty authority.
    if idx == length || {
        let c = s[idx];
        c == u('/') || (c == u('\\') && has(FILE_LIKE_URI)) || c == u('#') || c == u('?')
    } {
        if has(ALLOW_EMPTY_HOST) {
            flags.unc_path = false;
            if flags.implicit_file {
                return (idx, ParsingError::BadHostName);
            }
        } else {
            return (idx, ParsingError::BadHostName);
        }
        return (idx, ParsingError::None);
    }

    let mut ch = s[idx];
    if has(MAY_HAVE_USER_INFO) {
        while start < end {
            let c = s[start];
            if start == end - 1 || c == u('?') || c == u('#') || is_slash(c) {
                start = idx;
                break;
            }
            if c == u('@') {
                start += 1;
                ch = s[start];
                break;
            }
            start += 1;
        }
    }

    let ip_host = (ch == u('[') && has(ALLOW_IPV6_HOST) && ipv6_is_valid(s, start + 1, &mut end))
        || (is_ascii_digit(ch)
            && has(ALLOW_IPV4_HOST)
            && ipv4_is_valid(
                s,
                start,
                &mut end,
                false,
                not_implicit_file,
                has(V1_UNKNOWN_URI),
            ));
    let dns_length = if !ip_host && has(ALLOW_DNS_HOST) && (has_unicode || has(ALLOW_IDN)) {
        dns_is_valid(s.get(start..end).unwrap_or(&[]), not_implicit_file)
    } else {
        None
    };
    let mut host = HostType::NotParsed;
    if ip_host {
        host = HostType::Parsed;
    } else if let Some(dns_length) = dns_length {
        end = start + dns_length;
        host = HostType::Parsed;
        // `CheckAuthorityHelperHandleDnsIri`: with Unicode in the string the
        // host loses its bidi controls and is normalized to NFC, which
        // throws on U+FFFE (`Normalization.HasInvalidUnicodeSequence`; a lone
        // surrogate cannot occur in a `&str`).
        if has_unicode {
            let name = s.get(start..end).unwrap_or(&[]);
            if name.contains(&0xFFFE) {
                return (end, ParsingError::BadHostName);
            }
            if has(FILE_LIKE_URI) && name.iter().all(|&c| is_bidi_control(c)) {
                return (end, ParsingError::EmptyFileHostAfterBidiStrip);
            }
        }
    } else if has(ALLOW_UNC_HOST)
        && unc_is_valid(s, start, &mut end, not_implicit_file)
        && end - start <= MAXIMUM_INTERNET_NAME_LENGTH
    {
        host = HostType::Parsed;
    }

    if end < length && s[end] == u('\\') && host != HostType::NotParsed && !has(FILE_LIKE_URI) {
        if has(V1_UNKNOWN_URI) {
            return (end, ParsingError::BadHostName);
        }
        host = HostType::NotParsed;
    } else if end < length && s[end] == u(':') {
        if has(MAY_HAVE_PORT) {
            let mut port: u32 = 0;
            idx = end + 1;
            while idx < length {
                let c = s[idx];
                if is_ascii_digit(c) {
                    port = port * 10 + u32::from(c - 0x30);
                    if port > 0xFFFF {
                        break;
                    }
                } else if c == u('/') || c == u('?') || c == u('#') {
                    break;
                } else if has(ALLOW_ANY_OTHER_HOST) && !has(V1_UNKNOWN_URI) {
                    host = HostType::NotParsed;
                    break;
                } else {
                    return (idx, ParsingError::BadPort);
                }
                idx += 1;
            }
            if port > 0xFFFF {
                if has(ALLOW_ANY_OTHER_HOST) {
                    host = HostType::NotParsed;
                } else {
                    return (idx, ParsingError::BadPort);
                }
            }
        } else {
            host = HostType::NotParsed;
        }
    }

    if host == HostType::NotParsed {
        if has(ALLOW_ANY_OTHER_HOST) {
            end = idx;
            while end < length && !matches!(s[end], 0x2F | 0x3F | 0x23) {
                end += 1;
            }
        } else if has(V1_UNKNOWN_URI) {
            // An unknown scheme may name the host "." or "..".
            let mut dot_found = false;
            end = idx;
            while end < length {
                let c = s[end];
                if dot_found && matches!(c, 0x2F | 0x3F | 0x23) {
                    break;
                } else if end < idx + 2 && c == u('.') {
                    dot_found = true;
                } else {
                    return (idx, ParsingError::BadHostName);
                }
                end += 1;
            }
        } else if has(MUST_HAVE_AUTHORITY) || has(MAIL_TO_LIKE_URI) {
            return (idx, ParsingError::BadHostName);
        }
    }
    (end, ParsingError::None)
}

/// `DomainNameHelper.IsValid` with `iri: true`: the host length up to a
/// delimiter, or `None`.
fn dns_is_valid(hostname: &[u16], not_implicit_file: bool) -> Option<usize> {
    let iri_invalid = |c: u16| {
        c <= 0x20
            || (0x7F..=0x9F).contains(&c)
            || matches!(
                c,
                0x21 | 0x22
                    | 0x23
                    | 0x24
                    | 0x25
                    | 0x26
                    | 0x27
                    | 0x28
                    | 0x29
                    | 0x2A
                    | 0x2B
                    | 0x2C
                    | 0x2F
                    | 0x3A
                    | 0x3B
                    | 0x3C
                    | 0x3D
                    | 0x3E
                    | 0x3F
                    | 0x40
                    | 0x5B
                    | 0x5C
                    | 0x5D
                    | 0x5E
                    | 0x60
                    | 0x7B
                    | 0x7C
                    | 0x7D
                    | 0x7E
            )
    };
    let mut hostname = hostname;
    if let Some(k) = hostname.iter().position(|&c| iri_invalid(c)) {
        let c = hostname[k];
        if is_slash(c) || (not_implicit_file && matches!(c, 0x3A | 0x3F | 0x23)) {
            hostname = &hostname[..k];
        } else {
            return None;
        }
    }
    let length = hostname.len();
    if length == 0 {
        return None;
    }
    let is_dot = |c: u16| matches!(c, 0x2E | 0x3002 | 0xFF0E | 0xFF61);
    loop {
        let first = *hostname.first()?;
        if first < 0xA0 && !(is_ascii_letter(first) || is_ascii_digit(first)) {
            return None;
        }
        let dot = hostname.iter().position(|&c| is_dot(c));
        let label = &hostname[..dot.unwrap_or(hostname.len())];
        let mut label_length = label.len();
        // A non-ASCII label is measured as its ACE form would roughly be.
        if label.iter().any(|&c| c > 0x7F) {
            label_length += 4 + label.iter().filter(|&&c| c > 0xFF).count();
        }
        if !(1..=63).contains(&label_length) {
            return None;
        }
        match dot {
            None => return Some(length),
            Some(d) => {
                hostname = &hostname[d + 1..];
                if hostname.is_empty() {
                    return Some(length);
                }
            }
        }
    }
}

/// `UncNameHelper.IsValid`. On success `end` moves to the delimiter.
fn unc_is_valid(
    name: &[u16],
    start: usize,
    returned_end: &mut usize,
    not_implicit_file: bool,
) -> bool {
    let mut end = *returned_end;
    if start == end {
        return false;
    }
    let delimiter = |c: u16| is_slash(c) || (not_implicit_file && matches!(c, 0x3A | 0x3F | 0x23));
    let mut valid_short_name = false;
    let mut i = start;
    while i < end {
        let c = at(name, i);
        if delimiter(c) {
            end = i;
            break;
        } else if c == u('.') {
            i += 1;
            break;
        }
        if is_letter(c) || c == u('-') || c == u('_') {
            valid_short_name = true;
        } else if !is_ascii_digit(c) {
            return false;
        }
        i += 1;
    }
    if !valid_short_name {
        return false;
    }
    while i < end {
        let c = at(name, i);
        if delimiter(c) {
            end = i;
            break;
        } else if c == u('.') {
            if !valid_short_name || (i > start && at(name, i - 1) == u('.')) {
                return false;
            }
            valid_short_name = false;
        } else if c == u('-') || c == u('_') {
            if !valid_short_name {
                return false;
            }
        } else if is_letter(c) || is_ascii_digit(c) {
            valid_short_name = true;
        } else {
            return false;
        }
        i += 1;
    }
    if i > start && at(name, i - 1) == u('.') {
        valid_short_name = true;
    }
    if !valid_short_name {
        return false;
    }
    *returned_end = end;
    true
}

/// `IPv4AddressHelper.IsValid`.
fn ipv4_is_valid(
    name: &[u16],
    start: usize,
    end: &mut usize,
    allow_ipv6: bool,
    not_implicit_file: bool,
    unknown_scheme: bool,
) -> bool {
    if allow_ipv6 || unknown_scheme {
        ipv4_is_valid_canonical(name, start, end, allow_ipv6, not_implicit_file)
    } else {
        ipv4_parse_non_canonical(name, start, end, not_implicit_file)
    }
}

/// `IPv4AddressHelper.IsValidCanonical`: four dotted decimal parts, no
/// leading zero.
fn ipv4_is_valid_canonical(
    name: &[u16],
    mut start: usize,
    end: &mut usize,
    allow_ipv6: bool,
    not_implicit_file: bool,
) -> bool {
    let mut dots = 0;
    let mut number: u32 = 0;
    let mut have_number = false;
    let mut first_char_is_zero = false;
    while start < *end {
        let c = at(name, start);
        if allow_ipv6 {
            if c == u(']') || c == u('/') || c == u('%') {
                break;
            }
        } else if is_slash(c) || (not_implicit_file && matches!(c, 0x3A | 0x3F | 0x23)) {
            break;
        }
        if is_ascii_digit(c) {
            let digit = u32::from(c - 0x30);
            if !have_number && digit == 0 {
                if start + 1 < *end && at(name, start + 1) == u('0') {
                    return false;
                }
                first_char_is_zero = true;
            }
            have_number = true;
            number = number * 10 + digit;
            if number > 0xFF {
                return false;
            }
        } else if c == u('.') {
            if !have_number || (number > 0 && first_char_is_zero) {
                return false;
            }
            dots += 1;
            have_number = false;
            number = 0;
            first_char_is_zero = false;
        } else {
            return false;
        }
        start += 1;
    }
    let valid = dots == 3 && have_number;
    if valid {
        *end = start;
    }
    valid
}

/// `IPv4AddressHelper.ParseNonCanonical`: one to four parts in decimal,
/// octal (`0` prefix) or hex (`0x`). `end` moves to a delimiter even when the
/// value then turns out out of range, as .NET's does.
fn ipv4_parse_non_canonical(
    name: &[u16],
    start: usize,
    end: &mut usize,
    not_implicit_file: bool,
) -> bool {
    const MAX_IPV4_VALUE: u64 = 0xFFFF_FFFF;
    let mut ch: u16 = 0;
    let mut current_value: u64 = 0;
    let mut at_least_one_char = false;
    let mut dot_count = 0;
    let mut current = start;
    while current < *end {
        ch = at(name, current);
        current_value = 0;
        let mut base = 10u64;
        if ch == u('0') {
            current += 1;
            at_least_one_char = true;
            if current < *end {
                ch = at(name, current);
                if ch == u('x') || ch == u('X') {
                    base = 16;
                    current += 1;
                    at_least_one_char = false;
                } else {
                    base = 8;
                }
            }
        }
        while current < *end {
            ch = at(name, current);
            let digit = u64::from(hex_value(ch));
            if digit >= base {
                break;
            }
            current_value = current_value * base + digit;
            if current_value > MAX_IPV4_VALUE {
                return false;
            }
            at_least_one_char = true;
            current += 1;
        }
        if current < *end && ch == u('.') {
            if dot_count >= 3 || !at_least_one_char || current_value > 0xFF {
                return false;
            }
            dot_count += 1;
            at_least_one_char = false;
            current += 1;
            continue;
        }
        break;
    }
    if !at_least_one_char {
        return false;
    } else if current >= *end {
    } else if is_slash(ch) || (not_implicit_file && matches!(ch, 0x3A | 0x3F | 0x23)) {
        *end = current;
    } else {
        return false;
    }
    match dot_count {
        0 => true,
        1 => current_value <= 0xFF_FFFF,
        2 => current_value <= 0xFFFF,
        3 => current_value <= 0xFF,
        _ => false,
    }
}

/// `IPv6AddressHelper.InternalIsValid` with `validateStrictAddress: false`.
/// `start` is just after `[`. On success `end` moves past `]`.
fn ipv6_is_valid(name: &[u16], mut start: usize, end: &mut usize) -> bool {
    let e = *end;
    let mut sequence_count = 0;
    let mut sequence_length = 0;
    let mut have_compressor = false;
    let mut have_ipv4_address = false;
    let mut have_prefix = false;
    let mut expecting_number = true;
    let mut last_sequence: usize = 1;

    if at(name, start) == u(':') && (start + 1 >= e || at(name, start + 1) != u(':')) {
        return false;
    }
    let mut i = start;
    while i < e {
        let c = at(name, i);
        let digit = if have_prefix {
            is_ascii_digit(c)
        } else {
            is_ascii_hex(c)
        };
        if digit {
            sequence_length += 1;
            expecting_number = false;
            i += 1;
            continue;
        }
        if sequence_length > 4 {
            return false;
        }
        if sequence_length != 0 {
            sequence_count += 1;
            last_sequence = i - sequence_length;
        }
        // `goto case` from the scope id lands on `]` or `/`.
        let mut case = c;
        if case == u('%') {
            loop {
                i += 1;
                if i == e {
                    return false;
                }
                let c = at(name, i);
                if c == u(']') || c == u('/') {
                    case = c;
                    break;
                }
            }
        }
        match case {
            0x5D => {
                // `]`: the address ends; the loop leaves with i == end + 1.
                start = i;
                i = e + 1;
                continue;
            }
            0x3A => {
                if i > 0 && at(name, i - 1) == u(':') {
                    if have_compressor {
                        return false;
                    }
                    have_compressor = true;
                    expecting_number = false;
                } else {
                    expecting_number = true;
                }
            }
            0x2F => {
                if sequence_count == 0 || have_prefix {
                    return false;
                }
                have_prefix = true;
                expecting_number = true;
            }
            0x2E => {
                if have_ipv4_address {
                    return false;
                }
                let mut j = e;
                if !ipv4_is_valid(name, last_sequence, &mut j, true, false, false) {
                    return false;
                }
                sequence_count += 1;
                have_ipv4_address = true;
                sequence_length = 0;
                i = j;
                continue;
            }
            _ => return false,
        }
        sequence_length = 0;
        i += 1;
    }
    if have_prefix && !(1..=2).contains(&sequence_length) {
        return false;
    }
    let expected = 8 + usize::from(have_prefix);
    let count_ok = if have_compressor {
        sequence_count < expected
    } else {
        sequence_count == expected
    };
    if !expecting_number && sequence_length <= 4 && count_ok {
        if i == e + 1 {
            *end = start + 1;
            return true;
        }
        return false;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::uri_accepts;

    /// Each case and its result come from `new Uri(s, UriKind.RelativeOrAbsolute)`
    /// on .NET 10.0.14 for Linux (the scratch probe).
    #[test]
    fn matches_the_dotnet_constructor() {
        let accepted = [
            "https://example.test/path?q=1",
            "http://x:65535/",
            "http:x",
            "",
            "EventQueueGet",
            " x ",
            "c:\\win",
            "/unix/path",
            "\\\\server\\share",
            "http://[::1]/",
            "http://256.1.1.1/",
            "foo://../x",
            "mailto:a@b.c",
            "file:///etc",
            "%41:x",
            "http://_\u{fc}/",
            "http://\u{200e}/",
            "secondlife:///app/agent/1/about",
            "hop://grid.test:8002/Region/1/2/3",
        ];
        let refused = [
            "https://:example.test/x",
            "http://x:65536/",
            "http://x:8a/",
            "http://",
            "a:b",
            "c:win",
            "http://[1::2::3]/",
            "foo://.../x",
            "foo://x\\y",
            "http://x\\y",
            "mailto:a@b:99999",
            "file://a b/x",
            "http://_\u{20ac}/",
            "http://\u{fffe}/",
            "\\\\\u{200e}\\x",
        ];
        for text in accepted {
            assert!(uri_accepts(text), "{text:?}");
        }
        for text in refused {
            assert!(!uri_accepts(text), "{text:?}");
        }
    }

    #[test]
    fn scheme_length_and_long_strings() {
        // A 1,024-character scheme is allowed and 1,025 is too long. A long
        // path has no limit.
        assert!(uri_accepts(&format!("{}:x", "a".repeat(1024))));
        assert!(!uri_accepts(&format!("{}:x", "a".repeat(1025))));
        assert!(uri_accepts(&format!("http://x/{}", "b".repeat(70_000))));
    }
}
