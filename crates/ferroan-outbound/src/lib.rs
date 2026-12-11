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
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework/OutboundUrlFilter.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// and
//   src/libraries/Common/src/System/Net/IPv4AddressHelper.Common.cs
//   (ParseNonCanonical)
//   dotnet/runtime v10.0.14
//
// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// The IPv4 parser remains available under the MIT license. The Tranquillity
// port remains available under BSD-3-Clause. Both form part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause AND MIT

//! The outbound URL filter: the host list a `[Network]` key carries, the
//! address test over it, and the `Uri` authority the test judges.
//!
//! This is the part of P4.32 (Q333) that is not the request module. Q602 moved
//! it here, out of `crates/ferroan-region/src/script_http.rs`, because
//! [`ferroan-modules`](../../ferroan-modules/README.md) has to ask the same
//! question about the URL a dynamic texture's `Image` command names, and
//! `ferroan-region` is a region binary: depending on it would put axum, hyper,
//! reqwest, sqlx and tokio plus ten workspace crates on the macOS and Windows
//! legs of a drawing library. `ferroan-region` depends on this crate and
//! re-uses it, so the filter has one implementation and the request module's
//! behaviour is unchanged.
//!
//! The C# is `Source/OpenSim.Framework/OutboundUrlFilter.cs` at the pin in
//! [docs/REFERENCES.md](../../../docs/REFERENCES.md): the lists, the range test,
//! the host exceptions and their refresh, and `CheckAllowed`. The IPv4 parser is
//! `IPv4AddressHelper.Common.cs`'s `ParseNonCanonical`, which .NET ships and
//! which the filter's host test needs. Name lookup is injected as a [`Dns`], so
//! nothing here opens a socket.
//!
//! The refusals report under the `script-http` route, the limit ids P4.32
//! recorded in [docs/LIMITS.md](../../../docs/LIMITS.md); this crate owns three
//! of them, `script-http.value-bytes`, `script-http.filter-entries` and
//! `script-http.host-bytes`, and keeps their route so the document does not
//! move under them.

use std::collections::BTreeMap;

use ferroan_diag::{Kind, refuse};
/// Ferroan cap for one header name, header value, or parameter string.
pub const VALUE_BYTE_CAP: usize = 8_192;

/// Ferroan cap. The pin does not limit filter entries.
pub const FILTER_ENTRY_CAP: usize = 256;

/// Ferroan cap for one host name. DNS labels stop at 253 bytes.
pub const HOST_BYTE_CAP: usize = 253;

pub const ROUTE: &str = "script-http";

pub const TICKS_PER_SECOND: i64 = 10_000_000;

pub const DEFAULT_BLACKLIST: &str = "0.0.0.0/8|10.0.0.0/8|100.64.0.0/10|127.0.0.0/8|169.254.0.0/16|172.16.0.0/12|192.0.0.0/24|192.0.2.0/24|192.88.99.0/24|192.168.0.0/16|198.18.0.0/15|198.51.100.0/24|203.0.113.0/24|224.0.0.0/4|240.0.0.0/4|255.255.255.255/32";

/// Which outside size was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Url,
    Request,
    HeaderCount,
    Value,
    Parameters,
    Pending,
    ThrottleKeys,
    FilterEntries,
    Host,
}

/// One address a resolver returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpAnswer {
    V4(u32),
    Mapped(u32),
    V6,
}

/// Injected name lookup. An IPv4 literal does not use the map.
#[derive(Clone, Debug, Default)]
pub struct Dns {
    hosts: BTreeMap<String, Vec<IpAnswer>>,
}

impl Dns {
    pub fn insert(&mut self, host: impl Into<String>, answers: Vec<IpAnswer>) {
        self.hosts.insert(host.into(), answers);
    }

