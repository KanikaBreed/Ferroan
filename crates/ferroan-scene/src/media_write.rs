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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/World/Media/Moap/MoapModule.cs
//   (GetMediaEntry 140-171, SetMediaEntry 177-206, ClearMediaEntry 208-211,
//   SetPartMediaFlags 222-230, HandleObjectMediaUpdate 347-448,
//   HandleObjectMediaNavigateMessage 460-541, CheckFaceParam 548-557,
//   UpdateMediaUrl 565-586, CheckUrlAgainstWhitelist 588-629)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//   (CanControlPrimMedia 2569-2599, CanInteractWithPrimMedia 2602-2625,
//   GenericPrimMediaPermission 2627-2649)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//   (MediaUrl 1323-1349, ScheduleFullUpdate 3399-3414,
//   ScheduleFullAnimUpdate 3416-3435)
//   OpenMetaverse/Primitives/ObjectMedia.cs (MediaPermission 38-49,
//   MediaEntry 60-199)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The three prim media writes: the capability's UPDATE verb, the navigate
//! capability and the script-driven `SetMediaEntry`/`ClearMediaEntry`.
//!
//! Each write runs the pin's order exactly, including the orders its
//! exceptions cut short: an update checks `CanControlPrimMedia` per stored
//! face and keeps whatever faces it already wrote when a later one throws,
//! a navigate checks `CanInteractWithPrimMedia` and the whitelist before it
//! touches the entry, and a set writes the entry before the version and the
//! texture flag, so a version throw between them leaves the entry in place
//! with the flag unset. The version itself is [`update_media_url`], the
//! `x-mv:` counter of TB243, and the whitelist is [`check_url_against_whitelist`]
//! over the subset of `System.Uri` its three properties read.
//!
//! The gate answers — the Modify bit of the object permissions and the
//! owner and group membership the media entry's interact bits test — are
//! computed once on the frame thread and ride in as [`MediaGates`]; none of
//! them depends on the face, so one computation serves every iteration.
//! The face and list checks those gates run first (`CheckFaceParam`, the
//! `media[face]` index) are here, where the loops that can reach them are.

use ferroan_types::TextureFaceSet;
use uuid::Uuid;

use crate::ObjectPart;
use crate::payloads::MediaFace;
use crate::prim_appearance::{number_of_sides, parsed_entry};

/// `MediaPermission.Owner` (`ObjectMedia.cs` 38–49 at a3596616): the enum is
/// byte-backed and `FromOSD` casts the wire integer to it unchecked, so every
/// bit test reads the low byte of the stored `perms_interact`.
const PERM_OWNER: u8 = 1;
/// `MediaPermission.Group`.
const PERM_GROUP: u8 = 2;
/// `MediaPermission.Anyone`.
const PERM_ANYONE: u8 = 4;

/// One prim media write, in the shape the three pin entry points take it.
#[derive(Clone, Debug)]
pub enum MediaWrite {
    /// `HandleObjectMediaUpdate`'s `omu.FaceMedia` (347–448): the request's
    /// face list. `None` is the wire's null `FaceMedia` — a missing, empty or
    /// non-array `object_media_data` — whose `.Length` at 369 throws.
    Update {
        faces: Option<Vec<Option<MediaFace>>>,
    },
    /// `HandleObjectMediaNavigateMessage`'s `omn` (460–541): one face and the
    /// URL it navigates to.
    Navigate { face: i32, url: String },
    /// `SetMediaEntry` / `ClearMediaEntry` (177–211): one face and the entry
    /// to store, `None` for the clear. The script door runs no permission
    /// check — the pin's `SetMediaEntry` has none either.
    SetEntry { face: i32, entry: Option<MediaFace> },
}

/// What a media write ended as. Every variant is an exception class or the
/// pin's `false` return, and the capability answers each with its bad
/// request; the variant names which one, for the tests and the readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaError {
    /// The part is not in the region (352–359, 479–483): the update answers
    /// `false` and the navigate's `part.UUID` throws on the null.
    NoPart,
    /// More request faces than the prim has sides (369–376).
    TooManyFaces,
    /// The null `FaceMedia` whose `.Length` throws (369).
    NoFaceList,
    /// `CheckFaceParam` (548–557): a face below zero or at or past the side
    /// count. The `GetFace` bound answers the same exception type and is
    /// unreachable below the side count, which cannot leave 9.
    FaceInvalid,
    /// The stored list's own index bound: `media[face]` past its length
    /// (153, 494–495), or `media[i]` past the request's array in the update
    /// loop (415).
    ListIndex,
    /// `CanControlPrimMedia` or `CanInteractWithPrimMedia` answered false
    /// (2588–2590, 2620–2622).
    Denied,
    /// The whitelist refused: a null list (590–591) or no entry matched
    /// (627).
    Whitelist,
    /// `new Uri(rawUrl)` threw (593).
    BadUri,
    /// The face's entry is null where the navigate needs one (498–501).
    NullEntry,
    /// The part has no media list where the navigate needs one (491–493).
    NoList,
    /// `UpdateMediaUrl`'s `Substring` or `int.Parse` threw (574–575) — the
    /// TB243 rows.
    BadVersion,
}

/// What one media write did to the part clone. `outcome` is the pin's `false`
/// return or the exception its `catch` turned into the bad request; `wrote`
/// says whether any stored byte changed, partial writes included. The frame
/// writes a `wrote` clone back whatever the outcome — the pin mutates the
/// live part in place and an exception keeps what was already written — and
/// offers the viewer update only on success.
#[derive(Clone, Debug)]
pub(crate) struct MediaRun {
    pub outcome: Result<(), MediaError>,
    pub wrote: bool,
}

impl MediaRun {
    /// A write that ended in the pin's `true` return (447) or a completed
    /// `SetMediaEntry`.
    fn done(wrote: bool) -> Self {
        Self {
            outcome: Ok(()),
            wrote,
        }
    }

    /// A write that ended before it changed anything.
    fn refused(error: MediaError) -> Self {
        Self {
            outcome: Err(error),
            wrote: false,
        }
    }

    /// A write that threw after it had already changed something. The pin
    /// keeps those changes in memory; so does this, and the frame persists
    /// them with the rest (docs/found/Q609.md records the one difference:
    /// the pin's own save does not run for a write that threw).
    fn partial(error: MediaError, wrote: bool) -> Self {
        Self {
            outcome: Err(error),
            wrote,
        }
    }
}

/// The gate answers one media write needs, computed once on the frame thread
/// from the same [`crate::object_permissions::ActionPermissions`] every other
/// object gate reads. None of them depends on the face or the entry, so one
/// computation serves every loop iteration.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MediaGates {
    /// `GetObjectPermissions(agentID, sog, false)` carrying the Modify bit
    /// (`CanControlPrimMedia` 2593–2598): the lock is never stripped here and
    /// an administrator answers the pin's `IsAdministrator` arm.
    control: bool,
    /// `agentID.Equals(part.OwnerID)` (`GenericPrimMediaPermission`
    /// 2637–2640).
    owner: bool,
    /// `IsGroupMember(part.GroupID, agentID, 0)` (2641–2646): with a powers
    /// argument of 0 the pin's second clause `(gmd.GroupPowers & 0) == 0` is
    /// true for any membership data, so any membership in the part's group
    /// answers.
    group: bool,
}

impl MediaGates {
    /// The three answers, from the frame's part, root and actor.
    pub(crate) fn new(control: bool, owner: bool, group: bool) -> Self {
        Self {
            control,
            owner,
            group,
        }
    }
}

/// `CheckFaceParam` (548–557): a face below zero, or at or past the side
/// count, throws. Both throws are `ArgumentException` and the capability
/// answers each with the bad request, so one variant carries both.
fn check_face_param(face: i32, sides: i32) -> Result<(), MediaError> {
    if face < 0 || face >= sides {
        return Err(MediaError::FaceInvalid);
    }
    Ok(())
}

/// `CanControlPrimMedia`'s face and entry half (2569–2599 over
/// `GetMediaEntry` 140–171): the face check, then the stored entry — a null
/// entry, or no list at all, answers that the face can be controlled, which
/// is how a stranger creates the first media on a prim. The Modify bit
/// itself is [`MediaGates::control`].
fn can_control(
    gates: &MediaGates,
    entries: Option<&[Option<MediaFace>]>,
    face: usize,
    sides: i32,
) -> Result<bool, MediaError> {
    check_face_param(face as i32, sides)?;
    let Some(entries) = entries else {
        // 148–151: no list means no entry, and 2583–2585 reads a null entry
        // as controllable.
        return Ok(true);
    };
    match entries.get(face) {
        // 153: `media[face]` past the list throws before any answer.
        None => Err(MediaError::ListIndex),
        Some(None) => Ok(true),
        Some(Some(_)) => Ok(gates.control),
    }
}

/// `CanInteractWithPrimMedia` (2602–2625): the same face and entry half,
/// then the entry's own interact bits through [`generic_prim_media_permission`].
fn can_interact(
    gates: &MediaGates,
    entries: Option<&[Option<MediaFace>]>,
    face: i32,
    sides: i32,
) -> Result<bool, MediaError> {
    check_face_param(face, sides)?;
    let Some(entries) = entries else {
        return Ok(true);
    };
    match entries.get(face as usize) {
        None => Err(MediaError::ListIndex),
        Some(None) => Ok(true),
        Some(Some(entry)) => Ok(generic_prim_media_permission(gates, entry.perms_interact)),
    }
}

