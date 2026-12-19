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
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs
//     processXstate, getvarNames, ReadXList, ReadXTypedValue,
//     IsAllowedXStateType and the LoadScriptState gates
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMREngine.cs
//     SetXMLState
//   Source/OpenSim.Region.ScriptEngine.Shared/LSL_Types.cs
//     LSLInteger, LSLFloat and LeadingNumber, Vector3 and Quaternion string
//     constructors, list.Size
//   OpenMetaverse.Types/UUID.cs 846-1056 (TryParse), which
//     crate::functions::omv::uuid_try_parse already ports
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `<Variables>` state document, read the way `processXstate` reads it.
//!
//! A restored script arrives as the document `SetXMLState` carries
//! (`XMREngine.cs` 1176-1229): a `<State Engine="XEngine">` root with one
//! `<ScriptState>` child, and inside it the `<State>` name, the `<Running>`
//! flag and the `<Variables>` entries `processXstate` routes
//! (`XMRInstCtor.cs` 800-1147). [`plan_document`] is that read: it walks the
//! document through the same gates, answers each entry the way
//! `ReadXTypedValue` answers it, routes the answers through the same arms
//! into the same slot arrays, and produces the [`Plan`] the restore needs —
//! the state index the name table resolves the document's state name to, the
//! `Running` flag, the encoded globals blob for the shim to place, the
//! per-entry [`Outcome`]s the recording's `global`/`refused` lines carry,
//! and the [`Perms`] grant the `<Permissions>` case leaves the reader
//! holding (P4.13d, Q250).
//!
//! The pin's reader never refuses a start: `SetXMLState` refuses the
//! document's form before the `.state` file is written, and a read failure
//! inside `processXstate` deletes the file and starts the script fresh
//! (`XMRInstCtor.cs` 376-440, 426-440). [`DocumentError`] keeps the two
//! apart — [`DocumentError::Form`] is what `SetXMLState` would have refused,
//! [`DocumentError::Decode`] what `processXstate` would have thrown — and
//! the script thread answers either the same way: the failure is recorded
//! and the start runs without the document, as the pin's fresh default start
//! does.
//!
//! One document is the exception (P4.15): a Phlox carried-state envelope,
//! `<State Engine="InWorldz.Phlox" ... Version="1">` around the engine's
//! protobuf (`PhloxEngine.cs` 1665-1689, 1702-1715). Ferroan ports neither the Phlox
//! engine nor its state format, so [`DocumentError::PhloxEnvelope`] refuses
//! the start itself — the report names the item and the engine under
//! [`PHLOX_ENVELOPE_ROUTE`], and the script is neither reset nor started
//! empty — while a YEngine snapshot is P4.24a through P4.24e's document, not
//! a refusal of this row.
//!
//! The refusal stands at every length the pin's own reader would keep. The
//! pin carries an envelope up to its read cap
//! ([`PHLOX_ENVELOPE_MAX_BYTES`], `PhloxEngine.cs` 1656, declined only
//! above at 1726-1731), so a document past [`DOCUMENT_BYTES`] inside that
//! cap is an envelope the pin still keeps and the window refuses as itself:
//! [`phlox_envelope_head`] classifies it from its head alone, the `Engine`
//! attribute riding the opening tag before the blob. Above the cap the pin
//! itself starts fresh, and the byte bound's refusal is the pin's answer
//! there.
//!
//! Two bounds are Ferroan's own, reported through their limit ids and listed
//! in `docs/LIMITS.md`: the document's bytes and its nesting depth. The
//! pin's `<Variables>` reader bounds neither (`XMREngine.cs` 1176-1229), and
//! a document past a Ferroan bound is a refusal the pin does not have; both
//! sit above anything a grid's own state files carry. The pin's envelope cap
//! is the pin's own, not a Ferroan bound: it refuses nothing on its own and
//! carries no limit id.
//!
//! The walks index characters. C# indexes UTF-16 code units; every case the
//! recording carries is below the astral planes, as `functions/omv.rs`
//! records for the same shape (docs/found/Q362.md).

use std::collections::HashSet;

use xml::common::XmlVersion;
use xml::reader::{ParserConfig, XmlEvent};

use ferroan_diag::{
    Kind, SCRIPT_DOCUMENT_BYTES, SCRIPT_DOCUMENT_DEPTH, SCRIPT_SNAPSHOT_BYTES, log_boundary, refuse,
};
use uuid::Uuid;

use crate::functions::omv;
use crate::object::Global;
use crate::slots::GlobalArray;
use crate::snapshot::SNAPSHOT_BYTES;

/// The bytes one state document may carry.
///
/// The document rides in from the host beside the script source, and the pin
/// reads it with no bound of its own. Eight mebibytes is the snapshot blob's
/// bound ([`SNAPSHOT_BYTES`]) — the encoded globals this document produces
/// are capped the same — and a document past it is refused on
/// `script.document-bytes` and starts fresh, as every read failure does.
/// The one exception is the Phlox carried-state envelope the pin's own
/// reader would still keep: up to [`PHLOX_ENVELOPE_MAX_BYTES`] the head gate
/// ([`phlox_envelope_head`]) classifies it and the row refuses it as itself
/// (P4.15), the oversized bytes never copied. The bound authorises the
/// document's DOM rather than the DOM's own allocation — the `docs/LIMITS.md`
/// row carries the expansion factor and why it is acceptable.
pub const DOCUMENT_BYTES: u64 = 8 * 1024 * 1024;

/// The element nesting depth one state document may carry.
///
/// The pin's `XmlDocument` reads an arbitrarily deep document; this stops a
/// hostile one from walking the reader deep. Sixty-four is the snapshot
/// encoder's nesting bound and `yengine.migrate-depth`; a document deeper
/// than this is refused on `script.document-depth` and starts fresh.
pub const DOCUMENT_DEPTH: u32 = 64;

/// The pin's `Xstate fail decode` text, `XMRInstCtor.cs` 1087-1090.
const FAIL_DECODE: &str = "Xstate fail decode";

const XSL_INTEGER: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger";
const XSL_FLOAT: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat";
const XSL_STRING: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString";
const XSL_VECTOR: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3";
const XSL_ROTATION: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion";
const XSL_LIST: &str = "OpenSim.Region.ScriptEngine.Shared.LSL_Types+list";

/// The zero UUID's canonical text: `UUID.TryParse` answers the zero value
/// on a failed parse (`UUID.cs` 846-864) and the routing arm stores its
/// `ToString()` (`XMRInstCtor.cs` 939-946).
const UUID_ZERO: &str = "00000000-0000-0000-0000-000000000000";

/// The engine name a Phlox carried-state envelope carries:
/// `PhloxEngineHeader.PhloxName` (`PhloxEngineHeader.cs` 69), written into
/// the `Engine` attribute by `PhloxEngine.CarriedStateXml`
/// (`PhloxEngine.cs` 1702-1715), the writer `GetXMLState` answers with
/// (1665-1689). The pin's `SetXMLState` compares the attribute ordinally
/// against this one name (1723-1762); the first-line `Phlox` alias is a
/// header rule and no envelope carries it.
const PHLOX_ENVELOPE_ENGINE: &str = "InWorldz.Phlox";

/// The pin's read cap on a carried-state envelope: `MaxCarriedStateXmlChars`
/// (`PhloxEngine.cs` 1656), `(MaxCarriedStateBytes + 2) / 3 * 4 + 1024` over
/// `MaxCarriedStateBytes = (MAX_EVENT_QUEUE_SIZE + 1) * MAX_MEMORY`
/// = 65 * 131,072 = 8,519,680 (`PhloxEngine.cs` 1653, `RuntimeState.cs` 23,
/// `MemoryInfo.cs` 26), so 11,360,600. `SetXMLState` answers false — and the
/// script starts fresh — only above this cap (1726-1731); at or under it a
/// version "1" envelope whose blob decodes is kept and the load uses it
/// (1751-1755). The envelope is ASCII — four attributes, two element names
/// and a base64 blob — so the pin's character count is the UTF-8 byte count
/// and the byte comparison is faithful to it. This is the pin's cap, not a
/// Ferroan bound: it refuses nothing on its own and carries no limit id, the
/// refusal above it being [`DOCUMENT_BYTES`]'s, which the pin's own fresh
/// start matches.
pub(crate) const PHLOX_ENVELOPE_MAX_BYTES: u64 = 11_360_600;

/// The bytes [`phlox_envelope_head`] reads of a document past
/// [`DOCUMENT_BYTES`]: the opening tag `CarriedStateXml` writes is two
/// element names and four attributes (`PhloxEngine.cs` 1702-1715), a few
/// hundred bytes, so the head carries the whole opening tag of any envelope
/// the pin writes and the gate reads nothing past it. A head that stops
/// inside the opening tag answers `false`, and the caller's bound refusal
/// stands.
pub(crate) const PHLOX_ENVELOPE_HEAD_BYTES: usize = 4096;

/// The route the Phlox envelope refusal is reported under. It is not a
/// catalog id, so it has no `docs/LIMITS.md` row, the same as
/// [`crate::state_doc::SNAPSHOT_FRAMES_ROUTE`] and
/// [`crate::routing::YENGINE_ONLY_ROUTE`].
pub const PHLOX_ENVELOPE_ROUTE: &str = "script.phlox-envelope";