    /// The answers for `host`, or `Err(())` when none can be had. The unit error
    /// is the pin's own shape and not an oversight: `CheckAllowed`
    /// (`OutboundUrlFilter.cs` 432) catches every lookup failure and allows the
    /// URL, so there is nothing to recover and nothing to report. Q602 made
    /// this public when the filter moved out of `ferroan-region`; the signature
    /// is the one it had there.
    #[allow(clippy::result_unit_err)]
    pub fn lookup(&self, host: &str) -> Result<Vec<IpAnswer>, ()> {
        if let Some(ip) = parse_v4(host) {
            return Ok(vec![IpAnswer::V4(ip)]);
        }
        if let Some(bytes) = parse_ipv6_literal(host) {
            // D155: an unspecified address is not treated as a resolver failure.
            // The pin's catch allows it; this filter refuses it.
            if let Some(ip) = mapped_v4(&bytes) {
                return Ok(vec![IpAnswer::Mapped(ip)]);
            }
            return Ok(vec![IpAnswer::V6]);
        }
        self.hosts.get(host).cloned().ok_or(())
    }
}

/// An IPv4 address `System.Uri` would accept: one to four parts, each decimal,
/// octal (a leading `0`) or hex (`0x`). The last part fills the remaining bytes.
/// `None` when the whole string is not that address.
pub fn parse_v4(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    let value = parse_non_canonical(bytes, 0, &mut end)?;
    if end != bytes.len() {
        return None;
    }
    Some(value)
}

/// `IPv4AddressHelper.ParseNonCanonical` for a `notImplicitFile` URI.
fn parse_non_canonical(name: &[u8], start: usize, end: &mut usize) -> Option<u32> {
    const DECIMAL: i32 = 10;
    const OCTAL: i32 = 8;
    const HEX: i32 = 16;
    const MAX: i64 = u32::MAX as i64;
    let limit = *end;
    let mut parts = [0i64; 3];
    let mut current_value: i64 = 0;
    let mut at_least_one = false;
    let mut dot_count = 0usize;
    let mut current = start;
    let mut ch = 0u8;
    while current < limit {
        ch = name[current];
        current_value = 0;
        let mut number_base = DECIMAL;
        if ch == b'0' {
            current += 1;
            at_least_one = true;
            if current < limit {
                ch = name[current];
                if ch == b'x' || ch == b'X' {
                    number_base = HEX;
                    current += 1;
                    at_least_one = false;
                } else {
                    number_base = OCTAL;
                }
            }
        }
        while current < limit {
            ch = name[current];
            let digit = hex_value(ch);
            if digit >= number_base {
                break;
            }
            current_value = current_value * i64::from(number_base) + i64::from(digit);
            if current_value > MAX {
                return None;
            }
            at_least_one = true;
            current += 1;
        }
        if current < limit && ch == b'.' {
            if dot_count >= 3 || !at_least_one || current_value > 0xFF {
                return None;
            }
            parts[dot_count] = current_value;
            dot_count += 1;
            at_least_one = false;
            current += 1;
            continue;
        }
        break;
    }
    if !at_least_one {
        return None;
    }
    if current < limit {
        if !matches!(ch, b'/' | b'\\' | b':' | b'?' | b'#') {
            return None;
        }
        *end = current;
    }
    let value = match dot_count {
        0 => current_value,
        1 if current_value <= 0x00FF_FFFF => (parts[0] << 24) | current_value,
        2 if current_value <= 0xFFFF => (parts[0] << 24) | (parts[1] << 16) | current_value,
        3 if current_value <= 0xFF => {
            (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | current_value
        }
        _ => return None,
    };
    u32::try_from(value).ok()
}

fn hex_value(byte: u8) -> i32 {
    match byte {
        b'0'..=b'9' => i32::from(byte - b'0'),
        b'a'..=b'f' => i32::from(byte - b'a') + 10,
        b'A'..=b'F' => i32::from(byte - b'A') + 10,
        _ => 0xFF,
    }
}

pub fn format_v4(ip: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        ip >> 24,
        (ip >> 16) & 255,
        (ip >> 8) & 255,
        ip & 255
    )
}