/// `GenericPrimMediaPermission` (2627–2649): Anyone answers for everyone, the
/// Owner bit for the part's owner and the Group bit for a member of the
/// part's group. The commented-out administrator branch (2630–2631) stays
/// commented: an administrator with no bit granted is refused here exactly
/// as at the pin. The bits read the low byte, because `FromOSD`'s
/// `(MediaPermission)` cast truncates the wire integer mod 256.
fn generic_prim_media_permission(gates: &MediaGates, perms: i32) -> bool {
    let perms = perms as u8;
    if perms & PERM_ANYONE == PERM_ANYONE {
        return true;
    }
    if perms & PERM_OWNER == PERM_OWNER && gates.owner {
        return true;
    }
    if perms & PERM_GROUP == PERM_GROUP && gates.group {
        return true;
    }
    false
}

/// `UpdateMediaUrl` (565–586), including TB243's four stored-value results.
///
/// An empty current value takes the first version, `x-mv:0000000001/` and the
/// update id. Otherwise the version is the ten UTF-16 code units at offset 5 —
/// `Substring(5, 10)`, which throws past the end of a shorter string — read by
/// `int.Parse`: trimmed of surrounding ASCII whitespace, one optional ASCII
/// sign, then ASCII digits, and a value that must fit an `Int32`. The pin's
/// runtime rejects the Unicode digits and the non-ASCII whitespace a reader
/// might expect (probes: fullwidth digits, NBSP and U+2000 all throw), which
/// is the ASCII reading below. The increment is C#'s unchecked `++version`, so
/// `i32::MAX` wraps to `i32::MIN`, and `{0:D10}` writes a sign and ten
/// zero-padded digits — `D10` of `i32::MIN` is `-2147483648`, its digits all
/// ten of them.
///
/// The update id is the calling agent for a capability write and `UUID.Zero`
/// for a script-driven set (196), which is why the caller passes it.
pub(crate) fn update_media_url(current: &str, update_id: Uuid) -> Result<String, MediaError> {
    if current.is_empty() {
        // 567–570. The pin's `string.IsNullOrEmpty` also covers a null cell;
        // Ferroan's `media_url` column reads empty.
        return Ok(format!("x-mv:0000000001/{update_id}"));
    }
    // 574: `Substring(5, 10)` — ten UTF-16 code units, as .NET counts them,
    // and an argument-range throw when the string holds fewer than fifteen.
    let units: Vec<u16> = current.encode_utf16().take(15).collect();
    if units.len() < 15 {
        return Err(MediaError::BadVersion);
    }
    let version = parse_clr_int32(&units[5..15]).ok_or(MediaError::BadVersion)?;
    // 576: `"x-mv:{0:D10}/{1}"` with the unchecked increment.
    Ok(format!(
        "x-mv:{}/{update_id}",
        format_d10(version.wrapping_add(1))
    ))
}

/// `int.Parse` on the ten-unit slice: the whitespace and sign rules
/// [`update_media_url`] documents. Non-ASCII units fail — the pin's runtime
/// throws on the fullwidth digits the probe holds — and so does anything that
/// does not fit an `Int32` in either direction.
fn parse_clr_int32(units: &[u16]) -> Option<i32> {
    const PLUS: u16 = b'+' as u16;
    const MINUS: u16 = b'-' as u16;
    const ZERO: u16 = b'0' as u16;
    let mut start = 0;
    let mut end = units.len();
    while start < end && is_clr_whitespace(units[start]) {
        start += 1;
    }
    while end > start && is_clr_whitespace(units[end - 1]) {
        end -= 1;
    }
    let digits = &units[start..end];
    let (negative, digits) = match digits.first().copied() {
        Some(PLUS) => (false, &digits[1..]),
        Some(MINUS) => (true, &digits[1..]),
        _ => (false, digits),
    };
    if digits.is_empty() {
        // 575's FormatException: a lone sign, or an empty slice.
        return None;
    }
    let mut value: i64 = 0;
    for &unit in digits {
        if !(ZERO..=ZERO + 9).contains(&unit) {
            return None;
        }
        value = value * 10 + i64::from(unit - ZERO);
        if value > 2_147_483_648 {
            // The OverflowException bound: ten ASCII digits cannot pass
            // 2 147 483 648 in either sign, and the accumulate stays inside
            // an `i64` whatever the slice holds.
            return None;
        }
    }
    let signed = if negative { -value } else { value };
    i32::try_from(signed).ok()
}

/// The whitespace `int.Parse` trims: the ASCII class the probe holds. The
/// pin's runtime leaves NBSP, U+2000 and U+3000 untrimmed (probe), so a
/// non-ASCII unit at either edge fails the digit test below instead.
fn is_clr_whitespace(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0D | 0x20)
}

/// `string.Format("{0:D10}", value)`: a sign and ten zero-padded digits.
/// `i32::MIN`'s magnitude is ten digits, so the sign costs nothing.
fn format_d10(value: i32) -> String {
    let magnitude = value.unsigned_abs();
    if value < 0 {
        format!("-{magnitude:010}")
    } else {
        format!("{magnitude:010}")
    }
}

/// `CheckUrlAgainstWhitelist` (588–629). A null list matches nothing (590–
/// 591), before the `new Uri` at 593 — so a null list and a malformed URL
/// together answer false, not the throw. Each entry loses one trailing `*`
/// first (599–601); what remains with a leading `*` matches the host alone
/// (605–614), and anything else matches `Authority + AbsolutePath` as a
/// prefix (616–625). The `Err` is the `UriFormatException` the `catch` turns
/// into the bad request.
///
/// The pin's `StartsWith` (620) carries no `StringComparison` and reads the
/// current culture; the probes hold it case-sensitive under six cultures and
/// equal for canonically equivalent text, while `Contains` (610) is ordinal.
/// The port compares bytes, which matches every probed ASCII pair; the
/// normalization equivalence, the probes and what they leave out are
/// docs/found/Q609.md.
pub(crate) fn check_url_against_whitelist(
    url: &str,
    whitelist: Option<&[String]>,
) -> Result<bool, MediaError> {
    let Some(whitelist) = whitelist else {
        return Ok(false);
    };
    let url = parse_uri(url).ok_or(MediaError::BadUri)?;
    for entry in whitelist {
        let mut pattern = entry.as_str();
        // 599–601: a line-ending wildcard is removed first, so `"*"` itself
        // empties the pattern and matches everything through the prefix
        // branch below.
        if let Some(stripped) = pattern.strip_suffix('*') {
            pattern = stripped;
        }
        // 605–614: a line-starting wildcard matches the host only, and an
        // entry whose host part does not match falls through to the next
        // entry — the pin's `if`/`else` never reaches the prefix branch for
        // it.
        if let Some(host_part) = pattern.strip_prefix('*') {
            if url.host.contains(host_part) {
                return Ok(true);
            }
            continue;
        }
        // 616–625: authority plus absolute path, as a prefix.
        let mut matched = url.authority.clone();
        matched.push_str(&url.path);
        if matched.starts_with(pattern) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The three `System.Uri` properties `CheckUrlAgainstWhitelist` reads: `Host`
/// (610), and `Authority` with `AbsolutePath` (618). `None` is the
/// `UriFormatException`.
struct ParsedUrl {
    host: String,
    authority: String,
    path: String,
}

/// `new Uri(text)` for the whitelist's needs, over the subset the probes
/// hold (docs/found/Q609.md lists what the subset leaves out):
///
/// * A scheme is an ASCII letter then letters, digits, `+`, `-` and `.`, two
///   characters or more, then `:` — `a:b` throws. It reads lowercased.
/// * A text with no scheme is a Unix implicit file path: `/relative` reads
///   host-less with its own path, `//x` reads as `file://x/`, and anything
///   else throws.
/// * `news`, `data`, `urn` and `view-source` are opaque even with a `//`:
///   the rest, query and fragment cut, is the whole path and the host and
///   authority stay empty. Unknown schemes are opaque without a `//` and
///   hierarchical with one (`ab:x` and `ab://x/y`).
/// * `mailto` reads an address: the first `@` splits a userinfo that never
///   holds another, and the rest is a host with an optional port.
/// * `file` needs its `//` — `file:relative` throws — and allows an empty
///   host (`file:///tmp/x`). `http`, `https` and `ftp` need a non-empty
///   valid host; unknown schemes allow an empty one (`sips:///x`).
/// * A host is an IPv6 literal in brackets — brackets stay in `Host` and
///   `Authority` and the hex content lowercases — a dotted name whose labels
///   hold letters, digits, `-` and `_`, or an all-digit name that `inet_aton`
///   expands (`1.2.3` reads `1.2.0.3`, `01.2.3.4` reads `1.2.3.4`). A leading
///   or doubled dot throws, a single trailing dot stays, and with three or
///   more labels a last label starting with `_` throws (`x.y._` against
///   `x._.y` and `com._`). Unicode letters are letters: `ü.com` reads as
///   itself, with no punycode step.
/// * A port is ASCII digits up to 65 535, an empty one reads as absent, and
///   `Authority` omits it only at the scheme's default — 80, 443, 21 or
///   mailto's 25.
/// * The path is the rest up to the first `?` or `#`, empty becoming `/` for
///   a hierarchical scheme — but the rooted form is the exception and does
///   not cut: .NET reads `new Uri("/relative?x=1#frag")` as an absolute URI
///   with empty host and authority whose `AbsolutePath` is
///   `/relative%3Fx=1%23frag` (probe), keeping the `?` and `#` as escaped
///   path text, and the pin's `Authority + AbsolutePath` match reads the
///   escaped whole, so the rooted branch below returns the text uncut.
///   .NET re-escapes the hierarchical path too — a space reads `%20` and a
///   non-ASCII byte its UTF-8 escapes — and this port keeps the text as it
///   arrived; a whitelist pattern that depends on that escaping diverges,
///   and docs/found/Q609.md records it.
fn parse_uri(text: &str) -> Option<ParsedUrl> {
    let bytes = text.as_bytes();
    let mut end = 0;
    if bytes.first().is_some_and(u8::is_ascii_alphabetic) {
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric()
                || bytes[end] == b'+'
                || bytes[end] == b'-'
                || bytes[end] == b'.')
        {
            end += 1;
        }
        if end >= 2 && bytes.get(end) == Some(&b':') {
            let scheme = text[..end].to_ascii_lowercase();
            return parse_known_scheme(&scheme, &text[end + 1..]);
        }
    }
    if let Some(rest) = text.strip_prefix("//") {
        // The scheme-relative form: `//x` reads as `file://x/` (probe).
        let (host, authority, path) = parse_authority(rest, "file")?;
        return Some(ParsedUrl {
            host,
            authority,
            path,
        });
    }
    if text.starts_with('/') {
        // The rooted form does not cut: .NET keeps the `?` and `#` as
        // escaped path text (probe: `new Uri("/relative?x=1#frag")` reads
        // `AbsolutePath` `/relative%3Fx=1%23frag`), so the pin's
        // `Authority + AbsolutePath` match reads the escaped whole. Cutting
        // here, as the hierarchical siblings do, would introduce the
        // divergence the uncut form avoids.
        return Some(ParsedUrl {
            host: String::new(),
            authority: String::new(),
            path: text.to_owned(),
        });
    }
    None
}

/// The scheme table above. `rest` is everything after the colon.
fn parse_known_scheme(scheme: &str, rest: &str) -> Option<ParsedUrl> {
    match scheme {
        "news" | "data" | "urn" | "view-source" => Some(ParsedUrl {
            host: String::new(),
            authority: String::new(),
            path: cut_query(rest).to_owned(),
        }),
        "mailto" => {
            let address = cut_query(rest);
            // The first `@` splits the userinfo, which never holds another
            // (probe: `mailto:a@b@:25` throws, as `http://u@@x.com/p` does).
            let hostpart = match address.find('@') {
                Some(at) => &address[at + 1..],
                None => address,
            };
            if hostpart.contains('@') {
                return None;
            }
            let (host, port) = split_host_port(hostpart)?;
            let host = validate_host(host)?;
            Some(ParsedUrl {
                authority: with_port(&host, port, scheme),
                host,
                path: String::new(),
            })
        }
        "file" => {
            // `file` needs its `//` (probe: `file:relative` and `file:`
            // throw) and allows an empty host.
            let (host, authority, path) = parse_authority(rest.strip_prefix("//")?, scheme)?;
            Some(ParsedUrl {
                host,
                authority,
                path,
            })
        }
        "http" | "https" | "ftp" => {
            let (host, authority, path) = parse_authority(rest.strip_prefix("//")?, scheme)?;
            if host.is_empty() {
                // `http:///p` throws: these three need a host.
                return None;
            }
            Some(ParsedUrl {
                host,
                authority,
                path,
            })
        }
        _ => {
            if let Some(rest) = rest.strip_prefix("//") {
                let (host, authority, path) = parse_authority(rest, scheme)?;
                Some(ParsedUrl {
                    host,
                    authority,
                    path,
                })
            } else {
                Some(ParsedUrl {
                    host: String::new(),
                    authority: String::new(),
                    path: cut_query(rest).to_owned(),
                })
            }
        }
    }
}

/// The authority and path of a hierarchical rest: the authority runs to the
/// first `/`, `?` or `#`, the first `@` splits a userinfo that never holds
/// another, and the path is the rest up to the first `?` or `#`, empty
/// becoming `/`.
fn parse_authority(rest: &str, scheme: &str) -> Option<(String, String, String)> {
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority_text, tail) = rest.split_at(cut);
    let hostpart = match authority_text.find('@') {
        Some(at) => &authority_text[at + 1..],
        None => authority_text,
    };
    if hostpart.contains('@') {
        // Probe: `http://x@y@z/p` and `http://u@@x.com/p` throw.
        return None;
    }
    let (host, port) = split_host_port(hostpart)?;
    let host = validate_host(host)?;
    let path = cut_query(tail);
    let path = if path.is_empty() {
        "/".to_owned()
    } else {
        path.to_owned()
    };
    Some((host.clone(), with_port(&host, port, scheme), path))
}