/// Does the document's head declare a Phlox carried-state envelope?
///
/// The bounded answer to the engine gate [`plan_document`] applies to a
/// document it has parsed, for the window P4.15's review found: the pin
/// keeps an envelope up to [`PHLOX_ENVELOPE_MAX_BYTES`] (its cap, declined
/// only above — `SetXMLState` 1726-1731), and the envelope's `Engine`
/// attribute rides the opening tag (`CarriedStateXml` 1707), before the blob
/// (1711-1713), so the head alone classifies a document past
/// [`DOCUMENT_BYTES`] that the pin would still keep. Above the cap the pin
/// itself starts fresh, and the caller's bound refusal is the pin's answer.
///
/// The gate reads at most [`PHLOX_ENVELOPE_HEAD_BYTES`] bytes through the
/// same parser configuration [`build_dom`] uses and answers `true` only
/// where the first element is an unqualified `<State>` carrying the `Engine`
/// attribute equal to [`PHLOX_ENVELOPE_ENGINE`] ordinally — the gate's own
/// comparison in [`plan_document`]. Everything the in-bound read refuses
/// before its engine gate answers `false` here too: a version the reader
/// would refuse, a DOCTYPE, text outside the root, a well-formedness error —
/// and the caller's bound refusal stands, which is the fresh start the pin
/// answers a document it does not parse (1733-1739). A comment and a
/// processing instruction are skipped, as [`build_dom`] skips them. The blob
/// is never read: a document whose head is the envelope's refuses as the
/// envelope, the engine-attribute gate's recorded wider refusal, the pin's
/// cap being a length check alone.
pub(crate) fn phlox_envelope_head(document: &[u8]) -> bool {
    let head = &document[..PHLOX_ENVELOPE_HEAD_BYTES.min(document.len())];
    let reader = ParserConfig::new()
        .allow_multiple_root_elements(false)
        .ignore_comments(false)
        .coalesce_characters(false)
        .create_reader(head);
    for event in reader {
        match event {
            Ok(XmlEvent::StartDocument { version, .. }) => {
                if version != XmlVersion::Version10 {
                    return false;
                }
            }
            // The events the in-bound read refuses before its engine gate:
            // a DOCTYPE, text or an end element outside the root.
            Ok(XmlEvent::Doctype { .. })
            | Ok(XmlEvent::Characters(_))
            | Ok(XmlEvent::CData(_))
            | Ok(XmlEvent::Whitespace(_))
            | Ok(XmlEvent::EndElement { .. }) => return false,
            Ok(XmlEvent::StartElement {
                name, attributes, ..
            }) => {
                return name.local_name == "State"
                    && name.namespace.is_none()
                    && attributes.iter().any(|attribute| {
                        attribute.name.namespace.is_none()
                            && attribute.name.local_name == "Engine"
                            && attribute.value == PHLOX_ENVELOPE_ENGINE
                    });
            }
            // The two events the in-bound read skips before its gates.
            Ok(XmlEvent::Comment(_)) | Ok(XmlEvent::ProcessingInstruction { .. }) => {}
            // `EndDocument` and anything a later parser adds: the head stops
            // classifying rather than guess.
            _ => return false,
        }
    }
    false
}

/// A refused Phlox carried-state envelope, as reported: the item it names
/// and the line the report carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvelopeRefusal {
    /// The item the refused envelope belongs to.
    pub item: Uuid,
    /// The route the report went out under, [`PHLOX_ENVELOPE_ROUTE`].
    pub route: &'static str,
    /// The message `log_boundary` received.
    pub message: String,
}

/// Report the Phlox envelope refusal for `item` and return it, the way
/// [`crate::state_doc`] reports a refused snapshot's stack frames: one line
/// naming the item and the engine, and the script is not reset and is not
/// started empty (P4.15).
pub(crate) fn refuse_phlox_envelope(item: Uuid) -> EnvelopeRefusal {
    let message = format!(
        "item={item} engine={PHLOX_ENVELOPE_ENGINE}: the carried state is a Phlox protobuf envelope and Ferroan does not port the Phlox engine; the script is not reset and is not started empty; keep the object on a C# region until its state converts"
    );
    log_boundary(PHLOX_ENVELOPE_ROUTE, &message);
    EnvelopeRefusal {
        item,
        route: PHLOX_ENVELOPE_ROUTE,
        message,
    }
}

/// Why the pin's reader would have failed the document.
///
/// [`DocumentError::Form`] is a refusal `SetXMLState` makes before the
/// `.state` file is written (`XMREngine.cs` 1176-1229: the document is not
/// the form this reader takes); [`DocumentError::Decode`] is a failure the
/// read itself raises, which the pin answers by deleting the `.state` file
/// and starting the script fresh (`XMRInstCtor.cs` 376-390, 426-440);
/// [`DocumentError::Bound`] is a Ferroan bound the pin does not have,
/// reported on its limit id. The script thread records all three the same
/// way and runs the start without the document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocumentError {
    /// The document is not the form the reader takes.
    Form(String),
    /// The reader failed the document where the pin's read throws.
    Decode(String),
    /// A Ferroan bound refused the document.
    Bound {
        /// The limit id the refusal reported.
        id: &'static str,
    },
    /// The document is a Phlox carried-state envelope: `<State
    /// Engine="InWorldz.Phlox" ... Version="1">` around one base64 child of
    /// the engine's protobuf (`PhloxEngine.cs` 1665-1689, 1702-1715). Ferroan does not
    /// port the Phlox engine, so this refusal is not a form refusal the
    /// start falls back from: the report names the item and the engine under
    /// [`PHLOX_ENVELOPE_ROUTE`], and the script is neither reset nor started
    /// empty (P4.15).
    PhloxEnvelope,
}

impl core::fmt::Display for DocumentError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Form(message) => write!(f, "the state document's form was refused: {message}"),
            Self::Decode(message) => write!(f, "the state document failed to decode: {message}"),
            Self::Bound { id } => write!(f, "limit {id}"),
            Self::PhloxEnvelope => {
                write!(f, "the state document is a Phlox carried-state envelope")
            }
        }
    }
}

/// One `<Variable>` entry as read: its name and type attribute, the asked
/// text the recording compares against, and the read's answer.
struct Entry {
    name: String,
    type_attr: String,
    asked: String,
    read: Read,
}

/// One entry's read answer, the shape `ReadXTypedValue` gives
/// (`XMRInstCtor.cs` 1188-1229).
///
/// [`Read::Lsl`] is one of the six allowed Shared types the second lookup
/// constructs, [`Read::Uuid`] the `OpenMetaverse.UUID` parse (a failed parse
/// answers the zero UUID), [`Read::Clr`] a boxed CLR primitive the
/// allow-list resolved and `Convert.ChangeType` answered, and [`Read::Null`]
/// the reader's silence: a type that resolved to nothing allowed, or did not
/// resolve at all. The routing arms take the LSL values and the UUID; the
/// boxed primitives and the nulls reach no arm and drop in silence, exactly
/// as the pin's `processXstate` drops them (`XMRInstCtor.cs` 892-957: an
/// entry whose value matches no `is LSL_*` test falls out of the loop with
/// nothing stored).
#[derive(Clone, Debug, PartialEq)]
enum Read {
    /// One of the six allowed `LSL_Types+` constructors answered.
    Lsl(Lsl),
    /// The `OpenMetaverse.UUID` parse answered: the canonical dashed text.
    Uuid(String),
    /// `Convert.ChangeType` answered a boxed primitive; no arm routes it.
    Clr(Clr),
    /// The reader answered null; the entry drops.
    Null,
}

/// An `LSL_Types` value the allow-list constructs.
#[derive(Clone, Debug, PartialEq)]
enum Lsl {
    /// `LSLInteger`: the leading-number parse, overflow answering -1.
    Int(i32),
    /// `LSLFloat`: the full parse, then the leading number, then 0.
    Float(f64),
    /// `LSLString`: the text itself.
    Str(String),
    /// `Vector3`: the three components, each a `double` parse.
    Vector(f64, f64, f64),
    /// `Quaternion`: the four components, each a `double` parse.
    Rotation(f64, f64, f64, f64),
    /// `list`: the items, each read through the same walk.
    List(Vec<Read>),
}

/// A boxed CLR primitive `Convert.ChangeType` answered. None routes.
#[derive(Clone, Debug, PartialEq)]
enum Clr {
    /// `System.Int32`.
    Int(i32),
    /// `System.Int64`.
    Long(i64),
    /// `System.Double`.
    Double(f64),
    /// `System.Single`.
    Single(f32),
    /// `System.String`.
    Str(String),
    /// `System.Boolean`.
    Bool(bool),
}

/// What a document reads to: the restore's whole plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The document's `<State>` text, verbatim.
    pub state_name: String,
    /// The state index the import names: the linear search of
    /// `processXstate` over the compiler's name table, with the pin's
    /// fallback to 0 for a name the table lacks (`XMRInstCtor.cs` 1092-1101).
    pub state_index: i32,
    /// The document's `<Running>` flag: `bool.Parse` of the text, the last
    /// `<Running>` winning as the pin's switch leaves it.
    pub running: bool,
    /// The encoded globals the shim places between the staged main and the
    /// import, in the snapshot blob's format: one entry per placed slot, in
    /// the slot map's order, and unplaced slots left to the staged main's
    /// typed defaults.
    pub blob: Vec<u8>,
    /// The document's entries classified in document order, the shape
    /// `RecordGlobals` records (`Variables.cs` 421-445).
    pub outcomes: Vec<Outcome>,
    /// The grant the `<Permissions>` case leaves the reader holding
    /// (P4.13d, Q250): what the pin assigns to the item at the end of the
    /// read (`XMRInstCtor.cs` 1107-1110), the zero key and 0 where the
    /// element's two gates reject the grant.
    pub perms: Perms,
}

/// The grant a document's `<Permissions>` element leaves the reader holding,
/// the shape the pin's `processXstate` assigns to the item's `PermsGranter`
/// and `PermsMask` (`XMRInstCtor.cs` 814-815, 1058-1080, 1107-1110).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Perms {
    /// The granter key: the parsed `granter` attribute, the zero key where
    /// the mask gate or the granter gate rejects the grant.
    pub granter: Uuid,
    /// The mask: the parsed `mask` attribute, 0 where either gate rejects.
    pub mask: i32,
}

/// One entry's outcome: the `global` line or the `refused` line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// The entry's `name` attribute.
    pub name: String,
    /// The entry's LSL label: what the type attribute declares. For the
    /// recording's entries that is the script's own declaration — the
    /// document's type attribute and the declaration agree on all nine.
    pub label: &'static str,
    /// What the read answered against the held value.
    pub kind: OutcomeKind,
}

/// One outcome's shape.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    /// The entry reached its slot and the held text equals the asked text.
    Global {
        /// The `globalVarNames` array the slot sits in.
        array: &'static str,
        /// The held value in the recording's text.
        value: String,
    },
    /// The entry did not reach a matching held value.
    Refused {
        /// Why not.
        why: EntryRefusal,
    },
}

/// Why an entry's line is a `refused` line: the recording's two words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryRefusal {
    /// The name is in no slot of the script's `globalVarNames` arrays.
    NoSuchGlobal,
    /// The entry did not place the value the held comparison sees — the
    /// reader dropped it, or a later entry overwrote it.
    TypeNotAccepted,
}

impl EntryRefusal {
    /// The recording's word for this refusal.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoSuchGlobal => "no-such-global",
            Self::TypeNotAccepted => "type-not-accepted",
        }
    }
}

/// The bound refusal of a document past [`DOCUMENT_BYTES`], in one place so
/// the reader ([`plan_document`]) and the scheduler's over-limit marker
/// (`thread.rs`, which hands the worker the observed length instead of
/// copying the bytes at all) report the readout identically.
pub(crate) fn refuse_document_bytes(len: u64) -> DocumentError {
    refuse(
        SCRIPT_DOCUMENT_BYTES,
        Kind::Hard,
        DOCUMENT_BYTES,
        len,
        "script.document",
    );
    DocumentError::Bound {
        id: SCRIPT_DOCUMENT_BYTES,
    }
}

