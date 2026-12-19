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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveReadRequest.cs
//     (loadNeededAssets, the assets/ branch, TryUploadAsset)
//   Source/OpenSim.Region.Framework/Scenes/Serialization/SceneObjectSerializer.cs
//     (ModifySerializedObject, FromOriginalXmlFormat's fragment reader)
//   Source/OpenSim.Region.Framework/Scenes/Serialization/CoalescedSceneObjectsSerializer.cs
//     (TryFromXml)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (ASSETS_PATH, ASSET_EXTENSION_SEPARATOR, EXTENSION_TO_ASSET_TYPE)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Asset uploads from an OAR (`loadNeededAssets`).
//!
//! [`load_oar_assets`] walks with [`super::load_oar_with`] and keeps `assets/`
//! bodies the region would use. Member size and member count stay on
//! `oar.member-bytes` and `oar.members`. [`load_asset_files`] is the inner
//! function: it classifies each path, then either uploads every parsed file
//! (forced cache and a cache) or asks [`AssetExistence`] once. A null reply
//! or a reply whose length is not the parsed-id count adds that count to the
//! failures and returns from that batch only. The next batch still runs.
//! Files are flushed every 32, and the remainder is flushed when the walk
//! finishes. A walk error drops the unfinished batch, which is what an
//! exception inside `DearchiveRegion` does.
//!
//! An object asset (`_object.xml`) is sanitized, read as coalesced XML or
//! original XML, rewritten with the load's [`OwnerResolver`], and stored as
//! the writer emits it. The archive modifier always reports a change, so the
//! object is always written again. An empty coalesced document and a failed
//! parse are not stored. Other asset bytes are stored unchanged. This does
//! not call the region asset service and it does not place objects.
//!
//! A trailing element is stored only when the fragment reader can finish it.
//! A top-level CDATA section is such a fragment. A duplicate attribute, after
//! namespace values are expanded, the literal `]]>` in element text, a
//! processing instruction with an empty target, and nesting past
//! `oar.xml-depth` store nothing. Each distinct namespace URI is kept once,
//! and the names on one element are a set.
//!
//! [`read_object_asset`] and [`write_object_asset`] are the two halves of
//! `ModifySerializedObject` with the modifier left out, because the IAR load
//! reaches the same function through the same two readers and only the
//! modifier it hands differs: `InventoryArchiveReadRequest.cs` 536 rewrites
//! every part's and task item's owner to the loading user and its creator from
//! the map `LoadItem` 482 kept, and leaves the group, the last owner and the
//! script state alone. This module's route reports `oar.xml-depth` under `oar`
//! and the IAR load's reports `iar.xml-depth` under `iar`.

use ferroan_diag::{Kind, OAR_XML_DEPTH};
use std::collections::{HashMap, HashSet};

use std::future::Future;

use uuid::Uuid;

use super::tar::TYPE_DIRECTORY;
use super::{OarSource, SimulatorRegion, load_oar_with};
use crate::oar_owners::{OwnerLookups, OwnerResolver};
use crate::objects::ObjectGroup;

const ASSETS_PATH: &str = "assets/";
const BATCH: usize = 32;
/// `AssetType.Object`.
const OBJECT_TYPE: i8 = 6;
const NIL_CREATOR: &str = "00000000-0000-0000-0000-000000000000";

/// One `assets/` member `loadNeededAssets` receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetMember {
    /// Region-relative path (`GetRegionFromPath`'s file path).
    pub path: String,
    pub data: Vec<u8>,
}

/// The constructor flags the asset branch reads.
///
/// `force_cache` clears `skip_assets` before the walk, as the path
/// constructor does when `forceAssets` is set. Direct upload runs only when
/// `force_cache` is set and a cache is available. The stream constructor
/// leaves the cache unset, so `force_cache` there still takes the existence
/// path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetOptions {
    pub skip_assets: bool,
    pub force_cache: bool,
    pub cache_available: bool,
}

/// One asset `TryUploadAsset` stored. `name` is empty and `creator_id` is
/// the zero id, which is what `new AssetBase(id, "", type, UUID.Zero)` sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredAsset {
    pub id: Uuid,
    /// The filename text `AssetsExist` was given, before UUID parsing.
    pub id_text: String,
    pub type_code: i8,
    pub data: Vec<u8>,
    /// `IAssetCache.Cache(asset, true)` ran. The existence path does not cache.
    pub cached: bool,
    pub name: String,
    pub creator_id: String,
}

/// Counts and stored assets from one load. `batches` is the file count of
/// each `loadNeededAssets` call, including names that failed to parse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetLoad {
    pub successful: i32,
    pub failed: i32,
    pub skipped: i32,
    pub stored: Vec<StoredAsset>,
    pub batches: Vec<usize>,
    /// The walk error, when [`load_oar_assets`] stopped early.
    pub error: Option<String>,
}

/// `IAssetService.AssetsExist`. `None` is a null reply. The id text is the
/// filename before the extension separator, not a normalized UUID.
pub trait AssetExistence {
    fn assets_exist(&mut self, ids: &[String]) -> impl Future<Output = Option<Vec<bool>>> + Send;
}

/// `loadNeededAssets` over an already collected list, flushed every 32 files.
pub async fn load_asset_files<E, L>(
    files: &mut [AssetMember],
    options: &AssetOptions,
    exist: &mut E,
    resolver: &mut OwnerResolver<L>,
) -> AssetLoad
where
    E: AssetExistence,
    L: OwnerLookups,
{
    let mut load = AssetLoad::default();
    let mut start = 0;
    while start < files.len() {
        let end = (start + BATCH).min(files.len());
        load_needed(&mut files[start..end], options, exist, resolver, &mut load).await;
        start = end;
    }
    load
}

/// The asset branch of `DearchiveRegion`: keep `assets/` members, then
/// [`load_asset_files`]. `skip_assets` with no forced cache collects nothing
/// and still reports a walk error. One resolver serves the whole load.
pub async fn load_oar_assets<E, L>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    options: &AssetOptions,
    exist: &mut E,
    resolver: &mut OwnerResolver<L>,
) -> AssetLoad
where
    E: AssetExistence,
    L: OwnerLookups,
{
    let skip = options.skip_assets && !options.force_cache;
    let mut report = load_oar_with(
        root,
        scenes,
        bytes,
        source,
        |_path, kind, _size, relative, use_entry| {
            if skip {
                return false;
            }
            use_entry && kind != TYPE_DIRECTORY && relative.starts_with(ASSETS_PATH)
        },
    );
    if skip {
        return AssetLoad {
            error: report.error,
            ..AssetLoad::default()
        };
    }
    let mut files = Vec::new();
    for entry in &mut report.entries {
        if entry.use_entry
            && entry.kind != TYPE_DIRECTORY
            && entry.relative.starts_with(ASSETS_PATH)
        {
            files.push(AssetMember {
                path: entry.relative.clone(),
                data: std::mem::take(&mut entry.body),
            });
        }
    }
    let end = if report.error.is_some() {
        files.len() / BATCH * BATCH
    } else {
        files.len()
    };
    let mut load = load_asset_files(&mut files[..end], options, exist, resolver).await;
    load.error = report.error;
    load
}

/// The depth bound the tail reader reports, under one archive's own id and
/// route. The OAR load's object assets report `oar.xml-depth` under `oar`;
/// the IAR load's `_object.xml` members reach the same reader through the
/// same `ModifySerializedObject` and report `iar.xml-depth` under `iar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct XmlRoute {
    pub depth_id: &'static str,
    pub route: &'static str,
}

/// The OAR load's route.
pub(crate) const OAR_XML_ROUTE: XmlRoute = XmlRoute {
    depth_id: OAR_XML_DEPTH,
    route: "oar",
};