/// The host and port of an authority's host half. A bracketed IPv6 literal
/// keeps its brackets and only the text after `]` may carry a port; anything
/// else splits at the last colon.
fn split_host_port(hostpart: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = hostpart.strip_prefix('[') {
        let close = rest.find(']')?;
        // The host is the literal through its `]`; only the text after it
        // may carry the port.
        let host = &hostpart[..close + 2];
        let after = &rest[close + 1..];
        let port = match after.strip_prefix(':') {
            Some("") => None,
            Some(digits) => Some(parse_port(digits)?),
            None if after.is_empty() => None,
            None => return None,
        };
        return Some((host, port));
    }
    match hostpart.rfind(':') {
        Some(at) => {
            let (host, digits) = (&hostpart[..at], &hostpart[at + 1..]);
            if digits.is_empty() {
                // Probe: `http://x.com:/p` reads with no port.
                Some((host, None))
            } else {
                Some((host, Some(parse_port(digits)?)))
            }
        }
        None => Some((hostpart, None)),
    }
}

/// The port digits: ASCII only, up to 65 535, leading zeros reading their
/// value (probe: `:00080` reads 80 and drops at the http default). A sign, a
/// space or a letter throws.
fn parse_port(digits: &str) -> Option<u16> {
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: u32 = digits.parse().ok()?;
    u16::try_from(value).ok()
}

/// `Authority`'s port half: the port when it differs from the scheme's
/// default, and nothing otherwise (probe: `http://x:80` and `https://x:443`
/// read bare, `http://x:0` keeps its zero, `sips://x:5061` keeps its port).
fn with_port(host: &str, port: Option<u16>, scheme: &str) -> String {
    let default = match scheme {
        "http" => Some(80),
        "https" => Some(443),
        "ftp" => Some(21),
        "mailto" => Some(25),
        _ => None,
    };
    match port {
        Some(port) if Some(port) != default => format!("{host}:{port}"),
        _ => host.to_owned(),
    }
}

/// The host of an authority half, validated and normalised: lowercased,
/// brackets kept on an IPv6 literal, the all-digit `inet_aton` expansion, and
/// the label rules above. `None` is the `UriFormatException`.
fn validate_host(host: &str) -> Option<String> {
    if let Some(rest) = host.strip_prefix('[') {
        // The IPv6 literal: brackets stay (probe: `Host` reads `[::1]`), the
        // hex content lowercases (probe: `[::FFFF:...]` reads `::ffff:...`),
        // and the content must hold at least one colon.
        let inner = rest.strip_suffix(']')?;
        if inner.is_empty() || !inner.contains(':') {
            return None;
        }
        if !inner
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
        {
            return None;
        }
        return Some(format!("[{}]", inner.to_ascii_lowercase()));
    }
    if host.starts_with('.') || host.contains("..") {
        // Probe: `.x.com` and `x..com` throw.
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let all_digits = labels
        .iter()
        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()));
    if all_digits
        && labels.len() <= 4
        && let Some(expanded) = expand_ipv4(&labels)
    {
        return Some(expanded);
    }
    // With three or more labels a last label starting with `_` throws —
    // probe: `x.y._`, `x.com._` and `x.net._` throw while `x._.y`, `com._`
    // and `x._` do not.
    if labels.len() >= 3 && labels[labels.len() - 1].starts_with('_') {
        return None;
    }
    for label in &labels {
        if label.is_empty() {
            // Only the single trailing dot may leave one, and the doubled
            // and leading dots are already refused above.
            continue;
        }
        if !label
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
        {
            return None;
        }
    }
    Some(host.to_lowercase())
}

/// `inet_aton`'s legacy packing for an all-digit host of four labels or
/// fewer: the leading labels take the high bytes and the last one the rest,
/// so `1.2.3` reads `1.2.0.3`, `1.2` reads `1.0.0.2` and `1` reads `0.0.0.1`
/// (probe). A part over 255 leaves the host a name — `999.1.1.1` reads as
/// itself — and leading zeros read decimal (`01.2.3.4` reads `1.2.3.4`).
fn expand_ipv4(labels: &[&str]) -> Option<String> {
    let last = *labels.last()?;
    let head = &labels[..labels.len() - 1];
    let mut value: u64 = 0;
    for (index, label) in head.iter().enumerate() {
        let part: u64 = label.parse().ok()?;
        if part > 255 {
            return None;
        }
        value |= part << (24 - 8 * index as u32);
    }
    let width = 8 * (5 - labels.len()) as u32;
    let last_part: u64 = last.parse().ok()?;
    if width < 64 && last_part >= (1u64 << width) {
        return None;
    }
    value |= last_part;
    Some(format!(
        "{}.{}.{}.{}",
        (value >> 24) & 0xff,
        (value >> 16) & 0xff,
        (value >> 8) & 0xff,
        value & 0xff
    ))
}

/// The text up to the first `?` or `#`: query and fragment belong to neither
/// the authority nor the `AbsolutePath` (probe: `http://x.com/a?b#c` reads
/// `/a`).
fn cut_query(text: &str) -> &str {
    text.find(['?', '#']).map_or(text, |at| &text[..at])
}