/// Read `document` the way the pin's reader reads it, against the script's
/// slot map and state-name table.
///
/// `globals` is [`crate::assign_global_slots`] over the script's tokens and
/// `state_names` is [`crate::state_names`] over the same stream: the name
/// tables `processXstate` reads back from the compiled asset
/// (`XMRInstCtor.cs` 822-869, 1092-1101), which the pinned engine's asset
/// header does not carry and the token walk recovers.
///
/// # Errors
///
/// Returns [`DocumentError`] for every way the pin's read fails or a Ferroan
/// bound refuses the document; the caller records the failure and starts the
/// script fresh, as the pin does.
pub fn plan_document(
    document: &[u8],
    globals: &[Global],
    state_names: &[String],
) -> Result<Plan, DocumentError> {
    let len = u64::try_from(document.len()).unwrap_or(u64::MAX);
    if len > DOCUMENT_BYTES {
        // P4.15's window, the review's FIX: the pin keeps a Phlox envelope
        // up to its own read cap (`SetXMLState` declines only above
        // `MaxCarriedStateXmlChars`, `PhloxEngine.cs` 1726-1731), and the
        // envelope's `Engine` attribute rides the opening tag, before the
        // blob (`CarriedStateXml` 1707, 1711-1713), so the head alone
        // classifies it. Inside the cap the envelope refuses as itself,
        // with no byte-bound readout behind it — the refusal is the
        // envelope's own route; above the cap the pin itself starts fresh,
        // and the bound refusal is the pin's answer there.
        if len <= PHLOX_ENVELOPE_MAX_BYTES && phlox_envelope_head(document) {
            return Err(DocumentError::PhloxEnvelope);
        }
        return Err(refuse_document_bytes(len));
    }
    // The pin's reader is handed a .NET string; the byte boundary is
    // Ferroan's own, and a document that is not UTF-8 never reaches LoadXml.
    let text = core::str::from_utf8(document)
        .map_err(|_| DocumentError::Form("the document is not UTF-8".to_owned()))?;
    let dom = build_dom(text)?;

    // SetXMLState's gates (XMREngine.cs 1189-1211): the root is <State>, its
    // Engine attribute is one of the two names, and <ScriptState> is its
    // child. GetAttribute answers the empty string for a missing attribute,
    // so a missing Engine refuses the same as a wrong one. SelectSingleNode
    // from the document reaches the root element itself.
    let root = if dom.name == "State" && !dom.namespaced {
        &dom
    } else {
        return Err(DocumentError::Form("no <State> root".to_owned()));
    };
    let engine = root
        .attr("Engine")
        .ok_or_else(|| DocumentError::Form("<State> lacks the Engine attribute".to_owned()))?;
    // P4.15: Phlox's carried-state envelope comes first. The pin's Phlox
    // engine writes `<State Engine="InWorldz.Phlox" UUID Asset Version="1">`
    // around its protobuf state (`PhloxEngine.cs` 1665-1689, 1702-1715), and its
    // `SetXMLState` takes no other engine's document (1723-1762); Ferroan
    // ports neither Phlox's VM nor its state format, so the envelope is not
    // a form refusal the start falls back from — it refuses the start itself,
    // the report naming the item and the engine, and the script is neither
    // reset nor started empty. The comparison is the pin's: the one engine
    // name, ordinally; the first-line `Phlox` alias is a header rule and no
    // envelope the pin writes carries it.
    if engine == PHLOX_ENVELOPE_ENGINE {
        return Err(DocumentError::PhloxEnvelope);
    }
    if engine != "YEngine" && engine != "XEngine" {
        return Err(DocumentError::Form(format!(
            "<State> Engine is {engine:?}, not this engine's name"
        )));
    }
    let script_state = root
        .child("ScriptState")
        .ok_or_else(|| DocumentError::Form("no <ScriptState> child".to_owned()))?;
    // The inner Engine attribute: "YEngine" sends LoadScriptState to the
    // native capture reader (XMRInstCtor.cs 617-626), a different row's;
    // this reader takes the external <Variables> form only.
    if script_state
        .attr("Engine")
        .is_some_and(|name| name == "YEngine")
    {
        return Err(DocumentError::Form(
            "<ScriptState> Engine=\"YEngine\" is the native capture form".to_owned(),
        ));
    }

    // processXstate's first gate (XMRInstCtor.cs 802-808): exactly one
    // <ScriptState> element in the document, wherever it sits.
    if count_script_states(&dom) != 1 {
        return Err(DocumentError::Decode(
            "Xstate <ScriptState> missing".to_owned(),
        ));
    }
    // LoadScriptState's external path requires the <Variables> child
    // (XMRInstCtor.cs 618-625, MissingEngineAttribute).
    if script_state.child("Variables").is_none() {
        return Err(DocumentError::Decode(FAIL_DECODE.to_owned()));
    }

    // The switch over <ScriptState>'s children (XMRInstCtor.cs 875-1085).
    // State, Running and Permissions are read here and the Variables entries
    // follow, in the order the switch reaches them. Queue, Plugins,
    // MinEventDelay and ExperienceKey belong to the later rows (P4.19j-1)
    // and are skipped without their content read, and an unknown element
    // takes the switch's silent default. A text child is skipped here as
    // the switch skips it: #text takes no case.
    let mut state_name = String::new();
    let mut running = false;
    // The grant the reader ends up holding (P4.13d, Q250): the zero key and
    // 0 the pin's locals start at (`XMRInstCtor.cs` 814-815), replaced only
    // where the Permissions case's two gates take the grant, and assigned to
    // the item unconditionally at the end of the read (1107-1110).
    let mut perms_granter = Uuid::nil();
    let mut perms_mask = 0i32;
    let mut entries: Vec<Entry> = Vec::new();
    for piece in &script_state.content {
        let Content::Node(node) = piece else {
            continue;
        };
        if node.namespaced {
            continue;
        }
        match node.name.as_str() {
            "State" => state_name = node.inner_text(),
            "Running" => {
                running = parse_bool(&node.inner_text())
                    .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
            }
            "Variables" => read_variables(node, globals, &mut entries)?,
            "Permissions" => read_permissions(node, &mut perms_granter, &mut perms_mask)?,
            _ => {}
        }
    }

    // The slot each entry's value routes to, the placement it makes, and
    // the held comparison, per entry in document order (Variables.cs
    // 421-445). The value's own type picks the array, and the name must be
    // a slot of that array: the pin's six name dictionaries each answer
    // their own names, and a name declared in another array places nothing.
    let slots: Vec<Option<usize>> = entries
        .iter()
        .map(|entry| slot_of(entry, globals))
        .collect();
    let mut placed: Vec<Option<Read>> = vec![None; globals.len()];
    for (entry, slot) in entries.iter().zip(&slots) {
        if let Some(index) = slot {
            placed[*index] = Some(entry.read.clone());
        }
    }
    let mut held: Vec<Option<String>> = Vec::with_capacity(globals.len());
    for (index, global) in globals.iter().enumerate() {
        let array = GlobalArray::from_type_name(&global.type_name);
        held.push(match &placed[index] {
            Some(read) => Some(value_text(read)),
            None => array.and_then(default_text),
        });
    }
    let outcomes = entries
        .iter()
        .zip(&slots)
        .map(|(entry, slot)| Outcome {
            name: entry.name.clone(),
            label: label_of(&entry.type_attr),
            kind: outcome_kind(entry, *slot, &held, globals),
        })
        .collect();

    // The state index: the linear search over the name table, first match,
    // with the pin's fallback to 0 for a name the table lacks. The table's
    // length is the source's, far below i32's range.
    let found = state_names
        .iter()
        .position(|name| *name == state_name)
        .unwrap_or(0);
    let state_index = i32::try_from(found).unwrap_or(0);
    let blob = encode_blob(&placed, globals)?;
    Ok(Plan {
        state_name,
        state_index,
        running,
        blob,
        outcomes,
        perms: Perms {
            granter: perms_granter,
            mask: perms_mask,
        },
    })
}

/// The `<Permissions>` case (`XMRInstCtor.cs` 1058-1080), read the way the
/// pin's switch reads it.
///
/// The `mask` attribute is read first and parsed with `int.TryParse`
/// (`NumberStyles.Integer`: the trim, the one sign, the ASCII digits and the
/// `i32` range [`crate::functions::try_parse_integer`] carries) — a
/// text the parse refuses answers 0, and the granter is not read behind a
/// zero mask. A missing `mask` attribute is no refusal of the element:
/// `GetNamedItem` answers null, the `.Value` read throws, and the bare catch
/// turns it into the whole document's `Xstate fail decode` (1089). A non-zero
/// mask reads the `granter` attribute the same way — missing there too fails
/// the whole document — and parses it with `UUID.TryParse`, which answers the
/// zero key on a failed parse (`UUID.cs` 846-864, the port
/// [`crate::functions::omv::uuid_try_parse`], compared with the uuid crate's
/// nil test). The grant is taken only where
/// the granter is not the zero key, and then both are taken together: the
/// mask never survives the granter's gate, and the granter never survives
/// the mask's. What the gates leave is what the read ends holding, and the
/// pin assigns it to the item unconditionally (1107-1110), so an element the
/// gates reject leaves the zero key and 0 the locals started at (814-815).
///
/// A second element behaves as the pin's switch leaves it: the assignment is
/// inside the gates, so a later element the gates reject does not clear an
/// earlier grant.
fn read_permissions(node: &Node, granter: &mut Uuid, mask: &mut i32) -> Result<(), DocumentError> {
    let mask_text = node
        .attr("mask")
        .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
    let parsed_mask = crate::functions::try_parse_integer(mask_text).unwrap_or(0);
    if parsed_mask == 0 {
        return Ok(());
    }
    let granter_text = node
        .attr("granter")
        .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
    // The parse answers the canonical dashed text; a failed parse answers the
    // zero key the pin's out parameter holds, and neither is the granter the
    // gates take unless it is not the zero key.
    let parsed = omv::uuid_try_parse(granter_text)
        .and_then(|text| Uuid::parse_str(&text).ok())
        .unwrap_or_else(Uuid::nil);
    if parsed.is_nil() {
        return Ok(());
    }
    *granter = parsed;
    *mask = parsed_mask;
    Ok(())
}