/// One object asset read by `ModifySerializedObject`'s first half: the groups
/// its modifier sees, in the order it sees them, and the format its second
/// half writes them back in. The pin's `sceneObjects` list and its `coa`
/// variable sit between the two halves.
#[derive(Clone, Debug)]
pub(crate) struct ParsedObject {
    pub(crate) groups: Vec<ObjectGroup>,
    coalesced: bool,
}

/// Why `ModifySerializedObject`'s first half stopped. The pin has exactly two
/// aborts and each names its own line, so a caller that logs does so with the
/// reason; the OAR load stores nothing on either and logs neither.
#[derive(Debug)]
pub(crate) enum ObjectRead {
    /// The document was read and its groups are ready for the modifier.
    Parsed(ParsedObject),
    /// `TryFromXml` accepted the document and it held zero components
    /// (`SceneObjectSerializer.cs` 392–396).
    EmptyCoalesced,
    /// `TryFromXml`'s `LoadXml` threw on a readable `CoalescedObject` root's
    /// body (`CoalescedSceneObjectsSerializer.cs` 143–144, inside the try at
    /// 125), so its catch (173–178) logged the pair before
    /// `FromOriginalXmlFormat` threw too. The reader's own answer stands in
    /// for `LoadXml`'s; the shapes where .NET rejects a body this parser
    /// accepts are recorded in `docs/found/Q686.md`, not answered here.
    CoalescedRejected,
    /// Neither reader could finish the document (400–413): `TryFromXml` was
    /// false and `FromOriginalXmlFormat` answered null, which for that method
    /// happens only through the catch at 63–72.
    Unreadable,
}

/// `Utils.BytesToString` then `ExternalRepresentationUtils.SanitizeXml`: the
/// text both object readers see. `ModifySerializedObject` sanitizes at 387 and
/// `FromOriginalXmlFormat` again at 58, and the second pass is idempotent, so
/// one reading serves both and the IAR load's failure log names the same text.
/// The IAR load derives it once per member and hands that one copy to
/// [`read_object_asset_text`], [`coalesced_reader_threw`] and both
/// `LogFailedXML` lines; deriving it per call would copy a member the
/// `iar.object-bytes` cap lets reach 64 MiB up to four times over for a single
/// malformed member.
pub(crate) fn sanitized_object_text(data: &[u8]) -> String {
    crate::xml::sanitize_object_xml(&bytes_to_string(data))
}

/// Whether `CoalescedSceneObjectsSerializer.TryFromXml`'s own reader throws on
/// this text, which is the only way it logs: its catch (173–178) writes a pair
/// under `[COALESCED SCENE OBJECTS SERIALIZER]` before `ModifySerializedObject`
/// falls through to `FromOriginalXmlFormat` and that method's catch (63–72)
/// writes its own pair under `[SERIALIZER]`.
///
/// The reader throws where the text has no readable root start element, or
/// carries a NUL while it is still inside one — the same two questions
/// [`read_object_asset`] asks before it chooses a format. It does **not** throw
/// for a well-formed root whose body a reader cannot finish: `TryFromXml`
/// answers false at the root-name check (133–140) without reading the body, so
/// a caller logging the pair has to ask this rather than infer it from a failed
/// read. The shape a text question cannot answer — a `CoalescedObject` root
/// whose body `LoadXml` rejects (143–144) — is answered beside this function,
/// by the reader's own result ([`ObjectRead::CoalescedRejected`]): the port's
/// parser is the port's oracle for `LoadXml`'s, and the shapes where .NET
/// rejects a body this parser accepts are recorded in `docs/found/Q686.md`.
///
/// The OAR load logs neither pair, so this is the IAR load's question alone,
/// and it takes the sanitized text the load already holds: the pin's catch
/// names the text `ModifySerializedObject` handed `TryFromXml` (387, 388), not
/// a second reading of the member's bytes.
pub(crate) fn coalesced_reader_threw(xml: &str) -> bool {
    nul_before_root_end(xml) || root_end(xml.as_bytes()).is_none()
}

/// `ModifySerializedObject` up to the modifier: the sanitizer, the two NUL
/// checks, the root's end, the tail classification and the chosen format's
/// reader. The byte entry sanitizes the member; [`read_object_asset_text`]
/// takes the sanitized text so a caller that logs the failure reuses that one
/// copy instead of deriving it again per call.
pub(crate) fn read_object_asset(data: &[u8], limits: XmlRoute) -> ObjectRead {
    let xml = sanitized_object_text(data);
    read_object_asset_text(&xml, limits)
}

/// The same read over text [`sanitized_object_text`] has already produced.
pub(crate) fn read_object_asset_text(xml: &str, limits: XmlRoute) -> ObjectRead {
    // Pin9 `CheckCharacters` throws on U+0000 while the reader is still inside
    // the root. That fails before either format is chosen.
    if nul_before_root_end(xml) {
        return ObjectRead::Unreadable;
    }
    let Some(root_at) = root_end(xml.as_bytes()) else {
        return ObjectRead::Unreadable;
    };
    let Some(tail) = xml.get(root_at..) else {
        return ObjectRead::Unreadable;
    };
    // `ModifySerializedObject` stores the coalesced rewrite only when
    // `TryFromXml` accepts the document. `LoadXml` accepts whitespace, a
    // comment, a processing instruction whose target is not `xml`, and a NUL
    // that sits straight after markup. A second XML declaration, a comment
    // that contains `--`, a duplicate attribute, a processing instruction
    // with an empty target, the literal `]]>` in element text, a default
    // namespace of `http://www.w3.org/2000/xmlns/`, or an element the
    // fragment reader cannot finish fails both readers, so nothing is
    // stored. Nesting past the route's depth id is refused before the reader
    // descends. Namespace values are expanded before the `xmlns:xml` check,
    // the reserved-namespace check and the duplicate-name check. A child
    // with no prefix declarations reuses the inherited prefix scope. Any
    // other tail makes `TryFromXml` false,
    // and `FromOriginalXmlFormat` then stores the first group when its
    // fragment reader can finish, including a top-level CDATA section. A NUL
    // after whitespace fails that reader too.
    let tail_kind = classify_tail(tail, limits);
    if root_is_coalesced(xml.as_bytes()) && matches!(tail_kind, Tail::Document) {
        let Some(slice) = xml.get(..root_at) else {
            return ObjectRead::Unreadable;
        };
        return match crate::xml::read_coalesced(slice) {
            // The body will not parse: `TryFromXml`'s `LoadXml` threw inside
            // its try, so its catch logged the pair before this reader's
            // fall-through logs its own. The reader's answer is the port's
            // oracle for `LoadXml`'s.
            crate::xml::CoalescedRead::Unparseable => ObjectRead::CoalescedRejected,
            // A root that is not a plain `CoalescedObject` answers false
            // silently (133–140, 145–147), and the two limits report
            // themselves: none of the three logs.
            crate::xml::CoalescedRead::Groups(groups) if groups.is_empty() => {
                ObjectRead::EmptyCoalesced
            }
            crate::xml::CoalescedRead::Groups(groups) => ObjectRead::Parsed(ParsedObject {
                groups,
                coalesced: true,
            }),
            crate::xml::CoalescedRead::NoCoalescedRoot
            | crate::xml::CoalescedRead::TooManyParts
            | crate::xml::CoalescedRead::TooLarge => ObjectRead::Unreadable,
        };
    }
    if matches!(tail_kind, Tail::Rejected) {
        return ObjectRead::Unreadable;
    }
    let Some(group) = crate::xml::first_stored_group(xml) else {
        return ObjectRead::Unreadable;
    };
    ObjectRead::Parsed(ParsedObject {
        groups: vec![group],
        coalesced: false,
    })
}