/// `SetPartMediaFlags` (222–230): the face's texture entry — auto-created at
/// its inherited default when the face has none, as `GetFace` does — with
/// the `MediaFlags` bit set or cleared. The write is the stored texture
/// bytes parsed, the one face set, and the whole entry serialised back, so
/// every other face and the default survive the flag.
fn set_media_flag(part: &mut ObjectPart, face: usize, flag: bool) -> Result<(), MediaError> {
    let mut entry = parsed_entry(&part.shape.texture);
    // `GetFace` throws past `MAX_FACES`; the callers pass a face below the
    // side count, which cannot leave 9, so this only answers the bound
    // rather than trusting it.
    entry
        .apply_face(
            face,
            &TextureFaceSet {
                media_flags: Some(flag),
                ..TextureFaceSet::default()
            },
        )
        .map_err(|_| MediaError::FaceInvalid)?;
    part.shape.texture = entry.to_bytes();
    Ok(())
}

/// The version half of `UpdateMediaUrl` (565–586): the stored `MediaUrl`
/// column takes the next version, and the throw leaves the column alone.
fn bump_version(part: &mut ObjectPart, update_id: Uuid) -> Result<(), MediaError> {
    let next = update_media_url(&part.media_url, update_id)?;
    part.media_url = next;
    Ok(())
}

/// `HandleObjectMediaUpdate` (347–448). The caller resolved the part; a
/// missing one answered before this ran. `faces` is the request's
/// `object_media_data` array — `None` is the wire's null `FaceMedia`, whose
/// `.Length` at 369 throws — and `gates` the `CanControlPrimMedia` answers
/// the frame computed once.
///
/// The two list shapes take the pin's two branches. A part with no media
/// list takes the request's list as it is, at the request's length, with no
/// permission check on any face, and every non-null write flags its face —
/// that branch has no put-back, so the flags stand. A part with a list walks
/// its own stored entries and checks each face, writing the request's entry
/// over it — a null included — and calling the flag write for the non-null
/// ones, because the pin clears a face through the texture update and never
/// through the flag (417–419); but the branch's put-back at 434 then
/// restores the texture the walk started from, erasing those flags (TB336),
/// so a completed walk keeps its entries and none of its bits. A stored list
/// longer than the request's throws at the first face the gate admits; a
/// stored list longer than the side count throws in the gate's own
/// `CheckFaceParam`. Either way the faces written before the throw stay
/// written, and with them the flags the walk set, because a throw skips the
/// put-back — as at the pin. The version at 440 runs last: in this branch it
/// runs after the put-back, so its throw keeps the faces and the restored
/// texture and skips the update's schedule; in the listless branch it keeps
/// the flags too.
pub(crate) fn run_update(
    part: &mut ObjectPart,
    faces: Option<Vec<Option<MediaFace>>>,
    gates: &MediaGates,
    agent: Uuid,
) -> MediaRun {
    let Some(incoming) = faces else {
        // 369: the null `FaceMedia`'s `.Length` throws inside the `catch`.
        return MediaRun::refused(MediaError::NoFaceList);
    };
    let sides = number_of_sides(&part.shape);
    if incoming.len() as i64 > i64::from(sides) {
        // 369–376: more entries than the prim has faces.
        return MediaRun::refused(MediaError::TooManyFaces);
    }
    let mut wrote = false;
    if part.shape.media_entries.is_none() {
        // 378–397: the request's list becomes the stored list as it is —
        // the pin assigns the list at 383 before it writes any flag — and
        // every non-null entry then flags its face. The branch runs no
        // permission check, and that is the pin's own shape, not a hole:
        // the `CanControlPrimMedia` gate lives only in the existing-list
        // branch (415), because a prim with no media list carries no entry
        // to control — the pin frames a null entry as controllable so media
        // can be created (2583–2585), and this branch is that creation. A
        // stranger writing the first media to a listless prim gets 200 here
        // as at the pin. The order is parity: a flag write cannot fail
        // below the side count (the bound is 45), so no observable path
        // runs the flags before the list, and the pin's in-memory order —
        // list first, flags after — is the one recorded.
        part.shape.media_entries = Some(incoming);
        wrote = true;
        let stored_len = part.shape.media_entries.as_ref().map_or(0, Vec::len);
        for face in 0..stored_len {
            let non_null = part
                .shape
                .media_entries
                .as_ref()
                .is_some_and(|list| list.get(face).is_some_and(Option::is_some));
            if non_null && let Err(error) = set_media_flag(part, face, true) {
                return MediaRun::partial(error, wrote);
            }
        }
    } else {
        // 400–434: the stored list walks its own length. The side count is
        // stable across the loop — the flag writes touch the texture, never
        // the shape fields the count reads — and the list borrow ends at
        // each step, so the flag's texture write can take the part again.
        let stored_len = part.shape.media_entries.as_ref().map_or(0, Vec::len);
        // 411: the texture copy the put-back at 434 stores. The property's
        // getter decodes a new entry from the bytes on every read and its
        // setter re-encodes on every write (`PrimitiveBaseShape.cs` 287–300
        // at Pin10), so each flag the loop writes lands on a copy the next
        // read never sees, and 434 restores the input texture: a completed
        // existing-list update keeps no media bit it wrote (TB336). The
        // capture is the pin's `te`; the put-back runs only when the loop
        // completes — a throw at the gate (413) or the index (415) jumps to
        // the handler's catch and 434 never runs, so the flags written
        // before it stay.
        let texture_before = part.shape.texture.clone();
        for face in 0..stored_len {
            let control = match part.shape.media_entries.as_ref() {
                Some(list) => can_control(gates, Some(list.as_slice()), face, sides),
                // The branch above proved the list exists and nothing in
                // the loop removes it.
                None => Ok(true),
            };
            let control = match control {
                Ok(control) => control,
                // The gate's own `CheckFaceParam` throw: the faces
                // written before it stay written.
                Err(error) => return MediaRun::partial(error, wrote),
            };
            if !control {
                // 413: a face the agent does not control is skipped, and
                // the update still answers true (447) with the version
                // bumped.
                continue;
            }
            let Some(item) = incoming.get(face) else {
                // 415: `omu.FaceMedia[i]` past the request's array throws.
                return MediaRun::partial(MediaError::ListIndex, wrote);
            };
            if let Some(list) = part.shape.media_entries.as_mut()
                && let Some(slot) = list.get_mut(face)
            {
                *slot = item.clone();
            }
            wrote = true;
            if item.is_some()
                && let Err(error) = set_media_flag(part, face, true)
            {
                return MediaRun::partial(error, wrote);
            }
        }
        // 434: `part.Shape.Textures = te;` — the put-back that erases the
        // walk's flags. The pin stores its decoded copy, which re-encodes
        // the input; this stores the input bytes, so a canonical texture
        // comes back byte-identical and a non-canonical one keeps the bytes
        // it arrived with rather than a third encoding (docs/found/Q609.md).
        part.shape.texture = texture_before;
    }
    // 440: the version, after every face write. Its throw keeps the faces
    // and flags and skips the schedule at 443. A version that ran always
    // changed the column — the first version differs from the empty one and
    // an increment differs from its stored value — so the write stands even
    // when no face did.
    if let Err(error) = bump_version(part, agent) {
        return MediaRun::partial(error, wrote);
    }
    MediaRun::done(true)
}

/// `HandleObjectMediaNavigateMessage` (460–541). The caller resolved the
/// part. The gate runs first — `CanInteractWithPrimMedia` at 485, whose own
/// `CheckFaceParam` and `media[face]` throws reach the `catch` — and only
/// then the list and entry nulls (491–501), the whitelist (503–514), the
/// URL write (528) and the version (530). A version throw keeps the URL the
/// pin already wrote.
pub(crate) fn run_navigate(
    part: &mut ObjectPart,
    face: i32,
    url: &str,
    gates: &MediaGates,
    agent: Uuid,
) -> MediaRun {
    let sides = number_of_sides(&part.shape);
    match can_interact(gates, part.shape.media_entries.as_deref(), face, sides) {
        Ok(true) => {}
        Ok(false) => return MediaRun::refused(MediaError::Denied),
        Err(error) => return MediaRun::refused(error),
    }
    // 491–493: media never set for this prim.
    let Some(list) = part.shape.media_entries.as_mut() else {
        return MediaRun::refused(MediaError::NoList);
    };
    // 494–495: the gate already read this index; the borrow for the write
    // re-reads it, and a miss here answers the same index throw rather
    // than panicking.
    let Some(entry) = list.get_mut(face as usize) else {
        return MediaRun::refused(MediaError::ListIndex);
    };
    // 498–501: media not set up for this face.
    let Some(entry) = entry.as_mut() else {
        return MediaRun::refused(MediaError::NullEntry);
    };
    // 503–514: the whitelist, when the entry enables it. A null list inside
    // an enabled whitelist matches nothing (590–591).
    if entry.whitelist_enable {
        match check_url_against_whitelist(url, entry.whitelist.as_deref()) {
            Ok(true) => {}
            Ok(false) => return MediaRun::refused(MediaError::Whitelist),
            Err(error) => return MediaRun::refused(error),
        }
    }
    // 528: the navigated URL.
    entry.current_url = Some(url.to_owned());
    // 530: the version. Its throw keeps the URL and skips the schedule.
    if let Err(error) = bump_version(part, agent) {
        return MediaRun::partial(error, true);
    }
    MediaRun::done(true)
}