/// Read the `<Variables>` element's entries into `entries`, in document
/// order.
fn read_variables(
    variables: &Node,
    globals: &[Global],
    entries: &mut Vec<Entry>,
) -> Result<(), DocumentError> {
    for piece in &variables.content {
        match piece {
            // The whitespace-only text children are the oracle document's
            // own newlines, which the pin's reader steps over; a text child
            // with content reaches ReadXTypedValue's attribute read and the
            // null dereference its catch turns into the fail decode.
            Content::Text(text) if text.trim().is_empty() => {}
            Content::Text(_) => return Err(DocumentError::Decode(FAIL_DECODE.to_owned())),
            Content::Node(node) => {
                let name = node
                    .attr("name")
                    .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
                let type_attr = node
                    .attr("type")
                    .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
                let read = read_typed(node)?;
                let asked = asked_text(node, type_attr);
                // TB295's shape: the routed list's Size charge walks the
                // items, and a null or unknown-type item throws there
                // (LSL_Types.cs 818-861) — the whole document fails. The
                // charge only runs for a routed list (XMRInstCtor.cs 953),
                // so an unrouted entry's bad items drop with the entry.
                if let Read::Lsl(Lsl::List(items)) = &read {
                    let routed = globals.iter().any(|global| {
                        global.name == *name
                            && GlobalArray::from_type_name(&global.type_name)
                                == Some(GlobalArray::Lists)
                    });
                    if routed {
                        check_list_size(items)?;
                    }
                }
                entries.push(Entry {
                    name: name.to_owned(),
                    type_attr: type_attr.to_owned(),
                    asked,
                    read,
                });
            }
        }
    }
    Ok(())
}

/// The slot an entry's read places into: the global whose name matches and
/// whose array is the one the value's routing arm names, or `None` when the
/// value routes nowhere or the name is not a slot of that array.
fn slot_of(entry: &Entry, globals: &[Global]) -> Option<usize> {
    let array = route(&entry.read)?;
    globals.iter().position(|global| {
        global.name == entry.name && GlobalArray::from_type_name(&global.type_name) == Some(array)
    })
}

/// The array a read's routing arm places it in (`XMRInstCtor.cs` 892-957).
fn route(read: &Read) -> Option<GlobalArray> {
    match read {
        Read::Lsl(Lsl::Int(_)) => Some(GlobalArray::Integers),
        Read::Lsl(Lsl::Float(_)) => Some(GlobalArray::Floats),
        Read::Lsl(Lsl::Str(_)) => Some(GlobalArray::Strings),
        Read::Lsl(Lsl::Vector(..)) => Some(GlobalArray::Vectors),
        Read::Lsl(Lsl::Rotation(..)) => Some(GlobalArray::Rotations),
        Read::Lsl(Lsl::List(_)) => Some(GlobalArray::Lists),
        Read::Uuid(_) => Some(GlobalArray::Strings),
        Read::Clr(_) | Read::Null => None,
    }
}

/// What one entry's outcome kind is: the held comparison
/// (`Variables.cs` 426-443).
fn outcome_kind(
    entry: &Entry,
    slot: Option<usize>,
    held: &[Option<String>],
    globals: &[Global],
) -> OutcomeKind {
    let Some(index) = slot else {
        // The recording's search is over every array by name: no slot at
        // all is `no-such-global`; a slot of another array holds some value
        // this entry does not carry, which is `type-not-accepted`.
        let any_slot = globals.iter().any(|global| global.name == entry.name);
        return OutcomeKind::Refused {
            why: if any_slot {
                EntryRefusal::TypeNotAccepted
            } else {
                EntryRefusal::NoSuchGlobal
            },
        };
    };
    match held.get(index).and_then(|text| text.as_ref()) {
        Some(text) if *text == entry.asked => OutcomeKind::Global {
            array: GlobalArray::from_type_name(&globals[index].type_name)
                .map_or("unknown", GlobalArray::type_name),
            value: text.clone(),
        },
        _ => OutcomeKind::Refused {
            why: EntryRefusal::TypeNotAccepted,
        },
    }
}

/// The entry's asked text: the list's items joined, or the element's text
/// (`Variables.cs` 431-433).
fn asked_text(node: &Node, type_attr: &str) -> String {
    if type_attr == "list" {
        node.elements()
            .map(|item| item.inner_text())
            .collect::<Vec<String>>()
            .join("|")
    } else {
        node.inner_text()
    }
}

/// The recording's label for a type attribute.
fn label_of(type_attr: &str) -> &'static str {
    match type_attr {
        XSL_INTEGER | "System.Int32" => "integer",
        XSL_FLOAT | "System.Double" | "System.Single" => "float",
        XSL_STRING | "System.String" => "string",
        "OpenMetaverse.UUID" => "key",
        XSL_VECTOR => "vector",
        XSL_ROTATION => "rotation",
        "list" | XSL_LIST => "list",
        _ => "unknown",
    }
}