/// `ModifySerializedObject` after the modifier: the chosen format's writer.
/// `None` means the upload fails and nothing is stored.
pub(crate) fn write_object_asset(parsed: &ParsedObject) -> Option<Vec<u8>> {
    if parsed.coalesced {
        let written = crate::xml::to_coalesced_xml(&parsed.groups)?;
        return Some(string_to_bytes(&written));
    }
    let group = parsed.groups.first()?;
    Some(string_to_bytes(&crate::xml::to_original_xml(group)))
}

/// `ModifySerializedObject` for one object asset. `None` means the upload
/// fails and nothing is stored.
pub async fn rewrite_object_asset<L: OwnerLookups>(
    resolver: &mut OwnerResolver<L>,
    data: &[u8],
) -> Option<Vec<u8>> {
    let ObjectRead::Parsed(mut parsed) = read_object_asset(data, OAR_XML_ROUTE) else {
        return None;
    };
    for group in &mut parsed.groups {
        resolver.modify_scene_object(group).await;
    }
    write_object_asset(&parsed)
}

struct Parsed {
    id_text: String,
    id: Uuid,
    type_code: i8,
}

async fn load_needed<E, L>(
    files: &mut [AssetMember],
    options: &AssetOptions,
    exist: &mut E,
    resolver: &mut OwnerResolver<L>,
    load: &mut AssetLoad,
) where
    E: AssetExistence,
    L: OwnerLookups,
{
    load.batches.push(files.len());
    let mut valid: Vec<(usize, Parsed)> = Vec::new();
    for (index, file) in files.iter().enumerate() {
        match classify(&file.path) {
            Some(parsed) => valid.push((index, parsed)),
            None => add_count(&mut load.failed, 1),
        }
    }
    let direct = options.force_cache && options.cache_available;
    if direct {
        for (index, parsed) in valid {
            let data = std::mem::take(&mut files[index].data);
            if store_one(resolver, &parsed, data, true, load).await {
                add_count(&mut load.successful, 1);
            } else {
                add_count(&mut load.failed, 1);
            }
        }
        return;
    }
    let ids: Vec<String> = valid
        .iter()
        .map(|(_, parsed)| parsed.id_text.clone())
        .collect();
    let reply = exist.assets_exist(&ids).await;
    let Some(flags) = reply else {
        add_count(&mut load.failed, valid.len());
        return;
    };
    if flags.len() != valid.len() {
        add_count(&mut load.failed, valid.len());
        return;
    }
    for ((index, parsed), exists) in valid.into_iter().zip(flags) {
        if exists {
            add_count(&mut load.skipped, 1);
        } else {
            let data = std::mem::take(&mut files[index].data);
            if store_one(resolver, &parsed, data, false, load).await {
                add_count(&mut load.successful, 1);
            } else {
                add_count(&mut load.failed, 1);
            }
        }
    }
}

async fn store_one<L: OwnerLookups>(
    resolver: &mut OwnerResolver<L>,
    parsed: &Parsed,
    data: Vec<u8>,
    cache: bool,
    load: &mut AssetLoad,
) -> bool {
    let stored = if parsed.type_code == OBJECT_TYPE {
        match rewrite_object_asset(resolver, &data).await {
            Some(rewritten) => rewritten,
            None => return false,
        }
    } else {
        data
    };
    load.stored.push(StoredAsset {
        id: parsed.id,
        id_text: parsed.id_text.clone(),
        type_code: parsed.type_code,
        data: stored,
        cached: cache,
        name: String::new(),
        creator_id: NIL_CREATOR.to_string(),
    });
    true
}

fn classify(path: &str) -> Option<Parsed> {
    let filename = path.strip_prefix(ASSETS_PATH)?;
    let chars: Vec<char> = filename.chars().collect();
    let indx = chars.iter().rposition(|ch| *ch == '_')?;
    if indx < 32 {
        return None;
    }
    let extension: String = chars[indx..].iter().collect();
    let type_code = asset_type(&extension)?;
    let id_text: String = chars[..indx].iter().collect();
    let id = try_parse_asset_id(&id_text)?;
    Some(Parsed {
        id_text,
        id,
        type_code,
    })
}

/// `EXTENSION_TO_ASSET_TYPE`. The separator is part of the key.
fn asset_type(extension: &str) -> Option<i8> {
    Some(match extension {
        "_animation.bvh" => 20,
        "_bodypart.txt" => 13,
        "_callingcard.txt" => 2,
        "_clothing.txt" => 5,
        "_folder.txt" => 8,
        "_gesture.txt" => 21,
        "_image.jpg" => 19,
        "_image.tga" => 18,
        "_landmark.txt" => 3,
        "_bytecode.lso" => 11,
        "_script.lsl" => 10,
        "_mesh.llmesh" => 49,
        "_notecard.txt" => 7,
        "_object.xml" => OBJECT_TYPE,
        "_simstate.bin" => 22,
        "_sound.ogg" => 1,
        "_sound.wav" => 17,
        "_texture.jp2" => 0,
        "_texture.tga" => 12,
        "_material.xml" => -2,
        "_settings.bin" => 56,
        "_prmat.dat" => 57,
        _ => return None,
    })
}

/// `UUID.TryParse`: skip leading spaces. A hyphen at unit 8 selects the
/// 36-unit form and requires hyphens at 13, 18 and 23. Every unit after that
/// form must be a space (`UUID.cs` `while (--len > 35)` / `> 31`).
fn try_parse_asset_id(text: &str) -> Option<Uuid> {
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.len() < 32 {
        return None;
    }
    let start = units
        .iter()
        .take_while(|unit| **unit == u16::from(b' '))
        .count();
    let rest = units.get(start..)?;
    if rest.len() < 32 {
        return None;
    }
    let hyphen = rest[8] == u16::from(b'-');
    let length = if hyphen { 36 } else { 32 };
    if rest.len() < length {
        return None;
    }
    if rest[length..].iter().any(|unit| *unit != u16::from(b' ')) {
        return None;
    }
    if hyphen
        && (rest.get(13) != Some(&u16::from(b'-'))
            || rest.get(18) != Some(&u16::from(b'-'))
            || rest.get(23) != Some(&u16::from(b'-')))
    {
        return None;
    }
    let digits = String::from_utf16(rest.get(..length)?).ok()?;
    if !digits
        .bytes()
        .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
    {
        return None;
    }
    Uuid::try_parse(&digits).ok()
}

/// `Utils.BytesToString`: UTF-8, dropping one trailing NUL. An embedded NUL stays
/// in the string. [`nul_before_root_end`] is what fails the object read.
fn bytes_to_string(data: &[u8]) -> String {
    let data = data.strip_suffix(&[0]).unwrap_or(data);
    String::from_utf8_lossy(data).into_owned()
}

/// How the bytes after the root element are read.
///
/// `Document` is a tail `XmlDocument.LoadXml` accepts. `Fragment` is a tail
/// `LoadXml` rejects and `FromOriginalXmlFormat`'s fragment reader still
/// consumes. `Rejected` fails both, so nothing is stored.
enum Tail {
    Document,
    Fragment,
    Rejected,
}