/// The 16 bytes of an IPv6 literal, with or without the brackets `Uri.Host` keeps.
fn parse_ipv6_literal(text: &str) -> Option<[u8; 16]> {
    let inner = text
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(text);
    if inner.is_empty() || inner.contains('%') {
        return None;
    }
    let (left, right, compressed) = if let Some((head, tail)) = inner.split_once("::") {
        if tail.contains("::") {
            return None;
        }
        (head, tail, true)
    } else {
        (inner, "", false)
    };
    let left_groups = parse_ipv6_side(left, right.is_empty())?;
    let right_groups = parse_ipv6_side(right, true)?;
    let total = left_groups.len() + right_groups.len();
    let zeros = if compressed {
        if total > 7 {
            return None;
        }
        8 - total
    } else if total == 8 {
        0
    } else {
        return None;
    };
    let mut bytes = [0u8; 16];
    let mut index = 0usize;
    for group in left_groups
        .into_iter()
        .chain(std::iter::repeat_n(0u16, zeros))
        .chain(right_groups)
    {
        let pair = group.to_be_bytes();
        bytes[index] = pair[0];
        bytes[index + 1] = pair[1];
        index += 2;
    }
    Some(bytes)
}

fn parse_ipv6_side(text: &str, allow_v4: bool) -> Option<Vec<u16>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let bits: Vec<&str> = text.split(':').collect();
    if bits.iter().any(|bit| bit.is_empty()) {
        return None;
    }
    let mut groups = Vec::new();
    for (index, bit) in bits.iter().enumerate() {
        let last = index + 1 == bits.len();
        if last && allow_v4 && bit.contains('.') {
            let ip = parse_v4(bit)?;
            groups.push((ip >> 16) as u16);
            groups.push((ip & 0xFFFF) as u16);
        } else if bit.len() > 4 || !bit.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        } else {
            groups.push(u16::from_str_radix(bit, 16).ok()?);
        }
    }
    Some(groups)
}

fn mapped_v4(bytes: &[u8; 16]) -> Option<u32> {
    if bytes[0..10].iter().all(|byte| *byte == 0) && bytes[10] == 0xff && bytes[11] == 0xff {
        Some(u32::from_be_bytes([
            bytes[12], bytes[13], bytes[14], bytes[15],
        ]))
    } else {
        None
    }
}

/// `Uri.Host` for an IPv6 address: brackets, compressed zeros, and a mapped
/// address as `::ffff:a.b.c.d`.
fn format_ipv6_host(bytes: &[u8; 16]) -> String {
    if let Some(ip) = mapped_v4(bytes) {
        return format!("[::ffff:{}]", format_v4(ip));
    }
    let mut groups = [0u16; 8];
    for index in 0..8 {
        groups[index] = u16::from_be_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
    }
    let mut best_at = 0usize;
    let mut best_len = 0usize;
    let mut index = 0usize;
    while index < 8 {
        if groups[index] == 0 {
            let start = index;
            while index < 8 && groups[index] == 0 {
                index += 1;
            }
            let len = index - start;
            if len > best_len {
                best_at = start;
                best_len = len;
            }
        } else {
            index += 1;
        }
    }
    if best_len < 2 {
        best_len = 0;
    }
    let mut body = String::new();
    let mut index = 0usize;
    while index < 8 {
        if best_len >= 2 && index == best_at {
            body.push_str("::");
            index += best_len;
            continue;
        }
        if !body.is_empty() && !body.ends_with("::") {
            body.push(':');
        }
        body.push_str(&format!("{:x}", groups[index]));
        index += 1;
    }
    if body.is_empty() {
        body.push_str("::");
    }
    format!("[{body}]")
}

/// `::ffff:a.b.c.d`, a dotted IPv4 address, or any other IPv6 text.
pub fn parse_ip_answer(text: &str) -> Option<IpAnswer> {
    if let Some(ip) = parse_v4(text) {
        return Some(IpAnswer::V4(ip));
    }
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("::ffff:")
        && let Some(ip) = parse_v4(rest)
    {
        return Some(IpAnswer::Mapped(ip));
    }
    if text.contains(':') {
        return Some(IpAnswer::V6);
    }
    None
}