/// Build the document's node tree from the event stream.
fn build_dom(text: &str) -> Result<Node, DocumentError> {
    let reader = ParserConfig::new()
        .allow_multiple_root_elements(false)
        .ignore_comments(false)
        .coalesce_characters(false)
        .create_reader(text.as_bytes());
    let mut stack: Vec<Partial> = Vec::new();
    let mut root: Option<Node> = None;
    let mut depth = 0u64;
    for event in reader {
        match event.map_err(|error| {
            DocumentError::Form(format!("the document is not well-formed XML: {error}"))
        })? {
            XmlEvent::StartDocument { version, .. } if version != XmlVersion::Version10 => {
                return Err(DocumentError::Form(format!(
                    "the document declares XML version {version:?}"
                )));
            }
            XmlEvent::Doctype { .. } => {
                return Err(DocumentError::Form(
                    "the document carries a DOCTYPE".to_owned(),
                ));
            }
            XmlEvent::StartElement {
                name, attributes, ..
            } => {
                depth += 1;
                if depth > u64::from(DOCUMENT_DEPTH) {
                    refuse(
                        SCRIPT_DOCUMENT_DEPTH,
                        Kind::Hard,
                        u64::from(DOCUMENT_DEPTH),
                        depth,
                        "script.document",
                    );
                    return Err(DocumentError::Bound {
                        id: SCRIPT_DOCUMENT_DEPTH,
                    });
                }
                // The pin's LoadXml refuses a repeated attribute, and the
                // document refuses it here too: xml-rs rejects the
                // redefinition at parse time and the refusal rides as the
                // well-formedness form refusal. The set is the second belt,
                // for a duplicate the reader might not flag — and a hash set
                // because one element's attribute count carries no bound but
                // the document's own byte bound, where a linear-scan test
                // would turn a near-bound document into an O(n²) walk on the
                // script thread.
                let mut seen: HashSet<&str> = HashSet::with_capacity(attributes.len());
                for attribute in &attributes {
                    if attribute.name.namespace.is_none()
                        && !seen.insert(attribute.name.local_name.as_str())
                    {
                        return Err(DocumentError::Form(format!(
                            "<{}> repeats the {} attribute",
                            name.local_name, attribute.name.local_name
                        )));
                    }
                }
                stack.push(Partial {
                    name: name.local_name.to_string(),
                    namespaced: name.namespace.is_some(),
                    attrs: attributes
                        .iter()
                        .filter(|a| a.name.namespace.is_none())
                        .map(|a| (a.name.local_name.to_string(), a.value.clone()))
                        .collect(),
                    content: Vec::new(),
                });
            }
            XmlEvent::EndElement { .. } => {
                let Some(partial) = stack.pop() else {
                    return Err(DocumentError::Form(
                        "the document ends outside its root".to_owned(),
                    ));
                };
                depth -= 1;
                let node = Node {
                    name: partial.name,
                    namespaced: partial.namespaced,
                    attrs: partial.attrs,
                    content: partial.content,
                };
                match stack.last_mut() {
                    Some(parent) => parent.content.push(Content::Node(node)),
                    None => root = Some(node),
                }
            }
            XmlEvent::Characters(value) | XmlEvent::CData(value) | XmlEvent::Whitespace(value) => {
                match stack.last_mut() {
                    Some(top) => match top.content.last_mut() {
                        Some(Content::Text(last)) => last.push_str(&value),
                        _ => top.content.push(Content::Text(value)),
                    },
                    // Text outside the root is not well-formed; the reader
                    // refuses it before this arm, and the arm keeps the
                    // stream honest if it ever does not.
                    None => {
                        return Err(DocumentError::Form(
                            "text outside the root element".to_owned(),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(DocumentError::Form(
            "the document ends inside an open element".to_owned(),
        ));
    }
    root.ok_or_else(|| DocumentError::Form("the document carries no element".to_owned()))
}

/// One element node of the document tree.
struct Node {
    name: String,
    namespaced: bool,
    attrs: Vec<(String, String)>,
    content: Vec<Content>,
}

/// One piece of an element's content, in document order.
enum Content {
    /// A run of text (characters, CDATA or whitespace).
    Text(String),
    /// A child element.
    Node(Node),
}

/// A partially built node on the builder stack.
struct Partial {
    name: String,
    namespaced: bool,
    attrs: Vec<(String, String)>,
    content: Vec<Content>,
}

impl Node {
    /// The first unqualified child element of this name,
    /// `SelectSingleNode`.
    fn child(&self, name: &str) -> Option<&Node> {
        self.content.iter().find_map(|piece| match piece {
            Content::Node(node) if node.name == name && !node.namespaced => Some(node),
            _ => None,
        })
    }

    /// The element children, in order.
    fn elements(&self) -> impl Iterator<Item = &Node> {
        self.content.iter().filter_map(|piece| match piece {
            Content::Node(node) => Some(node),
            _ => None,
        })
    }

    /// An attribute's value, `GetNamedItem(...).Value` for the unqualified
    /// name; a namespaced attribute is not the attribute C# matches.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// `InnerText`: every text descendant, in document order.
    fn inner_text(&self) -> String {
        let mut out = String::new();
        self.push_inner_text(&mut out);
        out
    }

    fn push_inner_text(&self, out: &mut String) {
        for piece in &self.content {
            match piece {
                Content::Text(text) => out.push_str(text),
                Content::Node(node) => node.push_inner_text(out),
            }
        }
    }
}

/// Count the unqualified `<ScriptState>` elements anywhere in the tree,
/// `GetElementsByTagName`'s count.
fn count_script_states(root: &Node) -> usize {
    let mut count = usize::from(root.name == "ScriptState" && !root.namespaced);
    for piece in &root.content {
        if let Content::Node(child) = piece {
            count += count_script_states(child);
        }
    }
    count
}

/// Read one element the way `ReadXTypedValue` reads it
/// (`XMRInstCtor.cs` 1188-1229).
fn read_typed(node: &Node) -> Result<Read, DocumentError> {
    let type_attr = node
        .attr("type")
        .ok_or_else(|| DocumentError::Decode(FAIL_DECODE.to_owned()))?;
    // The two special spellings come first, before any type resolution.
    if type_attr == "list" {
        return Ok(Read::Lsl(Lsl::List(read_list(node)?)));
    }
    if type_attr == "OpenMetaverse.UUID" {
        // TryParse answers the zero UUID on a failed parse, and the routing
        // arm stores its ToString(): the canonical dashed text either way.
        let text = omv::uuid_try_parse(&node.inner_text()).unwrap_or_else(|| UUID_ZERO.to_owned());
        return Ok(Read::Uuid(text));
    }
    // The first lookup resolves the bare CLR names; the six the allow-list
    // takes convert, and a conversion the text refuses throws the document
    // (Convert.ChangeType's FormatException and OverflowException reach the
    // catch at XMRInstCtor.cs 1087). The answer itself routes nowhere.
    if let Some(clr) = clr_convert(type_attr, &node.inner_text())? {
        return Ok(Read::Clr(clr));
    }
    // The second lookup: the Shared assembly's nested types, allow-listed
    // (IsAllowedXStateType, 1181-1186). Anything else — unresolvable, or
    // resolved-but-not-allowed — answers null, and the entry drops.
    match type_attr {
        XSL_INTEGER => Ok(Read::Lsl(Lsl::Int(lsl_integer(&node.inner_text())))),
        XSL_FLOAT => Ok(Read::Lsl(Lsl::Float(lsl_float(&node.inner_text())))),
        XSL_STRING => Ok(Read::Lsl(Lsl::Str(node.inner_text()))),
        XSL_VECTOR => {
            vector3_construct(&node.inner_text()).map(|(x, y, z)| Read::Lsl(Lsl::Vector(x, y, z)))
        }
        XSL_ROTATION => quaternion_construct(&node.inner_text())
            .map(|(x, y, z, w)| Read::Lsl(Lsl::Rotation(x, y, z, w))),
        XSL_LIST => {
            // Activator.CreateInstance(list, new object[] { InnerText })
            // binds the params constructor with the one string: a list of
            // one boxed string item.
            Ok(Read::Lsl(Lsl::List(vec![Read::Clr(Clr::Str(
                node.inner_text(),
            ))])))
        }
        _ => Ok(Read::Null),
    }
}

/// Read one `<Variable type="list">` the way `ReadXList` reads it
/// (`XMRInstCtor.cs` 1155-1165): every child element is an item read
/// through the same walk. A non-whitespace text child reaches the item's
/// attribute read and the null dereference the catch turns into the fail
/// decode.
fn read_list(node: &Node) -> Result<Vec<Read>, DocumentError> {
    let mut items = Vec::new();
    for child in &node.content {
        match child {
            Content::Node(item) => items.push(read_typed(item)?),
            Content::Text(text) if text.trim().is_empty() => {}
            Content::Text(_) => return Err(DocumentError::Decode(FAIL_DECODE.to_owned())),
        }
    }
    Ok(items)
}

/// The `Size` charge a routed list makes (`LSL_Types.cs` 818-861): a null
/// item throws `null entry in List.Size`, and an item of no listed type
/// throws `Unknown type in List.Size`. The UUID, the boxed `long` and the
/// boxed `bool` are the documents' reachable shapes of that last throw.
fn check_list_size(items: &[Read]) -> Result<(), DocumentError> {
    for item in items {
        match item {
            Read::Null => {
                return Err(DocumentError::Decode("null entry in List.Size".to_owned()));
            }
            Read::Uuid(_) => {
                return Err(DocumentError::Decode(
                    "Unknown type in List.Size: OpenMetaverse.UUID".to_owned(),
                ));
            }
            Read::Clr(Clr::Long(_)) => {
                return Err(DocumentError::Decode(
                    "Unknown type in List.Size: System.Int64".to_owned(),
                ));
            }
            Read::Clr(Clr::Bool(_)) => {
                return Err(DocumentError::Decode(
                    "Unknown type in List.Size: System.Boolean".to_owned(),
                ));
            }
            Read::Lsl(Lsl::List(nested)) => check_list_size(nested)?,
            _ => {}
        }
    }
    Ok(())
}

/// `Convert.ChangeType(text, type)` for the six allow-listed CLR names
/// (`XMRInstCtor.cs` 1213-1226): the answer routes nowhere, but a text the
/// conversion refuses throws, and the throw fails the whole document.
fn clr_convert(type_attr: &str, text: &str) -> Result<Option<Clr>, DocumentError> {
    let fail = || DocumentError::Decode(FAIL_DECODE.to_owned());
    match type_attr {
        "System.Int32" => plain_int(text).map(Clr::Int).map(Some).ok_or_else(fail),
        "System.Int64" => plain_long(text).map(Clr::Long).map(Some).ok_or_else(fail),
        "System.Double" => dotnet_float(text, true)
            .map(Clr::Double)
            .map(Some)
            .ok_or_else(fail),
        "System.Single" => clr_single(text).map(Some).ok_or_else(fail),
        "System.String" => Ok(Some(Clr::Str(text.to_owned()))),
        "System.Boolean" => parse_bool(text).map(Clr::Bool).map(Some).ok_or_else(fail),
        _ => Ok(None),
    }
}

/// `int.Parse` under the integer styles `Convert.ChangeType` reaches:
/// leading and trailing white, one leading sign, digits, and the range the
/// `OverflowException` answers.
fn plain_int(text: &str) -> Option<i32> {
    let t = text.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The magnitude parses in i128 and the sign applies after the range
    // check: `int.MinValue`'s magnitude ("2147483648") does not fit an i32
    // parse, while the pin's `int.Parse("-2147483648")` is the minimum, not
    // a refusal. A digit run past i128 answers no parse here and an
    // `OverflowException` there — the same refusal either way.
    let mag: i128 = digits.parse().ok()?;
    if neg {
        if mag > i32::MIN.unsigned_abs() as i128 {
            return None;
        }
        Some((-mag) as i32)
    } else if mag <= i32::MAX as i128 {
        Some(mag as i32)
    } else {
        None
    }
}

/// `long.Parse` under the same styles.
fn plain_long(text: &str) -> Option<i64> {
    let t = text.trim();
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The same magnitude-then-sign shape as `plain_int`: `long.MinValue`'s
    // magnitude ("9223372036854775808") does not fit an i64 parse, while the
    // pin's `long.Parse("-9223372036854775808")` is the minimum.
    let mag: i128 = digits.parse().ok()?;
    if neg {
        if mag > i64::MIN.unsigned_abs() as i128 {
            return None;
        }
        Some((-mag) as i64)
    } else if mag <= i64::MAX as i128 {
        Some(mag as i64)
    } else {
        None
    }
}

/// `bool.Parse` (`XMRInstCtor.cs` 880 and the CLR arms): the trimmed text,
/// either word, in any case.
fn parse_bool(text: &str) -> Option<bool> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// `double.TryParse` under `NumberStyles.Float` — and, for the CLR double
/// conversion, `AllowThousands` too — in `Utils.EnUsCulture`. The grammar is
/// `functions/net.rs`'s `parse_float`, which the recorded probes verified:
/// en-US accepts the `NaN` word and the `∞` symbol under these styles,
/// rejects the word "infinity", the integer part's grouping commas carry no
/// value and are not validated (probe2: "1,234.5" 1234.5, "1,,2" 12, "1," 1,
/// ",1" no parse), a leading '.' opens the fraction directly, the fraction
/// is digits only (probe2: "1.234,56e7" no parse), an exponent needs at
/// least one digit (probe1: "1e" no parse), and an overflow answers no parse
/// at all.
fn dotnet_float(text: &str, allow_thousands: bool) -> Option<f64> {
    let t = text.trim();
    let bytes = t.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let rest = &t[i..];
    let rb = rest.as_bytes();
    if rest.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    if rest == "\u{221e}" {
        return Some(if neg {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if rb.is_empty() {
        return None;
    }
    // The grammar, `functions/net.rs`'s `parse_float` shape exactly — the
    // recorded probe answers verified it: a leading '.' opens the fraction
    // directly, otherwise the integer part is digits and grouping commas
    // (which carry no value and are not validated — the probe answers
    // "1,,2" as 12 and ",1" as no parse), then a '.' opens the digits-only
    // fraction, then the optional exponent.
    let mut j = 0;
    if rb[0] == b'.' {
        j += 1;
        let frac = j;
        while j < rb.len() && rb[j].is_ascii_digit() {
            j += 1;
        }
        if j == frac {
            // "." and ".e5" carry no digit at all.
            return None;
        }
    } else {
        if !rb[0].is_ascii_digit() {
            return None;
        }
        j += 1;
        while j < rb.len() && (rb[j].is_ascii_digit() || (allow_thousands && rb[j] == b',')) {
            j += 1;
        }
        if j < rb.len() && rb[j] == b'.' {
            j += 1;
            while j < rb.len() && rb[j].is_ascii_digit() {
                j += 1;
            }
        }
    }
    if j < rb.len() && (rb[j] == b'e' || rb[j] == b'E') {
        j += 1;
        if j < rb.len() && (rb[j] == b'+' || rb[j] == b'-') {
            j += 1;
        }
        let exp = j;
        while j < rb.len() && rb[j].is_ascii_digit() {
            j += 1;
        }
        if j == exp {
            return None;
        }
    }
    if j != rb.len() {
        return None;
    }
    // Rust's parse answers the same grammar from here; the normalization
    // keeps a trailing "." parseable, and the infinity check turns the
    // overflow the C# TryParse refuses into the same no-parse.
    let mut norm = String::with_capacity(rest.len() + 1);
    if neg {
        norm.push('-');
    }
    for &b in &rb[..j] {
        if b != b',' {
            norm.push(b as char);
        }
    }
    if norm.ends_with('.') {
        norm.push('0');
    }
    let value: f64 = norm.parse().ok()?;
    if value.is_infinite() && !rest.starts_with('\u{221e}') {
        return None;
    }
    Some(value)
}

/// `Convert.ChangeType(text, typeof(float))`: the same grammar and symbols
/// as the double, rounded to the single's range — an overflow past
/// `f32::MAX` answers no parse, as `Single.Parse` throws.
fn clr_single(text: &str) -> Option<Clr> {
    let value = dotnet_float(text, true)?;
    if value.is_nan() {
        return Some(Clr::Single(f32::NAN));
    }
    if value.is_infinite() {
        return Some(Clr::Single(if value.is_sign_negative() {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        }));
    }
    let rounded = value as f32;
    if rounded.is_infinite() {
        return None;
    }
    Some(Clr::Single(rounded))
}

/// `LSLInteger(ReadOnlySpan<char>)` (`LSL_Types.cs` 2574-2659): leading
/// spaces, the `0x` hex arm, one leading sign, then the digit walk — every
/// accumulation `checked`, so an overflow answers -1. The mis-scans are the
/// pin's: a sign before `0x` takes the digit walk, which stops at the `x`,
/// and `-2147483648` overflows the positive accumulation and answers -1
/// like any other overflow.
fn lsl_integer(text: &str) -> i32 {
    let s: Vec<char> = text.chars().collect();
    if s.is_empty() {
        return 0;
    }
    let len = s.len();
    // The leading-space skip is a do-while over the whole string: a string
    // of nothing but spaces ends with the last space as `c`.
    let mut indx = 0usize;
    let mut c = loop {
        let ch = s[indx];
        if ch != ' ' {
            break ch;
        }
        indx += 1;
        if indx >= len {
            break s[len - 1];
        }
    };
    let mut value: i32 = 0;
    if c == '0' {
        indx += 1;
        if indx >= len {
            return 0;
        }
        c = s[indx];
        if c == 'x' || c == 'X' {
            let mut uvalue: u32 = 0;
            loop {
                indx += 1;
                if indx >= len {
                    break;
                }
                let Some(rc) = hex_nibble(s[indx]) else {
                    break;
                };
                match uvalue.checked_mul(16).and_then(|v| v.checked_add(rc)) {
                    Some(next) => uvalue = next,
                    // The checked block throws; the catch answers -1.
                    None => return -1,
                }
            }
            // (int)uvalue: the bit pattern, wrapping.
            return uvalue as i32;
        }
        // A `0` that opens no hex arm falls into the digit walk as itself.
    }
    let mut neg = false;
    if c == '+' {
        indx += 1;
        if indx >= len {
            return 0;
        }
        c = s[indx];
    } else if c == '-' {
        indx += 1;
        if indx >= len {
            return 0;
        }
        neg = true;
        c = s[indx];
    }
    while c.is_ascii_digit() {
        let rc = i32::from(c as u8 - b'0');
        match value.checked_mul(10).and_then(|v| v.checked_add(rc)) {
            Some(next) => value = next,
            None => return -1,
        }
        indx += 1;
        if indx >= len {
            break;
        }
        c = s[indx];
    }
    if neg {
        // The accumulation cannot carry i32::MIN here (its walk overflowed
        // to -1 first), so the negation cannot overflow.
        value = value.wrapping_neg();
    }
    value
}

fn hex_nibble(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(u32::from(c as u8 - b'0')),
        'a'..='f' => Some(u32::from(c as u8 - b'a') + 10),
        'A'..='F' => Some(u32::from(c as u8 - b'A') + 10),
        _ => None,
    }
}

/// `LSLFloat(ReadOnlySpan<char>)` (`LSL_Types.cs` 2968-2979): the full
/// parse, then the leading number, then 0. A string the whole of which
/// parses — including the `NaN` word — is read as before; `(float)"1ef"`
/// is 1.0 and `(float)"e10"` is 0.0, as the constructor's own comment
/// records.
fn lsl_float(text: &str) -> f64 {
    if let Some(value) = dotnet_float(text, false) {
        return value;
    }
    let number = leading_number(text);
    if number.is_empty() {
        return 0.0;
    }
    dotnet_float(&number, false).unwrap_or(0.0)
}

/// `LeadingNumber` (`LSL_Types.cs` 2985-3014): the longest leading decimal
/// number — spaces, an optional sign, digits with an optional decimal point
/// (at least one digit), and an exponent only when digits follow it. The
/// space skip is `char.IsWhiteSpace`; Rust's Unicode whitespace answers the
/// same characters the probes carry, NBSP aside (docs/found/Q362.md).
fn leading_number(text: &str) -> String {
    let s: Vec<char> = text.chars().collect();
    let len = s.len();
    let mut i = 0;
    while i < len && s[i].is_whitespace() {
        i += 1;
    }
    let start = i;
    if i < len && (s[i] == '+' || s[i] == '-') {
        i += 1;
    }
    let mut digits = 0;
    while i < len && s[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < len && s[i] == '.' {
        i += 1;
        while i < len && s[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return String::new();
    }
    let mut end = i;
    if i < len && (s[i] == 'e' || s[i] == 'E') {
        let mut j = i + 1;
        if j < len && (s[j] == '+' || s[j] == '-') {
            j += 1;
        }
        let mut exp_digits = 0;
        while j < len && s[j].is_ascii_digit() {
            j += 1;
            exp_digits += 1;
        }
        if exp_digits > 0 {
            end = j;
        }
    }
    s[start..end].iter().collect()
}

/// The opening scan both composite constructors make: the first ',' or '<',
/// and where it sat; the last character and the end when neither comes.
fn opening_scan(s: &[char]) -> (char, usize) {
    let len = s.len();
    let mut comma = 0usize;
    loop {
        let c = s[comma];
        if c == ',' || c == '<' {
            return (c, comma);
        }
        comma += 1;
        if comma >= len {
            return (s[len - 1], len);
        }
    }
}

/// The separator scan: `while (++comma < len) { if s[comma] == stop break; }`.
fn sep_scan(s: &[char], mut comma: usize, stop: char) -> usize {
    let len = s.len();
    loop {
        comma += 1;
        if comma >= len {
            return comma;
        }
        if s[comma] == stop {
            return comma;
        }
    }
}

/// One component's `double.TryParse` over `s[start..comma]`: `None` is the
/// failed parse (the constructor's zero arm), and the `Err` is the
/// `ArgumentOutOfRangeException` the pin's slice throws when a scan ran off
/// the end — a trailing separator with the slice past the string.
fn component(s: &[char], start: usize, comma: usize) -> Result<Option<f64>, DocumentError> {
    if start > comma || comma > s.len() {
        return Err(DocumentError::Decode(FAIL_DECODE.to_owned()));
    }
    let text: String = s[start..comma].iter().collect();
    Ok(dotnet_float(&text, false))
}

/// `Vector3(ReadOnlySpan<char>)` (`LSL_Types.cs` 95-165): the first ',' or
/// '<' opens, the three components parse as doubles, and every failure arm
/// answers the zero vector. The shape that throws is the pin's: after the
/// last guarded component, the scan for the closing '>' runs off the end
/// and the slice C# takes is past the string — `ArgumentOutOfRangeException`
/// reaching the catch, which fails the whole document.
fn vector3_construct(text: &str) -> Result<(f64, f64, f64), DocumentError> {
    let s: Vec<char> = text.chars().collect();
    let len = s.len();
    if len < 5 {
        return Ok((0.0, 0.0, 0.0));
    }
    let (c, mut comma) = opening_scan(&s);
    let mut start = 0usize;
    if c == '<' {
        comma += 1;
        start = comma;
        comma = sep_scan(&s, comma, ',');
    }
    if comma > len - 3 {
        return Ok((0.0, 0.0, 0.0));
    }
    let Some(x) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0));
    };
    comma += 1;
    start = comma;
    comma = sep_scan(&s, comma, ',');
    if comma > len - 1 {
        return Ok((0.0, 0.0, 0.0));
    }
    let Some(y) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0));
    };
    comma += 1;
    start = comma;
    comma = sep_scan(&s, comma, '>');
    let Some(z) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0));
    };
    Ok((x, y, z))
}

/// `Quaternion(ReadOnlySpan<char>)` (`LSL_Types.cs` 490-587): the same walk
/// with the fourth component and the identity answer on every failure arm.
fn quaternion_construct(text: &str) -> Result<(f64, f64, f64, f64), DocumentError> {
    let s: Vec<char> = text.chars().collect();
    let len = s.len();
    if len < 7 {
        return Ok((0.0, 0.0, 0.0, 1.0));
    }
    let (c, mut comma) = opening_scan(&s);
    let mut start = 0usize;
    if c == '<' {
        comma += 1;
        start = comma;
        comma = sep_scan(&s, comma, ',');
    }
    if comma > len - 5 {
        return Ok((0.0, 0.0, 0.0, 1.0));
    }
    let Some(x) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0, 1.0));
    };
    comma += 1;
    start = comma;
    comma = sep_scan(&s, comma, ',');
    if comma > len - 3 {
        return Ok((0.0, 0.0, 0.0, 1.0));
    }
    let Some(y) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0, 1.0));
    };
    comma += 1;
    start = comma;
    comma = sep_scan(&s, comma, ',');
    if comma > len - 1 {
        return Ok((0.0, 0.0, 0.0, 1.0));
    }
    let Some(z) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0, 1.0));
    };
    comma += 1;
    start = comma;
    comma = sep_scan(&s, comma, '>');
    let Some(w) = component(&s, start, comma)? else {
        return Ok((0.0, 0.0, 0.0, 1.0));
    };
    Ok((x, y, z, w))
}