fn classify_tail(tail: &str, limits: XmlRoute) -> Tail {
    let bytes = tail.as_bytes();
    let mut names = NsTable::new();
    let scope = xml_scope(&names);
    let mut index = 0;
    let mut after_markup = true;
    let mut kind = Tail::Document;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0 {
            return if after_markup { kind } else { Tail::Rejected };
        }
        if byte.is_ascii_whitespace() {
            after_markup = false;
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"<!--") {
            let Some(next) = skip_comment(bytes, index) else {
                return Tail::Rejected;
            };
            index = next;
            after_markup = true;
            continue;
        }
        if bytes[index..].starts_with(b"<?") {
            let Some(next) = skip_pi(bytes, index) else {
                return Tail::Rejected;
            };
            index = next;
            after_markup = true;
            continue;
        }
        if bytes[index..].starts_with(b"<![CDATA[") {
            let Some(end) = find_slice(bytes, index + 9, b"]]>") else {
                return Tail::Rejected;
            };
            index = end + 3;
            kind = Tail::Fragment;
            after_markup = true;
            continue;
        }
        if byte == b'<' {
            let Some(next) = skip_well_formed_element(bytes, index, &scope, &mut names, 1, limits)
            else {
                return Tail::Rejected;
            };
            kind = Tail::Fragment;
            after_markup = true;
            index = next;
            continue;
        }
        let Some(next) = skip_char_data(bytes, index) else {
            return Tail::Rejected;
        };
        kind = Tail::Fragment;
        after_markup = false;
        index = next;
    }
    kind
}

/// A comment `LoadXml` and the fragment reader both accept. `--` inside the
/// body is illegal, including when a later `-->` would close it.
fn skip_comment(bytes: &[u8], start: usize) -> Option<usize> {
    let body = start + 4;
    let end = find_slice(bytes, body, b"-->")?;
    if find_slice(bytes, body, b"--").is_some_and(|at| at < end) {
        return None;
    }
    Some(end + 3)
}

/// Elements in one trailing fragment. Pin9's reader has no depth cap. Both
/// routes share the bound and report it under their own id, so a test on one
/// route states the number the other refuses at.
pub(crate) const MAX_TAIL_DEPTH: usize = 64;

/// Inherited prefixes plus the declarations on this element. A child with no
/// prefix declarations reuses its parent, so that child does not copy the
/// inherited bindings. The URI bytes live once in [`NsTable`].
struct PrefixScope<'a> {
    parent: Option<&'a PrefixScope<'a>>,
    local: HashMap<Vec<u8>, u32>,
}

/// The namespace name bound to the prefix `xmlns`. It is not a default namespace.
const XMLNS_NAMESPACE: &[u8] = b"http://www.w3.org/2000/xmlns/";

/// Prefix declarations on one element. An empty map reuses the parent scope.
type LocalPrefixes = HashMap<Vec<u8>, u32>;

/// One copy of each namespace URI seen in a tail. Attribute names then carry
/// the id, so a long URI is not stored again for every prefixed attribute.
struct NsTable {
    ids: HashMap<Vec<u8>, u32>,
    next: u32,
    empty_id: u32,
    xml_id: u32,
}

impl NsTable {
    fn new() -> Self {
        let mut table = Self {
            ids: HashMap::new(),
            next: 0,
            empty_id: 0,
            xml_id: 0,
        };
        table.empty_id = table.insert_builtin(b"");
        table.xml_id = table.insert_builtin(b"http://www.w3.org/XML/1998/namespace");
        table
    }

    fn insert_builtin(&mut self, uri: &[u8]) -> u32 {
        let id = self.next;
        self.next += 1;
        self.ids.insert(uri.to_vec(), id);
        id
    }

    fn intern(&mut self, uri: &[u8]) -> Option<u32> {
        if let Some(id) = self.ids.get(uri) {
            return Some(*id);
        }
        let id = self.next;
        self.next = self.next.checked_add(1)?;
        self.ids.insert(uri.to_vec(), id);
        Some(id)
    }
}

enum TailAttr {
    /// `xmlns` or `xmlns:prefix`. An empty prefix is the default namespace.
    Xmlns {
        prefix: Vec<u8>,
        uri: Vec<u8>,
    },
    Named {
        prefix: Vec<u8>,
        local: Vec<u8>,
    },
}

fn xml_scope(names: &NsTable) -> PrefixScope<'static> {
    let mut local = HashMap::new();
    local.insert(b"xml".to_vec(), names.xml_id);
    PrefixScope {
        parent: None,
        local,
    }
}

fn scope_get(scope: &PrefixScope<'_>, prefix: &[u8]) -> Option<u32> {
    let mut current = Some(scope);
    while let Some(node) = current {
        if let Some(id) = node.local.get(prefix) {
            return Some(*id);
        }
        current = node.parent;
    }
    None
}

/// Character data. The literal `]]>` is illegal. A reference must be a
/// predefined entity, a numeric character reference, or some other name.
/// A NUL or `<` stops the run so the caller can classify it.
fn skip_char_data(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0 || byte == b'<' {
            break;
        }
        if bytes[index..].starts_with(b"]]>") {
            return None;
        }
        if byte == b'&' {
            index = scan_reference(bytes, index)?;
            continue;
        }
        index += 1;
    }
    if index == start {
        return None;
    }
    Some(index)
}

/// A processing instruction. The target `xml` is a declaration, and a
/// declaration is legal only as the first node, so one in the tail fails.
/// An empty target fails both readers (`<??>`, `<? ?>`).
fn skip_pi(bytes: &[u8], start: usize) -> Option<usize> {
    let end = find_slice(bytes, start + 2, b"?>")?;
    let interior = bytes.get(start + 2..end)?;
    if interior.contains(&0) {
        return None;
    }
    if interior.is_empty() || !is_name_start(interior[0]) {
        return None;
    }
    let mut name_len = 1;
    while name_len < interior.len() && is_name_char(interior[name_len]) {
        name_len += 1;
    }
    let name = &interior[..name_len];
    if name.eq_ignore_ascii_case(b"xml") {
        return None;
    }
    if name_len < interior.len() && !is_xml_space(interior[name_len]) {
        return None;
    }
    Some(end + 2)
}

/// One element the fragment reader can finish. Attributes are checked, including
/// duplicates and declared prefixes. An empty element is a second root. A start
/// tag that never reaches its end tag fails the read. `depth` is 1 for a tail
/// element; a child past [`MAX_TAIL_DEPTH`] is refused and not stored.
fn skip_well_formed_element(
    bytes: &[u8],
    start: usize,
    scope: &PrefixScope<'_>,
    names: &mut NsTable,
    depth: usize,
    limits: XmlRoute,
) -> Option<usize> {
    if depth > MAX_TAIL_DEPTH {
        ferroan_diag::refuse(
            limits.depth_id,
            Kind::Hard,
            MAX_TAIL_DEPTH as u64,
            depth as u64,
            limits.route,
        );
        return None;
    }
    let (name, mut index, empty, local) = parse_start_tag(bytes, start, scope, names)?;
    if empty {
        return Some(index);
    }
    // A declaration-free child keeps the parent's scope. Only a prefix
    // declaration adds a local map, and that map does not copy the parent.
    let child;
    let child_scope = if local.is_empty() {
        scope
    } else {
        child = PrefixScope {
            parent: Some(scope),
            local,
        };
        &child
    };
    loop {
        if index >= bytes.len() || bytes[index] == 0 {
            return None;
        }
        if bytes[index..].starts_with(b"<!--") {
            index = skip_comment(bytes, index)?;
            continue;
        }
        if bytes[index..].starts_with(b"<?") {
            index = skip_pi(bytes, index)?;
            continue;
        }
        if bytes[index..].starts_with(b"<![CDATA[") {
            let end = find_slice(bytes, index + 9, b"]]>")?;
            index = end + 3;
            continue;
        }
        if bytes[index..].starts_with(b"</") {
            let (end_name, next) = end_tag(bytes, index)?;
            if end_name != name {
                return None;
            }
            return Some(next);
        }
        if bytes[index] == b'<' {
            index = skip_well_formed_element(bytes, index, child_scope, names, depth + 1, limits)?;
            continue;
        }
        index = skip_char_data(bytes, index)?;
    }
}