/// `SetMediaEntry` (177–206) and `ClearMediaEntry` (208–211), the script
/// door. `entry` `None` is the clear. The order is the pin's to the letter:
/// the face check, then the early return a null entry on a listless prim
/// takes — no version, no flag, no events — then the list create or the
/// entry write, then the version with `UUID.Zero`, then the flag, `true` for
/// a set and `false` for a clear. A version throw between the entry write
/// and the flag keeps the entry and skips the flag, as at the pin.
pub(crate) fn run_set_entry(
    part: &mut ObjectPart,
    face: i32,
    entry: Option<MediaFace>,
) -> MediaRun {
    let sides = number_of_sides(&part.shape);
    if let Err(error) = check_face_param(face, sides) {
        return MediaRun::refused(error);
    }
    let face = face as usize;
    // The flag value, read before the entry moves into the list: 198 flags
    // the face for a set and clears it for the null.
    let sets_flag = entry.is_some();
    if part.shape.media_entries.is_none() && !sets_flag {
        // 185–189: nothing to set and no list to set it in — the pin
        // returns before the version, the flag and the events.
        return MediaRun::done(false);
    }
    if part.shape.media_entries.is_none() {
        // 190–191: `new MediaList(new MediaEntry[part.GetNumberOfSides()])`
        // — the list pads with nulls to the side count. The face check
        // above already proved the count at least one.
        let mut list: Vec<Option<MediaFace>> = (0..sides.max(0) as usize).map(|_| None).collect();
        match list.get_mut(face) {
            Some(slot) => *slot = entry,
            // Unreachable: `face < sides` is the list's length.
            None => return MediaRun::refused(MediaError::FaceInvalid),
        }
        part.shape.media_entries = Some(list);
    } else if let Some(list) = part.shape.media_entries.as_mut() {
        // 194–195: the stored list keeps its own length; a face past it
        // throws the index exception, and the pin's write happens in place.
        match list.get_mut(face) {
            Some(slot) => *slot = entry,
            None => return MediaRun::refused(MediaError::ListIndex),
        }
    }
    // 196: the version with `UUID.Zero` — before the flag, so its throw
    // keeps the entry write and skips the flag and the events.
    if let Err(error) = bump_version(part, Uuid::nil()) {
        return MediaRun::partial(error, true);
    }
    // 198: the flag, `true` for a set and `false` for a clear.
    if let Err(error) = set_media_flag(part, face, sets_flag) {
        // Unreachable below the side count; the bound answers rather than
        // trusting it.
        return MediaRun::partial(error, true);
    };
    // 200–202: `HasGroupChanged`, `ScheduleFullAnimUpdate` and the script
    // event. The frame stamps the change and offers the update; the event
    // has no Ferroan counterpart yet (docs/found/Q609.md).
    MediaRun::done(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gates(control: bool, owner: bool, group: bool) -> MediaGates {
        MediaGates::new(control, owner, group)
    }

    /// The blank part's shape reads six sides (a box with no cuts), and its
    /// texture is the default box bake.
    fn media_part() -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(7);
        part.owner_id = Uuid::from_u128(1);
        part.group_id = Uuid::nil();
        part
    }

    fn face() -> MediaFace {
        MediaFace {
            alt_image_enable: false,
            auto_loop: false,
            auto_play: false,
            auto_scale: false,
            auto_zoom: false,
            controls: 0,
            current_url: Some("https://one.example/a".to_owned()),
            first_click_interact: false,
            height_pixels: 0,
            home_url: None,
            perms_control: 0,
            perms_interact: 0,
            whitelist: None,
            whitelist_enable: false,
            width_pixels: 0,
        }
    }

    fn sides_of(part: &ObjectPart) -> i32 {
        number_of_sides(&part.shape)
    }

    #[test]
    fn the_blank_part_reads_six_sides() {
        assert_eq!(sides_of(&media_part()), 6);
    }

    // -- UpdateMediaUrl: TB243's four results and the boundary rows.

    #[test]
    fn the_empty_url_takes_the_first_version_with_the_update_id() {
        let id = Uuid::parse_str("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee").unwrap();
        assert_eq!(
            update_media_url("", id).unwrap(),
            "x-mv:0000000001/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
        );
    }

    #[test]
    fn a_stored_version_increments_and_keeps_the_new_id() {
        assert_eq!(
            update_media_url("x-mv:0000000001/old", Uuid::nil()).unwrap(),
            "x-mv:0000000002/00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn a_short_stored_version_throws_from_the_substring() {
        // TB243's second row: `Substring(5, 10)` past the end.
        for current in ["x-mv:", "x-mv:123456789", "garbage", "", "x"] {
            if current.is_empty() {
                // The empty column takes the first version instead.
                assert!(update_media_url(current, Uuid::nil()).is_ok());
                continue;
            }
            assert_eq!(
                update_media_url(current, Uuid::nil()),
                Err(MediaError::BadVersion),
                "{current:?}"
            );
        }
    }

    #[test]
    fn a_nonnumeric_slice_throws_from_the_parse() {
        // TB243's third row, and the probes' throws.
        for slice in [
            "x-mv:000000000X/abc", // nonnumeric ten
            "x-mv:1e3456789/abc",
            "x-mv:１２３４５６７８９０/abc", // fullwidth digits
            "x-mv: 12 345/abc",              // an inner space
            "x-mv:++5678901/abc",
            "x-mv:+/5678901/abc",
        ] {
            assert_eq!(
                update_media_url(slice, Uuid::nil()),
                Err(MediaError::BadVersion),
                "{slice:?}"
            );
        }
    }

    #[test]
    fn a_foreign_prefix_whose_slice_parses_is_incremented_and_rewritten() {
        // TB243's fourth row: any prefix, as long as the ten units at
        // offset five parse.
        assert_eq!(
            update_media_url("junk:0000000042/rest", Uuid::nil()).unwrap(),
            "x-mv:0000000043/00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn the_parse_reads_the_probes_trims_and_signs() {
        // The probe rows: trimmed ASCII whitespace, one sign, leading
        // zeros, and `-0` reading zero.
        for (current, expected) in [
            (
                "x-mv: 12       /a",
                "x-mv:0000000013/00000000-0000-0000-0000-000000000000",
            ),
            (
                "x-mv:+5        /a",
                "x-mv:0000000006/00000000-0000-0000-0000-000000000000",
            ),
            (
                "x-mv:-0        /a",
                "x-mv:0000000001/00000000-0000-0000-0000-000000000000",
            ),
            (
                "x-mv:0000000007/a",
                "x-mv:0000000008/00000000-0000-0000-0000-000000000000",
            ),
            // Seven spaces, so the slice is the ten units `\t3\n` plus them
            // and the `/a` falls outside it.
            (
                "x-mv:\t3\n       /a",
                "x-mv:0000000004/00000000-0000-0000-0000-000000000000",
            ),
        ] {
            assert_eq!(
                update_media_url(current, Uuid::nil()).unwrap(),
                expected,
                "{current:?}"
            );
        }
    }

    #[test]
    fn the_slice_counts_utf16_units_not_characters() {
        // The probe row: five astral characters are ten units, so the slice
        // holds surrogates and the parse throws. A fifteen-unit string whose
        // slice parses increments.
        assert_eq!(
            update_media_url(
                "\u{1F600}\u{1F600}\u{1F600}\u{1F600}\u{1F600}x-mv:0000000001/x",
                Uuid::nil()
            ),
            Err(MediaError::BadVersion)
        );
        assert!(update_media_url("x-mv:0000000001", Uuid::nil()).is_ok());
    }

    #[test]
    fn the_maximum_version_wraps_and_the_minimum_formats_ten_digits() {
        // The unchecked increment: `i32::MAX` wraps to `i32::MIN`, whose
        // `D10` is all ten of its digits behind the sign (probe).
        assert_eq!(
            update_media_url("x-mv:2147483647/a", Uuid::nil()).unwrap(),
            "x-mv:-2147483648/00000000-0000-0000-0000-000000000000"
        );
        // The slice is ten units, so a stored `-2147483648` reads `-214748364`
        // — the last digit falls outside the slice — and increments to
        // `-214748363`, whose `D10` pads back to ten. A stored value one
        // further, `-2147483649`, reads the same ten units and answers the
        // same: the negative slice is a sign and nine digits, which no
        // `Int32` overflows.
        assert_eq!(
            update_media_url("x-mv:-2147483648/a", Uuid::nil()).unwrap(),
            "x-mv:-0214748363/00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(
            update_media_url("x-mv:-2147483649/a", Uuid::nil()).unwrap(),
            "x-mv:-0214748363/00000000-0000-0000-0000-000000000000"
        );
        // The positive side throws one past the range: ten digits without a
        // sign reach 9 999 999 999.
        assert_eq!(
            update_media_url("x-mv:2147483648/a", Uuid::nil()),
            Err(MediaError::BadVersion)
        );
    }

    #[test]
    fn the_d10_format_matches_the_probe() {
        assert_eq!(format_d10(0), "0000000000");
        assert_eq!(format_d10(5), "0000000005");
        assert_eq!(format_d10(-5), "-0000000005");
        assert_eq!(format_d10(i32::MAX), "2147483647");
        assert_eq!(format_d10(i32::MIN), "-2147483648");
    }

    // -- The whitelist.

    fn whitelist(entries: &[&str]) -> Option<Vec<String>> {
        Some(entries.iter().map(|entry| (*entry).to_owned()).collect())
    }

    #[test]
    fn a_null_whitelist_matches_nothing_even_for_a_bad_url() {
        // 590–591 runs before the `new Uri` at 593.
        assert_eq!(check_url_against_whitelist("not a url", None), Ok(false));
        assert_eq!(
            check_url_against_whitelist("https://x.example/", None),
            Ok(false)
        );
    }

    #[test]
    fn a_bad_url_is_the_uri_throw() {
        assert_eq!(
            check_url_against_whitelist("not a url", whitelist(&["https://x.example"]).as_deref()),
            Err(MediaError::BadUri)
        );
        for url in [
            "x",
            "a:b",
            "http://x@y@z/p",
            "http://x..com/",
            "http:///p",
            "",
        ] {
            assert_eq!(
                check_url_against_whitelist(url, whitelist(&["*"]).as_deref()),
                Err(MediaError::BadUri),
                "{url:?}"
            );
        }
    }

    #[test]
    fn the_prefix_branch_matches_authority_plus_path() {
        let wl = whitelist(&["x.example/a"]);
        assert_eq!(
            check_url_against_whitelist("https://x.example/a/b", wl.as_deref()),
            Ok(true)
        );
        assert_eq!(
            check_url_against_whitelist("https://x.example/ab", wl.as_deref()),
            Ok(true)
        );
        assert_eq!(
            check_url_against_whitelist("https://x.example/", wl.as_deref()),
            Ok(false)
        );
        assert_eq!(
            check_url_against_whitelist("https://x.example.com/a", wl.as_deref()),
            Ok(false)
        );
        // The userinfo and a non-default port leave the authority, and the
        // query and fragment leave the path (probes).
        assert_eq!(
            check_url_against_whitelist("https://u:p@x.example:443/a?b#c", wl.as_deref()),
            Ok(true)
        );
        assert_eq!(
            check_url_against_whitelist("https://x.example:8443/a", wl.as_deref()),
            Ok(false)
        );
    }

    #[test]
    fn the_wildcard_branch_matches_the_host_only() {
        // 605–614: a leading wildcard never reaches the path, and its entry
        // never falls through to the prefix branch.
        let wl = whitelist(&["*example"]);
        assert_eq!(
            check_url_against_whitelist("https://one.example/a", wl.as_deref()),
            Ok(true)
        );
        // The host `Contains` reads, brackets and all — `example.com` holds
        // the pattern and matches, `nope.com` does not.
        assert_eq!(
            check_url_against_whitelist("https://example.com/a", wl.as_deref()),
            Ok(true)
        );
        assert_eq!(
            check_url_against_whitelist("https://nope.com/a", wl.as_deref()),
            Ok(false)
        );
        // The bare wildcard empties the pattern and matches everything.
        assert_eq!(
            check_url_against_whitelist(
                "https://any.example/whatever",
                whitelist(&["*"]).as_deref()
            ),
            Ok(true)
        );
        // An empty pattern matches everything through the prefix branch.
        assert_eq!(
            check_url_against_whitelist("https://any.example/x", whitelist(&[""]).as_deref()),
            Ok(true)
        );
    }

    #[test]
    fn the_host_reads_without_its_port_and_with_its_brackets() {
        // The IPv6 host keeps its brackets in `Host` (probe), and a
        // wildcard matches inside them.
        let wl = whitelist(&["*::1]"]);
        assert_eq!(
            check_url_against_whitelist("http://[::1]:8080/p", wl.as_deref()),
            Ok(true)
        );
        // The default ports drop from the authority (probes), so a pattern
        // over the authority reads bare.
        assert_eq!(
            check_url_against_whitelist(
                "http://x.example:80/p",
                whitelist(&["x.example/p"]).as_deref()
            ),
            Ok(true)
        );
        assert_eq!(
            check_url_against_whitelist(
                "https://x.example:443/p",
                whitelist(&["x.example/p"]).as_deref()
            ),
            Ok(true)
        );
        // A non-default port stays, and a pattern that expects it matches.
        assert_eq!(
            check_url_against_whitelist(
                "https://x.example:8443/p",
                whitelist(&["x.example:8443/p"]).as_deref()
            ),
            Ok(true)
        );
    }

    #[test]
    fn the_opaque_and_implicit_forms_read_as_the_probes_hold() {
        // `mailto:a@b` reads host `b` with an empty path (probe).
        assert_eq!(
            check_url_against_whitelist("mailto:a@b", whitelist(&["b"]).as_deref()),
            // The prefix branch matches authority + path: "b" + "" = "b".
            Ok(true)
        );
        // `news:comp.games` is opaque: empty authority, the rest the path.
        assert_eq!(
            check_url_against_whitelist("news:comp.games", whitelist(&["comp.games"]).as_deref()),
            Ok(true)
        );
        // `/relative` is an implicit file path (probe).
        assert_eq!(
            check_url_against_whitelist("/relative", whitelist(&["/relative"]).as_deref()),
            Ok(true)
        );
        // `//x` is scheme-relative: file host `x`, path `/`.
        assert_eq!(
            check_url_against_whitelist("//x", whitelist(&["x/"]).as_deref()),
            Ok(true)
        );
    }

    #[test]
    fn the_host_rules_follow_the_probe_table() {
        // Accepted, with the reading each probe recorded.
        for (url, host) in [
            ("http://-x.com/p", "-x.com"),
            ("http://x-.com/p", "x-.com"),
            ("http://x_y.com/p", "x_y.com"),
            ("http://ü.com/p", "ü.com"),
            ("http://x.com./p", "x.com."),
            ("http://_.x.y/p", "_.x.y"),
            ("http://x._.y/p", "x._.y"),
            ("http://com._/p", "com._"),
            ("http://x._/p", "x._"),
            ("HTTP://X.COM/P", "x.com"),
            ("http://x.com:00080/p", "x.com"),
            ("http://999.1.1.1/p", "999.1.1.1"),
            ("http://1.2.3.4.5/p", "1.2.3.4.5"),
            ("http://01.2.3.4/p", "1.2.3.4"),
            ("http://1.2/p", "1.0.0.2"),
            ("http://1/p", "0.0.0.1"),
            ("http://[::FFFF:129.144.52.38]/p", "[::ffff:129.144.52.38]"),
        ] {
            let parsed = parse_uri(url).unwrap_or_else(|| panic!("{url} should parse"));
            assert_eq!(parsed.host, host, "{url}");
        }
        // Thrown, as each probe recorded.
        for url in [
            "http://x.com._/p",
            "http://x.net._/p",
            "http://x.y._/p",
            "http://x.com._com/p",
            "http://x.com.__/p",
            "http://_.com._/p",
            "http://x..com/p",
            "http://.x.com/p",
            "http:///p",
            "http://x@y@z/p",
            "http://u@@x.com/p",
            "http://x.com:65536/p",
            "http://x.com:8o/p",
            "http://x.com:+80/p",
            "http://x.com:80:90/p",
            "file:relative",
            "file:",
            "a:b",
            "x",
            "",
        ] {
            assert!(parse_uri(url).is_none(), "{url} should throw");
        }
        // The parse reads and the whitelist matches agree on the same URL.
        assert_eq!(
            check_url_against_whitelist("http://x.com./p", whitelist(&["x.com./p"]).as_deref()),
            Ok(true)
        );
    }

    #[test]
    fn the_path_keeps_its_text_and_drops_query_and_fragment() {
        let parsed = parse_uri("http://x.example/a b?c#d").unwrap();
        assert_eq!(parsed.path, "/a b");
        assert_eq!(parsed.authority, "x.example");
        // The empty path becomes `/` for a hierarchical scheme (probe).
        assert_eq!(parse_uri("http://x.example").unwrap().path, "/");
        assert_eq!(parse_uri("http://x.example?").unwrap().path, "/");
        // An opaque scheme keeps the empty rest empty (probe: `news:`).
        assert_eq!(parse_uri("news:").unwrap().path, "");
    }

    // -- The gates.

    #[test]
    fn the_interact_bits_read_the_low_byte() {
        // `FromOSD`'s `(MediaPermission)` cast truncates mod 256, so a wire
        // value of 260 reads Anyone and 256 reads nothing (probe semantics
        // of the byte-backed enum).
        assert!(generic_prim_media_permission(
            &gates(false, false, false),
            260
        ));
        assert!(!generic_prim_media_permission(
            &gates(false, false, false),
            256
        ));
        assert!(!generic_prim_media_permission(
            &gates(false, false, false),
            0
        ));
        // The pin's commented-out administrator branch stays commented.
        assert!(!generic_prim_media_permission(
            &gates(true, false, false),
            0
        ));
    }

    #[test]
    fn the_interact_bits_test_owner_and_group() {
        assert!(generic_prim_media_permission(&gates(false, true, false), 1));
        assert!(!generic_prim_media_permission(
            &gates(false, false, false),
            1
        ));
        assert!(generic_prim_media_permission(&gates(false, false, true), 2));
        assert!(!generic_prim_media_permission(
            &gates(false, false, false),
            2
        ));
        assert!(generic_prim_media_permission(&gates(false, true, true), 3));
        assert!(generic_prim_media_permission(&gates(false, true, true), 7));
    }

    #[test]
    fn the_control_gate_reads_the_stored_entry() {
        // A null entry, or no list, is controllable by anyone (2583–2585).
        assert_eq!(
            can_control(&gates(false, false, false), None, 0, 6),
            Ok(true)
        );
        assert_eq!(
            can_control(&gates(false, false, false), Some(&[None]), 0, 6),
            Ok(true)
        );
        // A stored entry needs the Modify bit.
        let entries = [Some(face())];
        assert_eq!(
            can_control(&gates(false, false, false), Some(&entries), 0, 6),
            Ok(false)
        );
        assert_eq!(
            can_control(&gates(true, false, false), Some(&entries), 0, 6),
            Ok(true)
        );
        // The face and list bounds throw before the answer.
        assert_eq!(
            can_control(&gates(true, false, false), Some(&entries), 6, 6),
            Err(MediaError::FaceInvalid)
        );
        assert_eq!(
            can_control(&gates(true, false, false), Some(&entries), 1, 6),
            Err(MediaError::ListIndex)
        );
        // The negative face reaches the gate only through the navigate's
        // door, which takes the wire's `int`; it throws before any read.
        assert_eq!(
            can_interact(&gates(true, true, true), Some(&entries), -1, 6),
            Err(MediaError::FaceInvalid)
        );
    }

    // -- The update write.

    #[test]
    fn the_null_face_list_is_the_nre() {
        let mut part = media_part();
        let run = run_update(&mut part, None, &gates(true, true, true), Uuid::nil());
        assert_eq!(run.outcome, Err(MediaError::NoFaceList));
        assert!(!run.wrote);
        assert!(part.shape.media_entries.is_none());
        assert!(part.media_url.is_empty());
    }

    #[test]
    fn more_faces_than_sides_is_dropped() {
        // 369–376: seven entries on a six-sided prim.
        let mut part = media_part();
        let faces: Vec<Option<MediaFace>> = (0..7).map(|_| Some(face())).collect();
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::TooManyFaces));
        assert!(!run.wrote);
        assert!(part.shape.media_entries.is_none());
        // A negative side count — a box cut to −2 — answers the same drop
        // for any request, one entry included.
        let mut part = media_part();
        part.shape.profile_begin = 62_500;
        part.shape.profile_end = 62_500;
        assert_eq!(sides_of(&part), -2);
        let run = run_update(
            &mut part,
            Some(vec![Some(face())]),
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::TooManyFaces));
        assert!(!run.wrote);
    }

    #[test]
    fn the_listless_prim_takes_the_request_list_and_flags_every_face() {
        let mut part = media_part();
        let agent = Uuid::from_u128(9);
        let faces = vec![
            Some(face()),
            None,
            Some(MediaFace {
                current_url: Some("https://three.example".to_owned()),
                ..face()
            }),
        ];
        // The gate answers never run on this branch, so even a stranger's
        // update stores the list.
        let run = run_update(&mut part, Some(faces), &gates(false, false, false), agent);
        assert_eq!(run.outcome, Ok(()));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(list.len(), 3);
        assert!(list[0].is_some() && list[1].is_none() && list[2].is_some());
        // The version took the agent id.
        assert!(part.media_url.starts_with("x-mv:0000000001/"));
        assert!(part.media_url.ends_with(&agent.to_string()));
        // The flag reads back on the stored texture: faces 0 and 2 on,
        // face 1 untouched.
        let textures = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&textures, 0));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 1));
        assert!(crate::prim_appearance::face_media_flags(&textures, 2));
    }

    #[test]
    fn the_stored_list_walks_its_own_faces_and_checks_each() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face()), None, Some(face())]);
        let agent = Uuid::from_u128(9);
        let faces = vec![
            Some(MediaFace {
                current_url: Some("https://new.example/0".to_owned()),
                ..face()
            }),
            Some(MediaFace {
                current_url: Some("https://new.example/1".to_owned()),
                ..face()
            }),
        ];
        // No Modify and no stored entry on face 1: face 0 keeps its entry,
        // face 1 takes the request's entry (a null stored entry is
        // controllable), face 2 is skipped — and the update still answers
        // true with the version bumped (the probe-confirmed quirk).
        let run = run_update(&mut part, Some(faces), &gates(false, false, false), agent);
        assert_eq!(run.outcome, Ok(()));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://one.example/a")
        );
        assert_eq!(
            list[1].as_ref().unwrap().current_url.as_deref(),
            Some("https://new.example/1")
        );
        assert_eq!(
            list[2].as_ref().unwrap().current_url.as_deref(),
            Some("https://one.example/a")
        );
        // The stored column was empty, so the version is the first one and
        // takes the agent id.
        assert!(part.media_url.starts_with("x-mv:0000000001/"));
        assert!(part.media_url.ends_with(&agent.to_string()));
        // The completed walk's put-back (434) restored the input texture:
        // no face carries a media bit, not even the one whose non-null
        // write ran the flag (TB336). The walk's flag write is observable
        // only where a throw skips the put-back — the two partial rows
        // below.
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 1));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 2));
    }

    #[test]
    fn a_modify_holder_writes_every_admitted_face() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face()), Some(face())]);
        let faces = vec![
            Some(face_with_url("https://w.example/0")),
            Some(face_with_url("https://w.example/1")),
        ];
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()));
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://w.example/0")
        );
        assert_eq!(
            list[1].as_ref().unwrap().current_url.as_deref(),
            Some("https://w.example/1")
        );
        // Both faces took entries, and the put-back restored the input
        // texture over the flags the walk wrote (TB336).
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 1));
    }

    /// A malformed texture never refuses the flag write, on either branch
    /// (docs/found/Q609.md): `parsed_entry` substitutes the zero entry for
    /// any decode failure — as the pin's getter
    /// (`PrimitiveBaseShape.cs` 289–297) falls back to
    /// `new TextureEntry(UUID.Zero)` — and `apply_face`'s only failure is
    /// the face-index bound at 45, which the side count cannot reach, so no
    /// partial 400 exists on this path. The two branches then diverge only
    /// at the put-back: the listless branch's flag write re-encodes the
    /// zero decode over the malformed bytes and stands, as the pin's
    /// `SetPartMediaFlags` does, while the existing-list branch's put-back
    /// restores the input bytes where the pin re-encodes its zero decode
    /// and destroys the malformed bytes.
    #[test]
    fn a_malformed_texture_never_refuses_the_flag_write() {
        // Sixteen zero bytes: the uuid reads, then the rgba attribute runs
        // short — a decode failure, not the short buffer `parsed_entry`'s
        // first arm answers.
        let malformed = [0u8; 16];
        assert!(ferroan_types::TextureEntry::from_bytes(&malformed).is_err());
        // The substitution: the zero entry, with its default face.
        let substituted = parsed_entry(&malformed);
        assert!(substituted.default_view().is_some());

        // The existing-list branch: the walk completes — no `FaceInvalid` —
        // the entry and the version stand, and the put-back (434) restored
        // the input bytes.
        let mut part = media_part();
        part.shape.texture = malformed.to_vec();
        part.shape.media_entries = Some(vec![Some(face())]);
        let run = run_update(
            &mut part,
            Some(vec![Some(face_with_url("https://new.example/0"))]),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()), "the flag write cannot refuse");
        assert!(run.wrote);
        assert_eq!(part.shape.texture, malformed.to_vec());
        assert_eq!(
            part.shape.media_entries.as_ref().unwrap()[0]
                .as_ref()
                .unwrap()
                .current_url
                .as_deref(),
            Some("https://new.example/0")
        );
        assert!(part.media_url.starts_with("x-mv:0000000001/"));

        // The listless branch: the flag write landed on the zero decode and
        // re-encoded over the malformed bytes, as at the pin — the face
        // carries the media bit and the malformed bytes are gone.
        let mut part = media_part();
        part.shape.texture = malformed.to_vec();
        let run = run_update(
            &mut part,
            Some(vec![Some(face_with_url("https://new.example/0"))]),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()));
        assert!(run.wrote);
        assert_ne!(part.shape.texture, malformed.to_vec());
        let textures = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&textures, 0));
    }

    #[test]
    fn a_stored_list_past_the_request_throws_and_keeps_what_was_written() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face()), Some(face()), Some(face())]);
        // One request face on a three-entry stored list, with Modify: faces
        // 0 writes, face 1 throws the index exception — and face 0's write
        // stays, as at the pin.
        let faces = vec![Some(face_with_url("https://partial.example"))];
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::ListIndex));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://partial.example")
        );
        assert_eq!(
            list[1].as_ref().unwrap().current_url.as_deref(),
            Some("https://one.example/a")
        );
        // The throw skipped the put-back (434), so the flag face 0's write
        // ran stands (TB336).
        let textures = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&textures, 0));
        // The version never ran.
        assert!(part.media_url.is_empty());
    }

    #[test]
    fn a_stored_list_past_the_side_count_throws_in_the_gate() {
        let mut part = media_part();
        // A four-sided prim — a box with both cuts at 25 000, which each
        // divide to two — and five stored entries: the request holds four,
        // so the drop check passes, and the walk throws at face 4 inside
        // the gate's `CheckFaceParam` — after faces 0..3 wrote.
        part.shape.profile_begin = 25_000;
        part.shape.profile_end = 25_000;
        assert_eq!(sides_of(&part), 4);
        part.shape.media_entries = Some(vec![
            Some(face()),
            Some(face()),
            Some(face()),
            Some(face()),
            Some(face()),
        ]);
        let faces: Vec<Option<MediaFace>> = (0..4)
            .map(|_| Some(face_with_url("https://cut.example")))
            .collect();
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::FaceInvalid));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(list.len(), 5);
        assert_eq!(
            list[3].as_ref().unwrap().current_url.as_deref(),
            Some("https://cut.example")
        );
        // The gate's throw at face 4 skipped the put-back, so the flags the
        // walk wrote for faces 0..3 stand (TB336).
        let textures = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&textures, 0));
        assert!(crate::prim_appearance::face_media_flags(&textures, 3));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 4));
        assert!(part.media_url.is_empty());
    }

    #[test]
    fn a_thrown_version_keeps_the_faces_and_skips_the_rest() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face())]);
        part.media_url = "garbage".to_owned();
        let faces = vec![Some(face_with_url("https://kept.example"))];
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, false, false),
            Uuid::nil(),
        );
        // TB243's second row through the update: the entry write stays,
        // the version throws, and the schedule never runs.
        assert_eq!(run.outcome, Err(MediaError::BadVersion));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://kept.example")
        );
        assert_eq!(part.media_url, "garbage");
        // The put-back (434) runs before the version (440), so the walk
        // completed and its flag is erased like any completed walk's (TB336).
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
    }

    /// The put-back's two halves in one row (TB336): the input texture's own
    /// bit stands, and the bit the completed walk wrote does not. The pin's
    /// recording shows both — `owner-writes-stored-and-null` in
    /// `fixtures/object-media` writes face 1 and reads its flag back off —
    /// and the fixture replay asserts the same through the cap.
    #[test]
    fn the_completed_walk_restores_the_input_texture() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![None, None]);
        let mut textures = parsed_entry(&part.shape.texture);
        textures
            .apply_face(
                1,
                &TextureFaceSet {
                    media_flags: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        part.shape.texture = textures.to_bytes();
        assert!(crate::prim_appearance::face_media_flags(
            &parsed_entry(&part.shape.texture),
            1
        ));
        let faces = vec![Some(face_with_url("https://erased.example/0")), None];
        let run = run_update(
            &mut part,
            Some(faces),
            &gates(true, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()));
        let after = parsed_entry(&part.shape.texture);
        // The write's flag is gone; the input's bit stands.
        assert!(!crate::prim_appearance::face_media_flags(&after, 0));
        assert!(crate::prim_appearance::face_media_flags(&after, 1));
        // And the entries the walk wrote stay.
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://erased.example/0")
        );
        assert!(list[1].is_none());
    }

    // -- The navigate write.

    #[test]
    fn the_navigate_gate_runs_before_the_list_and_entry_nulls() {
        let mut part = media_part();
        // No list: the gate's face check still throws first.
        let run = run_navigate(
            &mut part,
            6,
            "https://x.example",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::FaceInvalid));
        let run = run_navigate(
            &mut part,
            -1,
            "https://x.example",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::FaceInvalid));
        // A valid face on a listless prim: the gate answers true (a null
        // entry is interactable) and the write answers the null list.
        let run = run_navigate(
            &mut part,
            0,
            "https://x.example",
            &gates(false, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::NoList));
    }

    #[test]
    fn the_navigate_needs_the_interact_bits_or_the_null_entry() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![None, Some(face())]);
        // Face 0: a null entry answers the interact gate true, and the
        // write answers the null entry (498–501).
        let run = run_navigate(
            &mut part,
            0,
            "https://x.example",
            &gates(false, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::NullEntry));
        // Face 1: a stored entry with no bits granted refuses even the
        // owner — the pin's commented-out administrator branch.
        let run = run_navigate(
            &mut part,
            1,
            "https://x.example",
            &gates(true, true, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::Denied));
        // The same face with Anyone answers.
        let open = MediaFace {
            perms_interact: 4,
            ..face()
        };
        part.shape.media_entries = Some(vec![Some(open)]);
        let run = run_navigate(
            &mut part,
            0,
            "https://x.example",
            &gates(false, false, false),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()));
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://x.example")
        );
        // The version took the agent id.
        assert!(part.media_url.starts_with("x-mv:0000000001/"));
    }

    #[test]
    fn the_navigate_index_past_the_stored_list_throws() {
        let mut part = media_part();
        // The blank prim reads six sides, so face 1 passes the face check —
        // and a one-entry stored list throws the index exception at 494.
        part.shape.media_entries = Some(vec![Some(face())]);
        let run = run_navigate(
            &mut part,
            1,
            "https://x.example",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::ListIndex));
    }

    #[test]
    fn the_navigate_whitelist_refuses_and_lets_through() {
        let mut part = media_part();
        let entry = MediaFace {
            whitelist_enable: true,
            whitelist: whitelist(&["allowed.example/path"]),
            // The gate reads the entry's bits first; Anyone lets the
            // whitelist be the only refusal in the way.
            perms_interact: 4,
            ..face()
        };
        part.shape.media_entries = Some(vec![Some(entry)]);
        let run = run_navigate(
            &mut part,
            0,
            "https://other.example/x",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::Whitelist));
        assert!(!run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://one.example/a")
        );
        let run = run_navigate(
            &mut part,
            0,
            "https://allowed.example/path/deep",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Ok(()));
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://allowed.example/path/deep")
        );
    }

    /// The pin compares the schemeless `Authority + AbsolutePath` (618–620)
    /// against the entry as written, so an entry that carries its own scheme
    /// matches nothing — the recorded row
    /// `whitelist-scheme-entry-matches-nothing` is the same refusal one
    /// level up.
    #[test]
    fn a_scheme_prefixed_whitelist_entry_matches_nothing() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(MediaFace {
            whitelist_enable: true,
            whitelist: whitelist(&["https://allowed.example/path"]),
            perms_interact: 4,
            ..face()
        })]);
        let run = run_navigate(
            &mut part,
            0,
            "https://allowed.example/path/deep",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::Whitelist));
    }

    #[test]
    fn the_enabled_whitelist_with_a_null_list_matches_nothing() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(MediaFace {
            whitelist_enable: true,
            whitelist: None,
            perms_interact: 4,
            ..face()
        })]);
        let run = run_navigate(
            &mut part,
            0,
            "https://any.example",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::Whitelist));
    }

    #[test]
    fn the_navigate_bad_url_is_the_uri_throw() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(MediaFace {
            whitelist_enable: true,
            whitelist: whitelist(&["*"]),
            perms_interact: 4,
            ..face()
        })]);
        let run = run_navigate(
            &mut part,
            0,
            "not a url",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::BadUri));
    }

    #[test]
    fn the_navigate_version_throw_keeps_the_url() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(MediaFace {
            perms_interact: 4,
            ..face()
        })]);
        part.media_url = "x-mv:000000000X/old".to_owned();
        let run = run_navigate(
            &mut part,
            0,
            "https://kept.example",
            &gates(true, true, true),
            Uuid::nil(),
        );
        assert_eq!(run.outcome, Err(MediaError::BadVersion));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://kept.example")
        );
        assert_eq!(part.media_url, "x-mv:000000000X/old");
    }

    // -- The script-driven set.

    #[test]
    fn the_set_on_a_listless_prim_pads_to_the_side_count() {
        let mut part = media_part();
        let entry = face_with_url("https://set.example");
        let run = run_set_entry(&mut part, 2, Some(entry));
        assert_eq!(run.outcome, Ok(()));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(list.len(), 6);
        assert!(list[0].is_none() && list[1].is_none());
        assert_eq!(
            list[2].as_ref().unwrap().current_url.as_deref(),
            Some("https://set.example")
        );
        // The version took `UUID.Zero`.
        assert_eq!(
            part.media_url,
            "x-mv:0000000001/00000000-0000-0000-0000-000000000000"
        );
        // The flag reads on the stored texture.
        let textures = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&textures, 2));
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
    }

    #[test]
    fn the_clear_on_a_listless_prim_is_a_no_op() {
        // 185–189: no version, no flag, no events.
        let mut part = media_part();
        let run = run_set_entry(&mut part, 0, None);
        assert_eq!(run.outcome, Ok(()));
        assert!(!run.wrote);
        assert!(part.shape.media_entries.is_none());
        assert!(part.media_url.is_empty());
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
    }

    #[test]
    fn the_set_and_clear_on_a_stored_list_keep_its_length() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face()), None]);
        let run = run_set_entry(&mut part, 1, Some(face_with_url("https://filled.example")));
        assert_eq!(run.outcome, Ok(()));
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[1].as_ref().unwrap().current_url.as_deref(),
            Some("https://filled.example")
        );
        let run = run_set_entry(&mut part, 1, None);
        assert_eq!(run.outcome, Ok(()));
        let list = part.shape.media_entries.as_ref().unwrap();
        assert!(list[1].is_none());
        // The clear flags the face off.
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 1));
    }

    #[test]
    fn the_set_past_the_stored_list_throws_the_index() {
        let mut part = media_part();
        // A two-entry stored list on a six-sided prim: face 4 passes the
        // face check and throws the list index.
        part.shape.media_entries = Some(vec![Some(face()), None]);
        let run = run_set_entry(&mut part, 4, Some(face()));
        assert_eq!(run.outcome, Err(MediaError::ListIndex));
        assert!(!run.wrote);
    }

    #[test]
    fn the_set_face_check_runs_first() {
        let mut part = media_part();
        for index in [-1, 6, i32::MAX] {
            let run = run_set_entry(&mut part, index, Some(face()));
            assert_eq!(run.outcome, Err(MediaError::FaceInvalid), "face {index}");
        }
        assert!(part.shape.media_entries.is_none());
    }

    #[test]
    fn the_set_version_throw_keeps_the_entry_and_skips_the_flag() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![None]);
        part.media_url = "garbage".to_owned();
        let run = run_set_entry(&mut part, 0, Some(face_with_url("https://kept.example")));
        // 196 runs before 198: the entry write stays, the flag never runs.
        assert_eq!(run.outcome, Err(MediaError::BadVersion));
        assert!(run.wrote);
        let list = part.shape.media_entries.as_ref().unwrap();
        assert_eq!(
            list[0].as_ref().unwrap().current_url.as_deref(),
            Some("https://kept.example")
        );
        assert_eq!(part.media_url, "garbage");
        let textures = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&textures, 0));
    }

    #[test]
    fn the_set_flag_clears_and_the_texture_survives() {
        let mut part = media_part();
        part.shape.media_entries = Some(vec![Some(face())]);
        // Flag face 0 on through a set, then off through the clear: the
        // other faces and the default face of the bake survive both, and
        // the flagged face reads its bit back each time.
        let before = parsed_entry(&part.shape.texture);
        run_set_entry(&mut part, 0, Some(face()));
        let after_set = parsed_entry(&part.shape.texture);
        assert!(crate::prim_appearance::face_media_flags(&after_set, 0));
        for face in 1..6 {
            assert_eq!(
                after_set.face_view(face),
                before.face_view(face),
                "face {face} changed"
            );
        }
        assert_eq!(after_set.default_view(), before.default_view());
        run_set_entry(&mut part, 0, None);
        let after_clear = parsed_entry(&part.shape.texture);
        assert!(!crate::prim_appearance::face_media_flags(&after_clear, 0));
        assert_eq!(after_clear.default_view(), before.default_view());
    }

    fn face_with_url(url: &str) -> MediaFace {
        MediaFace {
            current_url: Some(url.to_owned()),
            ..face()
        }
    }
}