/// One placed read's text in the recording's shape, `ValueText`
/// (`Variables.cs` 484-500). The boxed `Single` item is the one shape the
/// pin's reader holds and the recording's own `ValueText` has no arm for —
/// it throws there; this widens it, a divergence docs/found/Q247.md records,
/// reachable only from a document no recording carries.
fn value_text(read: &Read) -> String {
    match read {
        Read::Lsl(Lsl::Int(value)) => value.to_string(),
        Read::Lsl(Lsl::Float(value)) => num(*value),
        Read::Lsl(Lsl::Str(text)) => text.clone(),
        Read::Lsl(Lsl::Vector(x, y, z)) => format!("<{}, {}, {}>", num(*x), num(*y), num(*z)),
        Read::Lsl(Lsl::Rotation(x, y, z, w)) => {
            format!("<{}, {}, {}, {}>", num(*x), num(*y), num(*z), num(*w))
        }
        Read::Lsl(Lsl::List(items)) => items
            .iter()
            .map(value_text)
            .collect::<Vec<String>>()
            .join("|"),
        Read::Uuid(text) => text.clone(),
        Read::Clr(Clr::Int(value)) => value.to_string(),
        Read::Clr(Clr::Double(value)) => num(*value),
        Read::Clr(Clr::Single(value)) => num(f64::from(*value)),
        Read::Clr(Clr::Str(text)) => text.clone(),
        // Placement refuses these first: a routed list's Size charge threw
        // on the null, the UUID or the unlisted boxed type, and an unrouted
        // entry places nothing its text could be read from.
        Read::Null | Read::Clr(Clr::Long(_)) | Read::Clr(Clr::Bool(_)) => String::new(),
    }
}

/// The held text of a slot nothing placed: the array's default, in the
/// recording's shape. The strings default is the pin's null element, whose
/// text no asked text can equal — every unplaced string entry refuses. The
/// rotation default is the pin's zero quaternion; the engine's staged
/// identity `<0, 0, 0, 1>` answers the same comparison differently, and
/// docs/found/Q247.md records the divergence for the one shape that reaches
/// it.
fn default_text(array: GlobalArray) -> Option<String> {
    match array {
        GlobalArray::Integers => Some("0".to_owned()),
        GlobalArray::Floats => Some(num(0.0)),
        GlobalArray::Strings => None,
        GlobalArray::Vectors => Some("<0, 0, 0>".to_owned()),
        GlobalArray::Rotations => Some("<0, 0, 0, 0>".to_owned()),
        GlobalArray::Lists => Some(String::new()),
        GlobalArray::Arrays
        | GlobalArray::Chars
        | GlobalArray::Objects
        | GlobalArray::SdtObjects
        | GlobalArray::SdtInterfaces => None,
    }
}