fn parse_start_tag(
    bytes: &[u8],
    start: usize,
    scope: &PrefixScope<'_>,
    names: &mut NsTable,
) -> Option<(Vec<u8>, usize, bool, LocalPrefixes)> {
    if bytes.get(start) != Some(&b'<') || bytes.get(start + 1) == Some(&b'/') {
        return None;
    }
    let (prefix, _local, mut index) = parse_qname(bytes, start + 1)?;
    let name = bytes[start + 1..index].to_vec();
    let mut attrs = Vec::new();
    loop {
        let mut spaced = false;
        while index < bytes.len() && is_xml_space(bytes[index]) {
            spaced = true;
            index += 1;
        }
        if index >= bytes.len() || bytes[index] == 0 {
            return None;
        }
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'>') {
            let child = bind_scope(names, scope, &prefix, &attrs)?;
            return Some((name, index + 2, true, child));
        }
        if bytes[index] == b'>' {
            let child = bind_scope(names, scope, &prefix, &attrs)?;
            return Some((name, index + 1, false, child));
        }
        if !spaced {
            return None;
        }
        let (attr_prefix, attr_local, next) = parse_qname(bytes, index)?;
        index = skip_xml_space(bytes, next);
        if bytes.get(index) != Some(&b'=') {
            return None;
        }
        index = skip_xml_space(bytes, index + 1);
        let quote = *bytes.get(index)?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let value_at = index + 1;
        index = scan_attr_value(bytes, value_at, quote)?;
        let value = expand_attr(&bytes[value_at..index - 1])?;
        attrs.push(classify_attr(attr_prefix, attr_local, value)?);
    }
}

fn bind_scope(
    names: &mut NsTable,
    parent: &PrefixScope<'_>,
    elem_prefix: &[u8],
    attrs: &[TailAttr],
) -> Option<LocalPrefixes> {
    let mut local = HashMap::new();
    let mut saw_default = false;
    let mut declared = HashSet::new();
    for attr in attrs {
        let TailAttr::Xmlns { prefix, uri } = attr else {
            continue;
        };
        if prefix.is_empty() {
            if saw_default {
                return None;
            }
            saw_default = true;
            // The expanded value is what Pin9's reader rejects. The reserved
            // namespace-declaration URI is not a default namespace.
            if uri.as_slice() == XMLNS_NAMESPACE {
                return None;
            }
            // The default namespace does not apply to an unprefixed attribute.
            continue;
        }
        if !declared.insert(prefix.clone()) {
            return None;
        }
        let id = names.intern(uri)?;
        local.insert(prefix.clone(), id);
    }
    if !elem_prefix.is_empty()
        && !local.contains_key(elem_prefix)
        && scope_get(parent, elem_prefix).is_none()
    {
        return None;
    }
    let mut seen = HashSet::new();
    for attr in attrs {
        let TailAttr::Named {
            prefix,
            local: name,
        } = attr
        else {
            continue;
        };
        let ns = if prefix.is_empty() {
            names.empty_id
        } else {
            match local.get(prefix.as_slice()) {
                Some(id) => *id,
                None => scope_get(parent, prefix)?,
            }
        };
        if !seen.insert((ns, name.clone())) {
            return None;
        }
    }
    Some(local)
}

fn classify_attr(prefix: Vec<u8>, local: Vec<u8>, value: Vec<u8>) -> Option<TailAttr> {
    if prefix.is_empty() && local.as_slice() == b"xmlns" {
        return Some(TailAttr::Xmlns {
            prefix: Vec::new(),
            uri: value,
        });
    }
    if prefix.as_slice() == b"xmlns" {
        if local.as_slice() == b"xmlns" || local.is_empty() {
            return None;
        }
        if local.as_slice() == b"xml" {
            if value.as_slice() != b"http://www.w3.org/XML/1998/namespace" {
                return None;
            }
        } else if value.is_empty() {
            return None;
        }
        return Some(TailAttr::Xmlns {
            prefix: local,
            uri: value,
        });
    }
    Some(TailAttr::Named { prefix, local })
}

fn parse_qname(bytes: &[u8], start: usize) -> Option<(Vec<u8>, Vec<u8>, usize)> {
    if start >= bytes.len() || !is_name_start(bytes[start]) {
        return None;
    }
    let mut index = start + 1;
    while index < bytes.len() && (is_name_char(bytes[index]) || bytes[index] == b':') {
        index += 1;
    }
    let raw = &bytes[start..index];
    let mut parts = raw.split(|byte| *byte == b':');
    let first = parts.next()?;
    if let Some(second) = parts.next() {
        if parts.next().is_some() || first.is_empty() || second.is_empty() {
            return None;
        }
        if !is_name_start(first[0]) || !is_name_start(second[0]) {
            return None;
        }
        Some((first.to_vec(), second.to_vec(), index))
    } else {
        Some((Vec::new(), first.to_vec(), index))
    }
}

fn scan_attr_value(bytes: &[u8], mut index: usize, quote: u8) -> Option<usize> {
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0 || byte == b'<' {
            return None;
        }
        if byte == quote {
            return Some(index + 1);
        }
        if byte == b'&' {
            index = scan_reference(bytes, index)?;
            continue;
        }
        index += 1;
    }
    None
}

fn scan_reference(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start + 1;
    if bytes.get(index) == Some(&b'#') {
        index += 1;
        if bytes.get(index) == Some(&b'x') {
            index += 1;
            let begin = index;
            while index < bytes.len() && bytes[index].is_ascii_hexdigit() {
                index += 1;
            }
            if index == begin || bytes.get(index) != Some(&b';') {
                return None;
            }
            numeric_scalar(&bytes[begin..index], true)?;
            return Some(index + 1);
        }
        let begin = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == begin || bytes.get(index) != Some(&b';') {
            return None;
        }
        numeric_scalar(&bytes[begin..index], false)?;
        return Some(index + 1);
    }
    if index >= bytes.len() || !is_name_start(bytes[index]) {
        return None;
    }
    index += 1;
    while index < bytes.len() && is_name_char(bytes[index]) {
        index += 1;
    }
    if bytes.get(index) != Some(&b';') {
        return None;
    }
    Some(index + 1)
}

/// Predefined entities expand. A numeric character reference becomes its
/// scalar, including U+0000. An unknown name is kept as the raw `&name;`
/// bytes: the fragment reader here does not consult a DTD.
fn expand_attr(raw: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        if raw[index] != b'&' {
            out.push(raw[index]);
            index += 1;
            continue;
        }
        let end = scan_reference(raw, index)?;
        let body = raw.get(index + 1..end - 1)?;
        if let Some(byte) = predefined_entity(body) {
            out.push(byte);
        } else if body.first() == Some(&b'#') {
            let scalar = char_reference(body)?;
            let mut buf = [0u8; 4];
            out.extend_from_slice(scalar.encode_utf8(&mut buf).as_bytes());
        } else {
            out.extend_from_slice(raw.get(index..end)?);
        }
        index = end;
    }
    Some(out)
}

fn predefined_entity(body: &[u8]) -> Option<u8> {
    match body {
        b"amp" => Some(b'&'),
        b"lt" => Some(b'<'),
        b"gt" => Some(b'>'),
        b"quot" => Some(b'"'),
        b"apos" => Some(b'\''),
        _ => None,
    }
}

fn char_reference(body: &[u8]) -> Option<char> {
    let (digits, hex) = if body.get(1) == Some(&b'x') {
        (body.get(2..)?, true)
    } else {
        (body.get(1..)?, false)
    };
    numeric_scalar(digits, hex)
}