pub fn as_v4(answer: IpAnswer) -> Option<u32> {
    match answer {
        IpAnswer::V4(ip) | IpAnswer::Mapped(ip) => Some(ip),
        IpAnswer::V6 => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cidr {
    network: u32,
    prefix: u8,
}

impl Cidr {
    fn contains(self, ip: u32) -> bool {
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
        };
        ip & mask == self.network
    }

    fn text(self) -> String {
        format!("{}/{}", format_v4(self.network), self.prefix)
    }
}

/// Normalized network and whether it contains `ip`, or `None` when the text is not a network.
pub fn cidr_contains(text: &str, ip: &str) -> Option<(String, bool)> {
    let cidr = parse_cidr(text)?;
    let addr = parse_v4(ip)?;
    Some((cidr.text(), cidr.contains(addr)))
}

/// A network LukeSkywalker.IPNetwork would keep, or invalid.
fn parse_cidr(text: &str) -> Option<Cidr> {
    let (addr, bits) = text.split_once('/')?;
    let ip = parse_v4(addr)?;
    if bits.is_empty() || bits.len() > 2 || !bits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let prefix: u32 = bits.parse().ok()?;
    if prefix > 32 {
        return None;
    }
    let prefix = prefix as u8;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Some(Cidr {
        network: ip & mask,
        prefix,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sock {
    addr: u32,
    port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HostEx {
    host: String,
    port: u16,
    addresses: Vec<u32>,
}

/// Parsed blacklist or exception list, in entry order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedList {
    pub networks: Vec<String>,
    pub endpoints: Vec<String>,
    pub hosts: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Filter {
    networks: Vec<Cidr>,
    endpoints: Vec<Sock>,
    except_networks: Vec<Cidr>,
    except_endpoints: Vec<Sock>,
    hosts: Vec<HostEx>,
    refresh_ticks: i64,
    next_refresh: i64,
}

#[derive(Clone, Debug)]
pub struct UrlParts {
    pub scheme: String,
    /// Empty, or the userinfo without the trailing `@`. `AbsoluteUri` keeps it.
    pub userinfo: String,
    pub host: String,
    pub port: u16,
    pub path: String,
    pub absolute: String,
}

pub fn parse_http_url(input: &str) -> Option<UrlParts> {
    // `new Uri` trims. The authority ends at `/`, `?` or `#`. A `\` in the host
    // is not a URI. A second `@` is not userinfo. A `\` in the path becomes `/`.
    let input = input.trim();
    let (scheme, rest) = input.split_once("://")?;
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" || rest.is_empty() {
        return None;
    }
    let default_port = if scheme == "https" { 443 } else { 80 };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut authority = &rest[..end];
    let tail = &rest[end..];
    if authority.contains('\\') || authority.matches('@').count() > 1 {
        return None;
    }
    let mut userinfo = String::new();
    if let Some(index) = authority.rfind('@') {
        userinfo = authority[..index].to_owned();
        authority = &authority[index + 1..];
    }
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        split_ipv6(authority, default_port)?
    } else {
        split_host_port(authority, default_port)?
    };
    let host = canonical_host(&host)?;
    let mut parts = UrlParts {
        scheme,
        userinfo,
        host,
        port,
        path: normalize_tail(tail),
        absolute: String::new(),
    };
    parts.absolute = absolute_of(&parts);
    Some(parts)
}

/// The port `Uri.Port` answers when the authority carries none, for the
/// schemes the outbound gate can meet. `http` and `https` are the ports
/// [`parse_http_url`] already answers; `ftp` is the registered default the
/// `send-ftp-exception-port` oracle case measures at the pin. A scheme with
/// no registered default answers -1 in the pin's `Uri`, which matches no
/// endpoint and no host exception; 0 matches none either unless a config
/// posts a `:0` entry. That reading is Ferroan's and is recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
fn default_port(scheme: &str) -> u16 {
    match scheme {
        "http" => 80,
        "https" => 443,
        "ftp" => 21,
        _ => 0,
    }
}

/// RFC 3986's scheme: an alpha first character, then alphanumerics and `+`,
/// `-` and `.`. [`parse_http_url`] answers the narrower all-alpha rule its
/// two schemes need; the gate over every absolute URI takes the wider one.
fn is_uri_scheme(scheme: &str) -> bool {
    let mut characters = scheme.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphabetic())
        && characters.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '-' | '.')
        })
}