/// A held number's text: `Num(d)`, `d.ToString("R", invariant)`
/// (`Variables.cs` 502). Rust's `Display` answers the same shortest
/// round-trip for the finite values a grid's own state files carry; the
/// exponent shapes past `1e15` and below `1e-4`, and the infinity's word
/// ("Infinity" against Rust's "inf"), are the divergences
/// docs/found/Q247.md records.
fn num(value: f64) -> String {
    format!("{value}")
}

/// Encode the placed globals into the snapshot blob's format: one entry per
/// placed slot in the slot map's order, each `u16 name-len | "_g"+name |
/// u8 kind | payload`, and the unplaced slots left out so the shim's
/// `write_globals` keeps the staged main's typed defaults.
fn encode_blob(placed: &[Option<Read>], globals: &[Global]) -> Result<Vec<u8>, DocumentError> {
    let count = u32::try_from(placed.iter().filter(|slot| slot.is_some()).count())
        .map_err(|_| DocumentError::Decode("the placed global count".to_owned()))?;
    let mut out = Vec::new();
    blob_append(&mut out, &count.to_le_bytes())?;
    for (index, global) in globals.iter().enumerate() {
        let Some(read) = &placed[index] else {
            continue;
        };
        // The name goes in as the prefix and the name, so no intermediate
        // buffer is built ahead of the bound, as the snapshot encoder does.
        let name_len = u16::try_from(b"_g".len() + global.name.len())
            .map_err(|_| DocumentError::Decode("the global name".to_owned()))?;
        blob_append(&mut out, &name_len.to_le_bytes())?;
        blob_append(&mut out, b"_g")?;
        blob_append(&mut out, global.name.as_bytes())?;
        write_doc_value(&mut out, read, 0)?;
    }
    Ok(out)
}

/// Write one placed read's payload, the snapshot encoder's kinds and
/// narrowing: a float, a vector component or a rotation component is
/// narrowed to f32 before it is written.
fn write_doc_value(out: &mut Vec<u8>, read: &Read, depth: u32) -> Result<(), DocumentError> {
    if depth > DOCUMENT_DEPTH {
        return Err(DocumentError::Decode(
            "the list nests deeper than the encoder allows".to_owned(),
        ));
    }
    match read {
        Read::Lsl(Lsl::Int(value)) | Read::Clr(Clr::Int(value)) => {
            blob_append(out, &[1])?;
            blob_append(out, &value.to_le_bytes())?;
            Ok(())
        }
        Read::Lsl(Lsl::Float(value)) | Read::Clr(Clr::Double(value)) => {
            blob_append(out, &[2])?;
            blob_append(out, &(*value as f32).to_bits().to_le_bytes())?;
            Ok(())
        }
        Read::Clr(Clr::Single(value)) => {
            blob_append(out, &[2])?;
            blob_append(out, &value.to_bits().to_le_bytes())?;
            Ok(())
        }
        Read::Lsl(Lsl::Str(text)) | Read::Uuid(text) | Read::Clr(Clr::Str(text)) => {
            blob_append(out, &[3])?;
            let len = u32::try_from(text.len())
                .map_err(|_| DocumentError::Decode("the string".to_owned()))?;
            blob_append(out, &len.to_le_bytes())?;
            blob_append(out, text.as_bytes())?;
            Ok(())
        }
        Read::Lsl(Lsl::Vector(x, y, z)) => {
            blob_append(out, &[4])?;
            for value in [*x, *y, *z] {
                blob_append(out, &(value as f32).to_bits().to_le_bytes())?;
            }
            Ok(())
        }
        Read::Lsl(Lsl::Rotation(x, y, z, w)) => {
            blob_append(out, &[5])?;
            for value in [*x, *y, *z, *w] {
                blob_append(out, &(value as f32).to_bits().to_le_bytes())?;
            }
            Ok(())
        }
        Read::Lsl(Lsl::List(items)) => {
            blob_append(out, &[6])?;
            let count = u32::try_from(items.len())
                .map_err(|_| DocumentError::Decode("the list".to_owned()))?;
            blob_append(out, &count.to_le_bytes())?;
            for item in items {
                write_doc_value(out, item, depth + 1)?;
            }
            Ok(())
        }
        // Placement refuses these: check_list_size threw on a routed list's
        // null, UUID or unlisted item, and an unrouted read places nothing.
        Read::Null | Read::Clr(Clr::Long(_)) | Read::Clr(Clr::Bool(_)) => Err(
            DocumentError::Decode("the placed value has no encoding".to_owned()),
        ),
    }
}