fn numeric_scalar(digits: &[u8], hex: bool) -> Option<char> {
    let text = std::str::from_utf8(digits).ok()?;
    let code = u32::from_str_radix(text, if hex { 16 } else { 10 }).ok()?;
    char::from_u32(code)
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 128
}

fn is_name_char(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit() || byte == b'-' || byte == b'.'
}

fn is_xml_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_xml_space(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && is_xml_space(bytes[index]) {
        index += 1;
    }
    index
}

fn tag_name(bytes: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    let mut index = start;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == 0 {
            return None;
        }
        if byte.is_ascii_whitespace() || byte == b'/' || byte == b'>' {
            break;
        }
        index += 1;
    }
    if index == start {
        return None;
    }
    Some((bytes[start..index].to_vec(), index))
}

fn end_tag(bytes: &[u8], start: usize) -> Option<(Vec<u8>, usize)> {
    let (name, mut index) = tag_name(bytes, start + 2)?;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if bytes.get(index) != Some(&b'>') {
        return None;
    }
    Some((name, index + 1))
}

fn root_is_coalesced(bytes: &[u8]) -> bool {
    let mut index = 0;
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        index = 3;
    }
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            return false;
        }
        if bytes[index..].starts_with(b"<?") {
            let Some(end) = find_slice(bytes, index + 2, b"?>") else {
                return false;
            };
            index = end + 2;
            continue;
        }
        if bytes[index..].starts_with(b"<!--") {
            let Some(end) = find_slice(bytes, index + 4, b"-->") else {
                return false;
            };
            index = end + 3;
            continue;
        }
        if bytes[index..].starts_with(b"<!DOCTYPE") || bytes[index..].starts_with(b"<!doctype") {
            let Some(end) = find_byte(bytes, index + 2, b'>') else {
                return false;
            };
            index = end + 1;
            continue;
        }
        let name = b"<CoalescedObject";
        if !bytes[index..].starts_with(name) {
            return false;
        }
        return bytes
            .get(index + name.len())
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'>' || *byte == b'/');
    }
    false
}

/// True when a NUL occurs before the root element has closed.
fn nul_before_root_end(xml: &str) -> bool {
    let Some(nul) = xml.find('\0') else {
        return false;
    };
    root_end(&xml.as_bytes()[..nul]).is_none()
}

/// The document through the root element. The index is on a char boundary
/// because the scanner stops on ASCII markup. Production reads call `root_end`.
#[cfg(test)]
fn xml_through_root(xml: &str) -> Option<&str> {
    xml.get(..root_end(xml.as_bytes())?)
}

/// Byte index just past the root element, once that element has closed.
fn root_end(bytes: &[u8]) -> Option<usize> {
    let mut index = 0;
    let mut depth = 0i32;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"<!--") {
            let end = find_slice(bytes, index + 4, b"-->")?;
            index = end + 3;
            continue;
        }
        if bytes[index..].starts_with(b"<![CDATA[") {
            let end = find_slice(bytes, index + 9, b"]]>")?;
            index = end + 3;
            continue;
        }
        if bytes[index..].starts_with(b"<?") {
            let end = find_slice(bytes, index + 2, b"?>")?;
            index = end + 2;
            continue;
        }
        if bytes[index..].starts_with(b"<!") {
            let end = find_byte(bytes, index + 2, b'>')?;
            index = end + 1;
            continue;
        }
        if bytes[index..].starts_with(b"</") {
            let end = find_byte(bytes, index + 2, b'>')?;
            depth -= 1;
            index = end + 1;
            if depth == 0 {
                return Some(index);
            }
            continue;
        }
        let (next, empty) = finish_tag(bytes, index)?;
        if empty {
            if depth == 0 {
                return Some(next);
            }
        } else {
            depth += 1;
        }
        index = next;
    }
    None
}

fn finish_tag(bytes: &[u8], open: usize) -> Option<(usize, bool)> {
    let mut index = open + 1;
    let mut quote = 0u8;
    while index < bytes.len() {
        let byte = bytes[index];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
            index += 1;
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                quote = byte;
                index += 1;
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'>' => {
                return Some((index + 2, true));
            }
            b'>' => return Some((index + 1, false)),
            _ => index += 1,
        }
    }
    None
}

fn find_slice(bytes: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    bytes[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|pos| from + pos)
}

fn find_byte(bytes: &[u8], from: usize, byte: u8) -> Option<usize> {
    bytes[from..]
        .iter()
        .position(|item| *item == byte)
        .map(|pos| from + pos)
}

/// `Utils.StringToBytes`: empty stays empty. Any other string is UTF-8 plus a NUL.
fn string_to_bytes(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(text.len().saturating_add(1));
    out.extend_from_slice(text.as_bytes());
    out.push(0);
    out
}