/// `Uri.TryCreate(input, UriKind.Absolute)` over every scheme that carries an
/// authority, with the same authority rules [`parse_http_url`] models: the
/// scheme is [`is_uri_scheme`]'s, the authority ends at `/`, `?` or `#`,
/// carries no `\` and at most one `@`, the host is [`canonical_host`]'s, and
/// the port is the authority's explicit one or [`default_port`] for the
/// scheme. `None` is the text this parse does not judge: an opaque form such
/// as `mailto:x@y`, which `Uri.TryCreate` accepts but carries no authority
/// for the host check to resolve, or a malformed authority. The pin's gate
/// runs `CheckAllowed` on an opaque form too, and its answer there hangs on
/// what `Uri.Host` is for the scheme and on the DNS lookup that follows — a
/// lookup that fails is `CheckAllowed`'s catch allowing it, the same the gate
/// here takes by not judging. That reading is Ferroan's and is recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
pub fn parse_absolute_url(input: &str) -> Option<UrlParts> {
    // `new Uri` trims, as in `parse_http_url`.
    let input = input.trim();
    let (scheme, rest) = input.split_once("://")?;
    if !is_uri_scheme(scheme) || rest.is_empty() {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let default = default_port(&scheme);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let mut authority = &rest[..end];
    let tail = &rest[end..];
    if authority.contains('\\') || authority.matches('@').count() > 1 {
        return None;
    }
    let mut userinfo = String::new();
    if let Some(index) = authority.rfind('@') {
        userinfo = authority[..index].to_owned();
        authority = &authority[index + 1..];
    }
    if authority.is_empty() {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        split_ipv6(authority, default)?
    } else {
        split_host_port(authority, default)?
    };
    let host = canonical_host(&host)?;
    let mut parts = UrlParts {
        scheme,
        userinfo,
        host,
        port,
        path: normalize_tail(tail),
        absolute: String::new(),
    };
    parts.absolute = absolute_of(&parts);
    Some(parts)
}

/// Dotted decimal for an IPv4 literal, `Uri.Host` for an IPv6 literal, or the
/// lower-case name. A shape `Uri` rejects is `None`.
fn canonical_host(host: &str) -> Option<String> {
    if host.starts_with('[') {
        return parse_ipv6_literal(host).map(|bytes| format_ipv6_host(&bytes));
    }
    if let Some(ip) = parse_v4(host) {
        return Some(format_v4(ip));
    }
    if !is_dns_host(host) {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

fn is_dns_host(host: &str) -> bool {
    if host.is_empty() || host.contains("..") || host.starts_with('.') {
        return false;
    }
    let body = host.strip_suffix('.').unwrap_or(host);
    !body.is_empty()
        && body
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn split_ipv6(authority: &str, default_port: u16) -> Option<(String, u16)> {
    let close = authority.find(']')?;
    if close == 0 {
        return None;
    }
    let host = authority[..=close].to_owned();
    let rest = &authority[close + 1..];
    if rest.is_empty() {
        return Some((host, default_port));
    }
    let port_text = rest.strip_prefix(':')?;
    if port_text.is_empty() {
        return Some((host, default_port));
    }
    if !port_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port: u32 = port_text.parse().ok()?;
    if port > 65_535 {
        return None;
    }
    Some((host, port as u16))
}

fn normalize_tail(tail: &str) -> String {
    let split_at = tail.find(['?', '#']).unwrap_or(tail.len());
    let (path, rest) = tail.split_at(split_at);
    let path = path.replace('\\', "/");
    if path.is_empty() {
        format!("/{rest}")
    } else {
        format!("{path}{rest}")
    }
}

fn split_host_port(authority: &str, default_port: u16) -> Option<(String, u16)> {
    if let Some((host, port_text)) = authority.rsplit_once(':') {
        if host.is_empty() || host.contains(':') {
            return None;
        }
        // `http://8.8.8.8:/` is the default port. `Uri.AbsoluteUri` omits it.
        if port_text.is_empty() {
            return Some((host.to_owned(), default_port));
        }
        if !port_text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port: u32 = port_text.parse().ok()?;
        if port > 65_535 {
            return None;
        }
        return Some((host.to_owned(), port as u16));
    }
    Some((authority.to_owned(), default_port))
}

fn absolute_of(parts: &UrlParts) -> String {
    let path = if parts.path.is_empty() {
        "/"
    } else {
        &parts.path
    };
    let user = if parts.userinfo.is_empty() {
        String::new()
    } else {
        format!("{}@", parts.userinfo)
    };
    let default_port = if parts.scheme == "https" { 443 } else { 80 };
    if parts.port == default_port {
        format!("{}://{user}{}{path}", parts.scheme, parts.host)
    } else {
        format!(
            "{}://{user}{}:{}{path}",
            parts.scheme, parts.host, parts.port
        )
    }
}

pub fn allowed_answers(filter: &Filter, answers: &[IpAnswer], port: u16) -> bool {
    let mut found = false;
    for answer in answers {
        let Some(ip) = as_v4(*answer) else {
            continue;
        };
        found = true;
        if !filter.v4_allowed(ip, port) {
            return false;
        }
    }
    found
}

/// `CheckAllowed` over one URL the request module sends: `parse_http_url`,
/// which answers only `http` and `https`, then the host lookup and the port.
///
/// `None` answers the text that is not a URL at all, which the caller refuses
/// before it reaches the filter. `Some(true)` is the lookup failure
/// `CheckAllowed`'s catch allows: a DNS error does not stop the script.
pub fn allowed_http(filter: &mut Filter, url: &str, now_seconds: i64, dns: &Dns) -> Option<bool> {
    let parts = parse_http_url(url)?;
    allowed(filter, &parts.host, parts.port, now_seconds, dns)
}

/// `CheckAllowed` over one absolute URI of any scheme, which is what
/// `Uri.TryCreate(url, UriKind.Absolute)` hands the filter.
///
/// Two callers ask this: the `SendRemoteData` gate (`XMLRPCModule.cs` 385–389)
/// and the dynamic texture's `Image` command
/// (`VectorRenderModule.cs` 999), which logs and draws its error box when the
/// answer is not true. `ftp://127.0.0.1/x` is therefore refused like an http
/// one, because `CheckAllowed` judges `url.Host` and `url.Port` whatever the
/// scheme is.
///
/// `None` answers the text that is not an absolute URI. The pin then returns
/// without fetching and without filtering, and `uri is null` at 1007 is the
/// same null the refusal at 1000 gives.
pub fn allowed_absolute(
    filter: &mut Filter,
    url: &str,
    now_seconds: i64,
    dns: &Dns,
) -> Option<bool> {
    let parts = parse_absolute_url(url)?;
    allowed(filter, &parts.host, parts.port, now_seconds, dns)
}

fn allowed(
    filter: &mut Filter,
    host: &str,
    port: u16,
    now_seconds: i64,
    dns: &Dns,
) -> Option<bool> {
    let now = now_seconds.saturating_mul(TICKS_PER_SECOND);
    filter.refresh(now, dns);
    let answers = match dns.lookup(host) {
        Ok(answers) => answers,
        Err(()) => return Some(true),
    };
    Some(allowed_answers(filter, &answers, port))
}

impl Filter {
    pub fn new(
        blacklist: &str,
        except: &str,
        refresh_minutes: i32,
        now_ticks: i64,
        dns: &Dns,
    ) -> Result<Self, Bound> {
        let black = parse_config_list(blacklist, false, dns)?;
        let exceptions = parse_config_list(except, true, dns)?;
        let refresh_ticks = if refresh_minutes > 0 {
            i64::from(refresh_minutes) * 60 * TICKS_PER_SECOND
        } else {
            0
        };
        let mut hosts = Vec::new();
        for (host, port) in exceptions.hosts {
            let addresses = lookup_v4(dns, &host).unwrap_or_default();
            hosts.push(HostEx {
                host,
                port,
                addresses,
            });
        }
        Ok(Self {
            networks: black.networks,
            endpoints: black.endpoints,
            except_networks: exceptions.networks,
            except_endpoints: exceptions.endpoints,
            hosts,
            refresh_ticks,
            next_refresh: now_ticks.saturating_add(refresh_ticks),
        })
    }

    pub fn refresh(&mut self, now_ticks: i64, dns: &Dns) {
        if self.refresh_ticks <= 0 || self.hosts.is_empty() || now_ticks < self.next_refresh {
            return;
        }
        let current = self.hosts.clone();
        let mut next = Vec::with_capacity(current.len());
        for held in current {
            match lookup_v4(dns, &held.host) {
                Some(addresses) if describe(&addresses) != describe(&held.addresses) => {
                    next.push(HostEx {
                        host: held.host,
                        port: held.port,
                        addresses,
                    });
                }
                _ => next.push(held),
            }
        }
        self.hosts = next;
        self.next_refresh = now_ticks.saturating_add(self.refresh_ticks);
    }

    pub fn address_allowed(&self, answer: IpAnswer, port: u16) -> bool {
        let Some(ip) = as_v4(answer) else {
            return false;
        };
        self.v4_allowed(ip, port)
    }

    fn v4_allowed(&self, ip: u32, port: u16) -> bool {
        if !in_list(ip, port, &self.networks, &self.endpoints) {
            return true;
        }
        if in_list(ip, port, &self.except_networks, &self.except_endpoints) {
            return true;
        }
        self.hosts
            .iter()
            .any(|exception| exception.port == port && exception.addresses.contains(&ip))
    }
}

fn in_list(ip: u32, port: u16, networks: &[Cidr], endpoints: &[Sock]) -> bool {
    networks.iter().any(|network| network.contains(ip))
        || endpoints
            .iter()
            .any(|end| end.addr == ip && end.port == port)
}

fn lookup_v4(dns: &Dns, host: &str) -> Option<Vec<u32>> {
    let answers = dns.lookup(host).ok()?;
    let v4: Vec<u32> = answers
        .into_iter()
        .filter_map(|answer| match answer {
            IpAnswer::V4(ip) => Some(ip),
            IpAnswer::Mapped(_) | IpAnswer::V6 => None,
        })
        .collect();
    if v4.is_empty() { None } else { Some(v4) }
}

fn describe(addresses: &[u32]) -> String {
    let mut parts: Vec<String> = addresses.iter().copied().map(format_v4).collect();
    parts.sort();
    parts.join(", ")
}

struct RawList {
    networks: Vec<Cidr>,
    endpoints: Vec<Sock>,
    hosts: Vec<(String, u16)>,
}

fn parse_config_list(text: &str, host_names: bool, dns: &Dns) -> Result<RawList, Bound> {
    let mut networks = Vec::new();
    let mut endpoints = Vec::new();
    let mut hosts = Vec::new();
    let mut count = 0usize;
    for entry in text.split('|').filter(|entry| !entry.is_empty()) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        if entry.len() > VALUE_BYTE_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_VALUE_BYTES,
                Kind::Hard,
                VALUE_BYTE_CAP as u64,
                entry.len() as u64,
                ROUTE,
            );
            return Err(Bound::Value);
        }
        count += 1;
        if count > FILTER_ENTRY_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_FILTER_ENTRIES,
                Kind::Hard,
                FILTER_ENTRY_CAP as u64,
                count as u64,
                ROUTE,
            );
            return Err(Bound::FilterEntries);
        }
        if entry.contains('/') {
            if let Some(cidr) = parse_cidr(entry) {
                networks.push(cidr);
            }
            continue;
        }
        let Some(parts) = parse_http_url(&format!("http://{entry}")) else {
            continue;
        };
        if parts.host.len() > HOST_BYTE_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_HOST_BYTES,
                Kind::Hard,
                HOST_BYTE_CAP as u64,
                parts.host.len() as u64,
                ROUTE,
            );
            return Err(Bound::Host);
        }
        if host_names && parse_v4(&parts.host).is_none() {
            hosts.push((parts.host, parts.port));
            continue;
        }
        if let Some(ip) = parse_v4(&parts.host) {
            endpoints.push(Sock {
                addr: ip,
                port: parts.port,
            });
            continue;
        }
        if let Some(addresses) = lookup_v4(dns, &parts.host) {
            for addr in addresses {
                endpoints.push(Sock {
                    addr,
                    port: parts.port,
                });
            }
        }
    }
    Ok(RawList {
        networks,
        endpoints,
        hosts,
    })
}

/// Formats a list the way the fixture line does. Invalid entries are dropped.
pub fn explain_list(text: &str, host_names: bool, dns: &Dns) -> Result<ParsedList, Bound> {
    let raw = parse_config_list(text, host_names, dns)?;
    Ok(ParsedList {
        networks: raw.networks.iter().map(|cidr| cidr.text()).collect(),
        endpoints: raw
            .endpoints
            .iter()
            .map(|end| format!("{}:{}", format_v4(end.addr), end.port))
            .collect(),
        hosts: raw
            .hosts
            .iter()
            .map(|(host, port)| format!("{host}:{port}"))
            .collect(),
    })
}