/// Append to the blob, refusing the append that would carry it past
/// [`SNAPSHOT_BYTES`], the bound the shim's parse carries and the readout
/// reports, exactly as the snapshot encoder's append does.
fn blob_append(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), DocumentError> {
    let len = u64::try_from(out.len()).unwrap_or(u64::MAX);
    let add = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let would = len.saturating_add(add);
    if would > SNAPSHOT_BYTES {
        refuse(
            SCRIPT_SNAPSHOT_BYTES,
            Kind::Hard,
            SNAPSHOT_BYTES,
            would,
            "script.snapshot",
        );
        return Err(DocumentError::Bound {
            id: SCRIPT_SNAPSHOT_BYTES,
        });
    }
    out.extend_from_slice(bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refusal readouts of one limit id, counted from the diag metrics —
    /// the same reader `tests/snapshot_globals.rs` uses.
    fn refuse_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .and_then(|count| count.trim().parse().ok())
            .unwrap_or(0)
    }

    /// A delta reading of the refusal counters is only sound while no
    /// competing test raises the same limit id: the counters are
    /// process-global and libtest runs the tests of one binary in parallel
    /// threads, so a raise landing inside another test's `before`/`after`
    /// window moves both readings at once. Every test that fires or deltas
    /// `SCRIPT_DOCUMENT_BYTES` holds this lock for its whole body (the shape
    /// of `ferroan_physics`' terrain `test_refusal_lock`).
    fn document_bound_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    #[test]
    fn plain_int_answers_the_minimum_and_refuses_past_the_range() {
        // The pin's `int.Parse` answers `int.MinValue` for the magnitude an
        // i32 parse cannot hold; the old magnitude-in-i32 parse refused it and
        // failed the whole document.
        assert_eq!(plain_int("-2147483648"), Some(i32::MIN));
        assert_eq!(plain_int("2147483647"), Some(i32::MAX));
        assert_eq!(plain_int("+2147483647"), Some(i32::MAX));
        assert_eq!(plain_int("-0"), Some(0));
        assert_eq!(plain_int("0007"), Some(7));
        assert_eq!(plain_int(" 42 "), Some(42));
        assert_eq!(plain_int("2147483648"), None);
        assert_eq!(plain_int("-2147483649"), None);
        assert_eq!(plain_int("18446744073709551616"), None);
        assert_eq!(plain_int(""), None);
        assert_eq!(plain_int("42x"), None);
        assert_eq!(plain_int("--1"), None);
    }

    #[test]
    fn plain_long_answers_the_minimum_and_refuses_past_the_range() {
        assert_eq!(plain_long("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(plain_long("9223372036854775807"), Some(i64::MAX));
        assert_eq!(plain_long("-9223372036854775809"), None);
        assert_eq!(plain_long("9223372036854775808"), None);
        assert_eq!(plain_long("-99999999999999999999"), None);
        assert_eq!(plain_long(" 7 "), Some(7));
    }

    #[test]
    fn dotnet_float_answers_the_recorded_probe_rows() {
        // The probe rows `functions/net.rs` records from the pin (probe2 and
        // probe1), in the f64 shape: the grouping commas carry no value.
        assert_eq!(dotnet_float("1,234.5", true), Some(1234.5));
        assert_eq!(dotnet_float("1,,2", true), Some(12.0));
        assert_eq!(dotnet_float("1,", true), Some(1.0));
        assert_eq!(dotnet_float(",1", true), None);
        assert_eq!(dotnet_float("1.234,56e7", true), None);
        assert_eq!(dotnet_float("1e", true), None);
        // The grouped forms a strict-threes validation refused although the
        // pin converts them (the review's two cases).
        assert_eq!(dotnet_float("12,345", true), Some(12345.0));
        assert_eq!(dotnet_float("12,345.678", true), Some(12345.678));
        assert_eq!(dotnet_float("1,234,567", true), Some(1234567.0));
        assert_eq!(dotnet_float("1,234,567,890", true), Some(1234567890.0));
        // The leading-dot form the old grammar refused; .NET and the pin's
        // `double.TryParse` both answer it.
        assert_eq!(dotnet_float(".5", true), Some(0.5));
        assert_eq!(dotnet_float("-.5", true), Some(-0.5));
        assert_eq!(dotnet_float("5.", true), Some(5.0));
        assert_eq!(dotnet_float(".", true), None);
        assert_eq!(dotnet_float(".e5", true), None);
        assert_eq!(dotnet_float("1,234.5.6", true), None);
        // The symbols and the overflow the pin answers no parse for.
        assert!(dotnet_float("NaN", true).is_some_and(|v| v.is_nan()));
        assert_eq!(dotnet_float("\u{221e}", true), Some(f64::INFINITY));
        assert_eq!(dotnet_float("-\u{221e}", true), Some(f64::NEG_INFINITY));
        assert_eq!(dotnet_float("infinity", true), None);
        assert_eq!(dotnet_float("1e999", true), None);
        // Without AllowThousands a comma answers no parse, as before.
        assert_eq!(dotnet_float("1,234.5", false), None);
        assert_eq!(dotnet_float("1,234.5,6", false), None);
    }

    #[test]
    fn lsl_float_reads_the_leading_dot_the_old_grammar_refused() {
        // LSL_Types.cs 2968-2979: the full parse first — the pin's
        // `double.TryParse` answers ".5" as 0.5, so the constructor never
        // reaches its leading-number fallback for it.
        assert_eq!(lsl_float(".5"), 0.5);
        assert_eq!(lsl_float("1ef"), 1.0);
        assert_eq!(lsl_float("e10"), 0.0);
    }

    #[test]
    fn clr_convert_answers_the_minima_the_pin_converts() {
        // Convert.ChangeType reaches int.Parse / long.Parse, which answer the
        // two minima; the old magnitude parse refused them and failed the
        // whole document where the pin places the value.
        let converted = clr_convert("System.Int32", "-2147483648").unwrap();
        assert!(
            matches!(converted, Some(Clr::Int(i32::MIN))),
            "{converted:?}"
        );
        let converted = clr_convert("System.Int64", "-9223372036854775808").unwrap();
        assert!(
            matches!(converted, Some(Clr::Long(i64::MIN))),
            "{converted:?}"
        );
    }

    #[test]
    fn plan_document_refuses_a_repeated_attribute_the_pins_loadxml_refuses() {
        // The pin's LoadXml refuses the repeated attribute, and so does the
        // document: xml-rs rejects the redefinition at parse time and the
        // refusal rides as the well-formedness form refusal naming the
        // attribute (build_dom's hash set is the second belt).
        let document = "<State Engine=\"XEngine\" a=\"1\" a=\"2\"><ScriptState/></State>";
        let error = plan_document(document.as_bytes(), &[], &[])
            .expect_err("the repeated attribute is refused");
        let DocumentError::Form(text) = error else {
            panic!("expected the form refusal, got {error:?}");
        };
        assert!(
            text.contains("Attribute 'a' is redefined"),
            "the refusal should name the repeated attribute: {text}"
        );
    }

    #[test]
    fn plan_document_refuses_past_its_byte_bound_with_a_readout() {
        let _guard = document_bound_lock();
        let before = refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES);
        let oversize = vec![b'x'; usize::try_from(DOCUMENT_BYTES + 1).expect("the size fits")];
        let error = plan_document(&oversize, &[], &[]).expect_err("the bound refuses");
        let DocumentError::Bound { id } = error else {
            panic!("the byte bound should refuse with its id, got {error:?}");
        };
        assert_eq!(id, ferroan_diag::SCRIPT_DOCUMENT_BYTES);
        assert_eq!(
            refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES),
            before + 1,
            "the refusal leaves the script.document-bytes readout"
        );
    }

    #[test]
    fn plan_document_refuses_past_its_depth_bound_and_allows_the_bound() {
        // One level past the 64-element bound refuses at the 65th start
        // element, before any form gate, with its readout.
        let before = refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_DEPTH);
        let mut deep = String::new();
        for _ in 0..65 {
            deep.push_str("<a>");
        }
        for _ in 0..65 {
            deep.push_str("</a>");
        }
        let error = plan_document(deep.as_bytes(), &[], &[]).expect_err("the bound refuses");
        let DocumentError::Bound { id } = error else {
            panic!("the depth bound should refuse with its id, got {error:?}");
        };
        assert_eq!(id, ferroan_diag::SCRIPT_DOCUMENT_DEPTH);
        assert_eq!(
            refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_DEPTH),
            before + 1,
            "the refusal leaves the script.document-depth readout"
        );

        // Exactly the bound passes the DOM builder and reaches the first form
        // gate: the bound is 64 levels, not 63.
        let mut at_bound = String::new();
        for _ in 0..64 {
            at_bound.push_str("<a>");
        }
        for _ in 0..64 {
            at_bound.push_str("</a>");
        }
        let error = plan_document(at_bound.as_bytes(), &[], &[])
            .expect_err("the <a> root is not the <State> root");
        assert!(
            matches!(error, DocumentError::Form(_)),
            "64 levels should reach the form gate, got {error:?}"
        );
    }

    #[test]
    fn the_phlox_gate_refuses_the_envelope_and_only_the_envelope() {
        // P4.15: the Phlox carried-state envelope — the shape
        // `PhloxEngine.CarriedStateXml` writes (`PhloxEngine.cs` 1702-1715),
        // the answer `GetXMLState` gives (1665-1689) — refuses as itself, not
        // as the form refusal the start falls back from. The Version the pin
        // writes is "1" (`CarriedStateVersion`, 1640); the gate reads the
        // Engine attribute alone, so an envelope of another version is still
        // Phlox state Ferroan cannot run and refuses the same.
        let envelope = "<State Engine=\"InWorldz.Phlox\" \
                        UUID=\"00000000-0000-0000-0000-000000000001\" \
                        Asset=\"00000000-0000-0000-0000-000000000002\" Version=\"1\">\
                        <ScriptState>aGk=</ScriptState></State>";
        assert_eq!(
            plan_document(envelope.as_bytes(), &[], &[]),
            Err(DocumentError::PhloxEnvelope),
            "the envelope must refuse as the Phlox envelope"
        );
        let versioned = envelope.replace("Version=\"1\"", "Version=\"2\"");
        assert_eq!(
            plan_document(versioned.as_bytes(), &[], &[]),
            Err(DocumentError::PhloxEnvelope),
            "another envelope version is still Phlox state"
        );

        // The first-line alias is a header rule (`PhloxEngineHeader.cs` 69-75)
        // and no envelope the pin writes carries it: it stays the form refusal
        // the fresh start falls back from, as every other engine name does.
        let alias = envelope.replace("Engine=\"InWorldz.Phlox\"", "Engine=\"Phlox\"");
        assert!(
            matches!(
                plan_document(alias.as_bytes(), &[], &[]),
                Err(DocumentError::Form(_))
            ),
            "the alias must stay the form refusal"
        );

        // This engine's own names pass the gate — a YEngine snapshot is
        // P4.24a through P4.24e's document, not a refusal of this row. The
        // read goes on past the gate and fails where this row's reader fails:
        // the envelope's `<ScriptState>` carries no `<Variables>` child.
        for engine in ["YEngine", "XEngine"] {
            let own =
                envelope.replace("Engine=\"InWorldz.Phlox\"", &format!("Engine=\"{engine}\""));
            let error = plan_document(own.as_bytes(), &[], &[])
                .expect_err("the envelope without <Variables> still refuses");
            assert!(
                !matches!(error, DocumentError::PhloxEnvelope),
                "{engine} must not be the Phlox envelope refusal, got {error:?}"
            );
        }
    }

    /// A Phlox envelope of exactly `total` bytes: an opening tag under the
    /// given engine name, a base64 filler blob and the closing tag. The
    /// filler stands in for the captured state — Ferroan never decodes the
    /// blob, and the pin's cap is the length check at `SetXMLState`
    /// 1726-1731 — and an 'A' run is valid base64, decoding to zeroes.
    fn phlox_envelope_of(total: usize, engine: &str) -> String {
        let head = format!(
            "<State Engine=\"{engine}\" \
             UUID=\"00000000-0000-0000-0000-000000000001\" \
             Asset=\"00000000-0000-0000-0000-000000000002\" Version=\"1\">\
             <ScriptState>"
        );
        let tail = "</ScriptState></State>";
        assert!(
            total > head.len() + tail.len(),
            "the envelope must carry a blob of its own"
        );
        let mut out = String::with_capacity(total);
        out.push_str(&head);
        out.push_str(&"A".repeat(total - head.len() - tail.len()));
        out.push_str(tail);
        assert_eq!(out.len(), total);
        out
    }

    #[test]
    fn the_phlox_gate_refuses_an_oversize_envelope_up_to_the_pins_cap() {
        // The review's FIX: the pin keeps a Phlox envelope up to its own
        // read cap — `MaxCarriedStateXmlChars` (`PhloxEngine.cs` 1656) =
        // ((64 + 1) * 0x20000 + 2) / 3 * 4 + 1024 = 11,360,600 characters
        // (`RuntimeState.cs` 23, `MemoryInfo.cs` 26), and the envelope is
        // ASCII, so characters are bytes. A document past Ferroan's
        // `DOCUMENT_BYTES` (8 * 1024 * 1024 = 8,388,608) but within the
        // pin's cap is an envelope the pin still carries, so it refuses as
        // itself — classified from the head alone, since the `Engine`
        // attribute rides the opening tag (`CarriedStateXml` 1707) — and
        // the byte bound's readout does not fire: the refusal is the
        // envelope's own route, not a bound. Above the cap the pin itself
        // starts fresh (1726-1731), and the bound refusal is the pin's
        // answer. The literals are the pin's arithmetic, not this crate's
        // constants: a test derived from either could not kill a mutation
        // of it.
        const DOCUMENT_BOUND: usize = 8 * 1024 * 1024;
        const PIN_CAP: usize = 11_360_600;
        let _guard = document_bound_lock();

        // In the window: the envelope refuses as itself, with no byte-bound
        // readout behind it.
        let in_window = phlox_envelope_of(9 * 1024 * 1024, "InWorldz.Phlox");
        assert!(
            in_window.len() > DOCUMENT_BOUND && in_window.len() <= PIN_CAP,
            "the case must sit in the window the pin keeps"
        );
        let before = refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES);
        assert_eq!(
            plan_document(in_window.as_bytes(), &[], &[]),
            Err(DocumentError::PhloxEnvelope),
            "an envelope the pin keeps must refuse as itself past the byte bound"
        );
        assert_eq!(
            refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES),
            before,
            "the envelope refusal leaves no byte-bound readout"
        );

        // Exactly the pin's cap: still the envelope — the cap is inclusive,
        // `SetXMLState` declining only above it (1726).
        let at_cap = phlox_envelope_of(PIN_CAP, "InWorldz.Phlox");
        assert_eq!(
            plan_document(at_cap.as_bytes(), &[], &[]),
            Err(DocumentError::PhloxEnvelope),
            "the envelope at the pin's cap must refuse as itself"
        );

        // One past the cap: the bound refusal, with its readout.
        let past_cap = phlox_envelope_of(PIN_CAP + 1, "InWorldz.Phlox");
        let before = refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES);
        let error = plan_document(past_cap.as_bytes(), &[], &[]).expect_err("the bound refuses");
        assert!(
            matches!(
                error,
                DocumentError::Bound {
                    id: ferroan_diag::SCRIPT_DOCUMENT_BYTES
                }
            ),
            "one past the pin's cap must be the byte bound, got {error:?}"
        );
        assert_eq!(
            refuse_hits(ferroan_diag::SCRIPT_DOCUMENT_BYTES),
            before + 1,
            "the bound refusal leaves the readout once"
        );

        // The head gate answers the one engine name, ordinally: an oversize
        // document under the alias or under this engine's own names stays
        // the bound refusal — the alias is a first-line header rule and no
        // envelope the pin writes carries it, and a YEngine or XEngine
        // document is another row's, past a bound Ferroan owns.
        for engine in ["Phlox", "YEngine", "XEngine"] {
            let other = phlox_envelope_of(9 * 1024 * 1024, engine);
            let error = plan_document(other.as_bytes(), &[], &[])
                .expect_err("the oversize document still refuses");
            assert!(
                matches!(
                    error,
                    DocumentError::Bound {
                        id: ferroan_diag::SCRIPT_DOCUMENT_BYTES
                    }
                ),
                "an oversize {engine}-headed document must stay the bound refusal, got {error:?}"
            );
        }
    }
}