fn add_count(slot: &mut i32, amount: usize) {
    let amount = i32::try_from(amount).unwrap_or(i32::MAX);
    *slot = slot.saturating_add(amount);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oar_owners::OwnerOptions;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    use std::path::Path;

    /// The OAR route every tail case below classifies under. The local name
    /// shadows the glob-imported one, so the cases keep their one-argument
    /// calls; the IAR load's own route is reached through `parse_object_asset`
    /// and exercised by the IAR replay.
    fn classify_tail(tail: &str) -> Tail {
        super::classify_tail(tail, OAR_XML_ROUTE)
    }

    struct NoLookups;

    impl OwnerLookups for NoLookups {
        fn user_exists(&mut self, _id: Uuid) -> impl Future<Output = bool> + Send {
            std::future::ready(false)
        }
        fn group_exists(&mut self, _id: Uuid) -> impl Future<Output = bool> + Send {
            std::future::ready(false)
        }
        fn alias_user(&mut self, _alias: Uuid) -> impl Future<Output = Option<Uuid>> + Send {
            std::future::ready(None)
        }
        fn add_creator_user(&mut self, _id: Uuid, _creator_data: &str) {}
    }

    struct Scripted {
        reply: String,
        scripted: Vec<Vec<bool>>,
        at: usize,
        calls: Vec<Vec<String>>,
    }

    impl AssetExistence for Scripted {
        fn assets_exist(
            &mut self,
            ids: &[String],
        ) -> impl Future<Output = Option<Vec<bool>>> + Send {
            self.calls.push(ids.to_vec());
            let reply = if self.reply == "null" {
                None
            } else if self.reply == "empty" {
                Some(Vec::new())
            } else if self.reply == "scripted" {
                let next = self.scripted.get(self.at).cloned().unwrap_or_default();
                self.at += 1;
                Some(next)
            } else {
                Some(vec![false; ids.len()])
            };
            std::future::ready(reply)
        }
    }

    fn sha256(data: &[u8]) -> String {
        format!("{:x}", Sha256::digest(data))
    }

    fn tag(xml: &str, name: &str) -> String {
        let open = format!("<{name}>");
        let Some(at) = xml.find(&open) else {
            return String::new();
        };
        let start = at + open.len();
        let close = format!("</{name}>");
        let Some(end) = xml[start..].find(&close) else {
            return String::new();
        };
        xml[start..start + end].to_string()
    }

    #[test]
    fn a_nul_inside_the_root_fails_and_one_after_the_root_does_not() {
        assert!(nul_before_root_end(
            "<SceneObjectGroup><Name>\0x</Name></SceneObjectGroup>"
        ));
        assert!(!nul_before_root_end(
            "<SceneObjectGroup><Name>boxed</Name></SceneObjectGroup>\0x"
        ));
        assert!(!nul_before_root_end("<SceneObjectGroup/>\0"));
        assert!(nul_before_root_end("<CoalescedObject>\0</CoalescedObject>"));
        assert!(!nul_before_root_end(
            "<SceneObjectGroup><Name>boxed</Name></SceneObjectGroup>"
        ));
        let trailing = "<CoalescedObject></CoalescedObject>\0";
        assert!(!nul_before_root_end(trailing));
        assert_eq!(
            xml_through_root(trailing),
            Some("<CoalescedObject></CoalescedObject>")
        );
        assert!(crate::xml::from_coalesced_xml(trailing).is_none());
        assert!(
            crate::xml::from_coalesced_xml(xml_through_root(trailing).unwrap())
                .unwrap()
                .is_empty()
        );
        // A slice to the root end still contains an interior NUL. The early
        // return above is what fails that read.
        let inside = "<CoalescedObject>\0</CoalescedObject>";
        assert_eq!(xml_through_root(inside), Some(inside));
    }

    #[test]
    fn a_duplicate_attribute_or_an_empty_target_fails_the_fragment() {
        assert!(matches!(
            classify_tail(r#"<x a="1" a="2"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail("<??>"), Tail::Rejected));
        assert!(matches!(classify_tail("<? ?>"), Tail::Rejected));
        assert!(matches!(
            classify_tail(r#"<x a="1"b="2"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail("<a:x/>"), Tail::Rejected));
        assert!(matches!(classify_tail("<? pi?>"), Tail::Rejected));
        assert!(matches!(classify_tail("<?1x?>"), Tail::Rejected));
        assert!(matches!(
            classify_tail(r#"<?xml version="1.0"?>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail(r#"<x a="1"/>"#), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<x a="1" A="2"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail("<x/>"), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<a:x xmlns:a="urn:one"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail(r#"<x a="&amp;"/>"#), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<x xmlns:a="urn" xmlns:b="urn" a:c="1" b:c="2"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail("<?pi?>"), Tail::Document));
        assert!(matches!(
            classify_tail("<?xml-stylesheet?>"),
            Tail::Document
        ));
        assert!(matches!(classify_tail("<!--c-->"), Tail::Document));
        assert!(matches!(classify_tail("<![CDATA[hello]]>"), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<x xmlns:a="urn:n" xmlns:b="urn&#x3a;n" a:q="1" b:q="2"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail("<x>]]></x>"), Tail::Rejected));
        assert!(matches!(
            classify_tail(r#"<x xmlns:xml="http://www.w3.org/XML/1998/namespac&#101;"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail("<x>&amp;</x>"), Tail::Fragment));
        assert!(matches!(classify_tail(r#"<x a="&#65;"/>"#), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<x xmlns:a="urn:one" xmlns:b="urn:two" a:q="1" b:q="2"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail("<x>&#X41;</x>"), Tail::Rejected));
        assert!(matches!(
            classify_tail(r#"<x a="&#X41;"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(classify_tail(r#"<x a="&#0;"/>"#), Tail::Fragment));
        assert!(matches!(
            classify_tail(r#"<x a="&unknown;"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail(r#"<x a="]]>"/>"#), Tail::Fragment));
        assert!(matches!(classify_tail("<!--]]>-->"), Tail::Document));
        assert!(matches!(
            classify_tail(r#"<x xmlns="urn" a="1" a="2"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(
            classify_tail(r#"<x xmlns="urn:plain"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(
            classify_tail(r#"<x xmlns="http://www.w3.org/2000/xmlns/"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(
            classify_tail(r#"<x xmlns="http://www.w3.org/2000/xmlns&#x2f;"/>"#),
            Tail::Rejected
        ));
        assert!(matches!(
            classify_tail(r#"<x xml:lang="en"/>"#),
            Tail::Fragment
        ));
        assert!(matches!(
            classify_tail(r#"<a:x xmlns:a="urn:one"><a:y/><a:z/></a:x>"#),
            Tail::Fragment
        ));
        assert!(matches!(
            classify_tail(r#"<a:x xmlns:a="urn:one"><a:y xmlns:a="urn:two"/></a:x>"#),
            Tail::Fragment
        ));
        assert!(matches!(classify_tail(r#"<x><a:y/></x>"#), Tail::Rejected));
    }

    fn nested_elements(depth: usize) -> String {
        let mut xml = String::new();
        for _ in 0..depth {
            xml.push_str("<a>");
        }
        for _ in 0..depth {
            xml.push_str("</a>");
        }
        xml
    }

    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    #[tokio::test]
    async fn a_tail_nested_to_the_limit_is_kept_and_one_past_it_is_not_stored() {
        let before = limit_hits(OAR_XML_DEPTH);
        assert!(matches!(
            classify_tail(&nested_elements(MAX_TAIL_DEPTH)),
            Tail::Fragment
        ));
        assert_eq!(limit_hits(OAR_XML_DEPTH), before);
        assert!(matches!(
            classify_tail(&nested_elements(MAX_TAIL_DEPTH + 1)),
            Tail::Rejected
        ));
        assert_eq!(limit_hits(OAR_XML_DEPTH), before + 1);

        let mut xml = String::from("<SceneObjectGroup></SceneObjectGroup>");
        xml.push_str(&nested_elements(MAX_TAIL_DEPTH + 1));
        let mut resolver = OwnerResolver::new(NoLookups, OwnerOptions::new(None, Uuid::nil()));
        assert!(
            rewrite_object_asset(&mut resolver, xml.as_bytes())
                .await
                .is_none()
        );
        assert_eq!(limit_hits(OAR_XML_DEPTH), before + 2);

        let rejected = "<SceneObjectGroup></SceneObjectGroup><x a=\"1\" a=\"2\"/>";
        assert!(
            rewrite_object_asset(&mut resolver, rejected.as_bytes())
                .await
                .is_none()
        );
        let empty_pi = "<SceneObjectGroup></SceneObjectGroup><??>";
        assert!(
            rewrite_object_asset(&mut resolver, empty_pi.as_bytes())
                .await
                .is_none()
        );
        assert_eq!(limit_hits(OAR_XML_DEPTH), before + 2);
    }

    #[tokio::test]
    async fn pin9_asset_uploads_match_the_recorded_batches() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oar-assets/load.json");
        let document: Value =
            serde_json::from_str(include_str!("../../../../fixtures/oar-assets/load.json"))
                .unwrap();
        let references = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let revision = document["revision"].as_str().unwrap();
        assert!(
            references.contains(&format!("`{revision}`")),
            "{revision} missing from REFERENCES.md ({})",
            path.display()
        );
        let estate = Uuid::parse_str(document["estateOwner"].as_str().unwrap()).unwrap();
        let object_xml = document["objectXml"].as_str().unwrap();
        let coalesced_xml = document["coalescedXml"].as_str().unwrap();
        let cases = document["cases"].as_array().unwrap();
        let modes: Vec<&str> = cases
            .iter()
            .filter_map(|case| case["mode"].as_str())
            .collect();
        assert!(modes.contains(&"forced-cache"), "{modes:?}");
        assert!(modes.contains(&"existence-reply"), "{modes:?}");
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let mut files: Vec<AssetMember> = case["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|file| AssetMember {
                    path: file["path"].as_str().unwrap().to_string(),
                    data: {
                        let embed = file.get("embed").and_then(Value::as_str).unwrap_or("");
                        let mut data = if embed == "coalesced" {
                            coalesced_xml.as_bytes().to_vec()
                        } else if file["object"].as_bool().unwrap() {
                            object_xml.as_bytes().to_vec()
                        } else {
                            file["text"].as_str().unwrap().as_bytes().to_vec()
                        };
                        if embed == "after-name" {
                            let marker = b"<Name>";
                            let at = data
                                .windows(marker.len())
                                .position(|window| window == marker)
                                .expect("object xml has no Name");
                            data.insert(at + marker.len(), 0);
                        }
                        if let Some(suffix) = file.get("suffix").and_then(Value::as_array) {
                            for byte in suffix {
                                data.push(u8::try_from(byte.as_u64().unwrap()).unwrap());
                            }
                        }
                        data
                    },
                })
                .collect();
            let scripted = case["scripted"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    row.as_array()
                        .unwrap()
                        .iter()
                        .map(|flag| flag.as_bool().unwrap())
                        .collect()
                })
                .collect();
            let mut exist = Scripted {
                reply: case["reply"].as_str().unwrap().to_string(),
                scripted,
                at: 0,
                calls: Vec::new(),
            };
            let mut resolver = OwnerResolver::new(NoLookups, OwnerOptions::new(None, estate));
            let options = AssetOptions {
                skip_assets: false,
                force_cache: case["forceCache"].as_bool().unwrap(),
                cache_available: case["cacheAvailable"].as_bool().unwrap(),
            };
            let load = load_asset_files(&mut files, &options, &mut exist, &mut resolver).await;
            assert!(load.error.is_none(), "{name}");
            assert_eq!(
                load.successful as i64,
                case["successful"].as_i64().unwrap(),
                "{name}"
            );
            assert_eq!(
                load.failed as i64,
                case["failed"].as_i64().unwrap(),
                "{name}"
            );
            assert_eq!(
                load.skipped as i64,
                case["skipped"].as_i64().unwrap(),
                "{name}"
            );
            assert_eq!(serde_json::json!(load.batches), case["batches"], "{name}");
            assert_eq!(serde_json::json!(exist.calls), case["existCalls"], "{name}");
            let stored = case["stored"].as_array().unwrap();
            assert_eq!(load.stored.len(), stored.len(), "{name}");
            for (asset, expect) in load.stored.iter().zip(stored) {
                assert_eq!(
                    asset.id.to_string(),
                    expect["id"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    asset.type_code as i64,
                    expect["type"].as_i64().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    sha256(&asset.data),
                    expect["sha256"].as_str().unwrap(),
                    "{name} {}\n{}",
                    asset.id,
                    String::from_utf8_lossy(&asset.data)
                );
                assert_eq!(asset.name, expect["name"].as_str().unwrap(), "{name}");
                assert_eq!(
                    asset.creator_id,
                    expect["creatorId"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(asset.cached, expect["cached"].as_bool().unwrap(), "{name}");
                let text = bytes_to_string(&asset.data);
                assert_eq!(
                    tag(&text, "OwnerID"),
                    expect["ownerId"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    tag(&text, "CreatorID"),
                    expect["creatorPart"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    tag(&text, "LastOwnerID"),
                    expect["lastOwnerId"].as_str().unwrap(),
                    "{name}"
                );
                assert_eq!(
                    tag(&text, "GroupID"),
                    expect["groupId"].as_str().unwrap(),
                    "{name}"
                );
            }
        }
    }

    fn tar_member(path: &str, data: &[u8], kind: u8) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        let size = format!("{:011o}", data.len());
        header[124..135].copy_from_slice(size.as_bytes());
        header[156] = kind;
        header.extend(data);
        if !data.len().is_multiple_of(512) {
            header.extend(vec![0u8; 512 - (data.len() % 512)]);
        }
        header
    }

    fn control_xml() -> &'static [u8] {
        b"<archive major_version=\"1\" minor_version=\"0\">\n\
          <regions><row><region>\n\
          <id>11111111-1111-1111-1111-111111111111</id>\n\
          <dir>west</dir>\n\
          <size_in_meters>256,256</size_in_meters>\n\
          </region></row></regions></archive>"
    }

    fn asset_name(n: u32) -> String {
        format!("regions/west/assets/cccccccc-cccc-4ccc-8ccc-{n:012x}_texture.jp2")
    }

    struct Missing;

    impl AssetExistence for Missing {
        fn assets_exist(
            &mut self,
            ids: &[String],
        ) -> impl Future<Output = Option<Vec<bool>>> + Send {
            std::future::ready(Some(vec![false; ids.len()]))
        }
    }

    fn root() -> SimulatorRegion {
        SimulatorRegion {
            id: Uuid::nil(),
            loc_x: 0,
            loc_y: 0,
        }
    }

    #[tokio::test]
    async fn skip_collects_nothing_and_an_unloaded_region_is_not_uploaded() {
        let mut bytes = tar_member("archive.xml", control_xml(), b'0');
        bytes.extend(tar_member(&asset_name(1), b"kept-body", b'0'));
        bytes.extend(tar_member(
            "regions/nope/assets/cccccccc-cccc-4ccc-8ccc-000000000002_texture.jp2",
            b"other-region",
            b'0',
        ));
        bytes.extend(tar_member("regions/west/notes/a.txt", b"note", b'0'));
        bytes.extend(tar_member("regions/west/assets/", b"", b'5'));
        let scene = root();
        let options = AssetOptions {
            skip_assets: true,
            force_cache: false,
            cache_available: false,
        };
        let mut resolver =
            OwnerResolver::new(NoLookups, OwnerOptions::new(None, Uuid::from_u128(2)));
        let skipped = load_oar_assets(
            &scene,
            &[scene],
            &bytes,
            OarSource::TarSeek,
            &options,
            &mut Missing,
            &mut resolver,
        )
        .await;
        assert!(skipped.error.is_none(), "{:?}", skipped.error);
        assert!(skipped.stored.is_empty());
        assert!(skipped.batches.is_empty());

        let mut resolver =
            OwnerResolver::new(NoLookups, OwnerOptions::new(None, Uuid::from_u128(2)));
        let loaded = load_oar_assets(
            &scene,
            &[scene],
            &bytes,
            OarSource::TarSeek,
            &AssetOptions {
                skip_assets: false,
                force_cache: false,
                cache_available: false,
            },
            &mut Missing,
            &mut resolver,
        )
        .await;
        assert!(loaded.error.is_none(), "{:?}", loaded.error);
        assert_eq!(loaded.stored.len(), 1);
        assert_eq!(loaded.stored[0].data, b"kept-body");
        assert_eq!(loaded.successful, 1);
        assert_eq!(loaded.failed, 0);
    }

    #[tokio::test]
    async fn a_walk_error_drops_the_unfinished_batch() {
        let mut bytes = tar_member("archive.xml", control_xml(), b'0');
        for n in 0..33 {
            let body = [b'A' + (n % 26) as u8];
            bytes.extend(tar_member(&asset_name(n), &body, b'0'));
        }
        let mut bad = vec![0u8; 512];
        let name = b"regions/west/assets/cccccccc-cccc-4ccc-8ccc-000000000099_texture.jp2";
        bad[..name.len()].copy_from_slice(name);
        bad[124..135].copy_from_slice(b"0000000000/");
        bad[156] = b'0';
        bytes.extend(bad);
        let scene = root();
        let mut resolver =
            OwnerResolver::new(NoLookups, OwnerOptions::new(None, Uuid::from_u128(2)));
        let load = load_oar_assets(
            &scene,
            &[scene],
            &bytes,
            OarSource::TarSeek,
            &AssetOptions {
                skip_assets: false,
                force_cache: false,
                cache_available: false,
            },
            &mut Missing,
            &mut resolver,
        )
        .await;
        assert!(load.error.is_some(), "negative size aborts the walk");
        assert_eq!(load.batches, vec![32]);
        assert_eq!(load.stored.len(), 32);
        assert_eq!(load.successful, 32);
    }
}
