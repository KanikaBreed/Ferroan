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
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCapture.cs
//     GetExecutionState, MigrateOutEventHandler, AppendXMLDetectArray,
//     GetXMLDetect, AppendXMLObjectArray, GetXMLObject
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs
//     LoadScriptState, ValidateStateMetadata, RestoreEventQueue,
//     RestoreDetectParams, ExtractXMLObjectArray, ExtractXMLObjectValue,
//     IsAllowedXStateType, MigrateInEventHandler
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstAbstract.cs
//     MigrateIn, MigrateOut and the Ser tags
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstMain.cs
//     migrationVersion, stateSchemaVersion, BuildGlobalsSignature,
//     BuildApiFingerprint
//   Source/OpenSim.Region.ScriptEngine.YEngine/XMREngine.cs
//     GetXMLState
//   Source/OpenSim.Region.ScriptEngine.Shared/LSL_Types.cs
//     Vector3(ReadOnlySpan<char>), Quaternion(ReadOnlySpan<char>),
//     LSLInteger(ReadOnlySpan<char>), LSLFloat(ReadOnlySpan<char>),
//     LSLFloat.LeadingNumber, Vector3.ToString, Quaternion.ToString,
//     LSLFloat.ToString, LSLInteger.ToString, LSLString.ToString
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The YEngine script state document: the XML wrapper around the snapshot
//! blob, and the refusal of a snapshot that carries stack frames (P4.24c).
//!
//! The wrapper is what [`XMRInstance.GetExecutionState`]
//! (`XMRInstCapture.cs` 57-218) writes into the item's `.state` file and what
//! `LoadScriptState` (`XMRInstCtor.cs` 609-751) reads back. The inner
//! `<ScriptState>` carries the base64 `<Snapshot>` — the `MigrateOutEventHandler`
//! stream — beside the queue (`<EventQueue>`), the detect data
//! (`<DetectArray>` and the per-event `<DetectParams>`) and the plugins
//! (`<Plugins>`), with the running flag, the state metadata and the
//! permissions around them:
//!
//! ```text
//! <ScriptState Engine="YEngine" Asset="…" SourceHash="…" StateSchemaVersion="…"
//!              MigrationVersion="…" GlobalsSignature="…" ApiFingerprint="…">
//!   <Snapshot>base64 of the MigrateOutEventHandler stream</Snapshot>
//!   <Running>True|False</Running>
//!   <DoGblInit>True|False</DoGblInit>
//!   <scrpTime>…</scrpTime>            (optional; malformed is ignored)
//!   <mEvtDly>…</mEvtDly>              (optional; malformed fails the load)
//!   <Permissions granter="…" mask="…"/>
//!   <DetectArray>…</DetectArray>      (optional; the active event's records)
//!   <EventQueue><Event Name="…">…</Event>…</EventQueue>
//!   <Plugins><plugin type="…">…</plugin>…</Plugins>
//!   <ExperienceKey>…</ExperienceKey>  (optional)
//!   <LHeapUse>…</LHeapUse>            (optional; malformed fails the load)
//! </ScriptState>
//! ```
//!
//! The document arrives as the `.state` file itself (root `<ScriptState>`),
//! as the full `GetXMLState` output (root `<State Engine="YEngine" UUID
//! Asset>` wrapping it, `XMREngine.cs` 1132-1170) or as the OAR
//! `<SavedScriptState>` block; [`parse`] accepts all three and takes the
//! first `<ScriptState>` element in document order. The `<ScriptState>`
//! `Engine` attribute decides the reader: `YEngine` takes the snapshot path
//! below, and anything else — including the `<Variables>` hypergrid form
//! `processXstate` reads — is [`LoadFailure::NotSnapshot`], which is not this
//! row's document.
//!
//! The snapshot blob is the `MigrateOutEventHandler` stream
//! (`XMRInstCapture.cs` 225-232): the migration version byte, the constant
//! `16` byte, then `MigrateOut` (`XMRInstAbstract.cs` 1484-1507) — `ehArgs`,
//! `doGblInit`, `stateCode`, `eventCode`, the eleven global arrays and then
//! the stack frames, each a function name, a call number and the frame's
//! object array, ending with the empty string. One reference table spans the
//! whole stream (`MigrateIn`, `XMRInstAbstract.cs` 1819-1855), so the arrays
//! and `ehArgs` share one [`MigrateReader`].
//!
//! **The write side (P4.25b, Q283).** [`write_xml_state`] writes the document
//! back: the `<State Engine="YEngine" UUID Asset>` envelope (`GetXMLState`,
//! `XMREngine.cs` 1132-1170) around the `<ScriptState>` `GetExecutionState`
//! builds, element for element and attribute for attribute in the pin's own
//! order, carrying the queue, the running flag and the rest of the capture's
//! children, and the blob assembled the way `MigrateOutEventHandler` writes
//! it — **no stack frames**, because a snapshot that carries them is refused
//! on the way in (below) and the writer never produces one. `SourceHash` is
//! the compiled object's `sourceHash` (`XMRInstCapture.cs` 69), the
//! token-stream MD5 P4.24 ports, not the sixbit cache key. The document is
//! not written into object XML: P4.22 leaves the `<GroupScriptStates>` block
//! out. The serialization is `XmlDocument.OuterXml`'s — no declaration,
//! attributes in insertion order, `<Tag />` for an empty element — and the
//! escaping and composite texts the pin's runtime produces are recorded by
//! `tools/xmlstate-oracle` in `fixtures/xmlstate/escape.txt`.
//!
//! **The frames are refused.** The pin restores them into its interpreter
//! (`MigrateIn` 1832-1848 rebuilds `stackFrames`); Ferroan runs the script on
//! `slua`, and restoring a Luau thread from a snapshot is a separate row
//! (P4.27a). A snapshot whose frame loop finds at least one frame is refused:
//! [`load_snapshot`] reports it under [`SNAPSHOT_FRAMES_ROUTE`] naming the
//! item, and the script is not reset and is not started empty — the pin's own
//! load-failure path resets the script to its default state
//! (`LoadInitialState`, `XMRInstCtor.cs` 377-391), and Ferroan does not do
//! that for a refused snapshot. The first frame ends the read: Ferroan does
//! not restore the frames, so it does not parse them, and bytes after the
//! first frame are neither read nor bounded. The row does not require the
//! snapshot to have been taken between events; a capture taken inside one
//! simply carries frames and is refused like any other.
//!
//! # Bounds
//!
//! Every count and length from outside is bounded before it is used, and each
//! bound reports through `ferroan_diag` with the id in `docs/LIMITS.md`:
//! [`STATE_DOC_BYTES`] on the document, [`STATE_QUEUE_EVENTS`] on the queue,
//! [`STATE_DETECT_RECORDS`] per detect array, [`STATE_EVENT_PARAMS`] per
//! event, [`STATE_PLUGIN_ENTRIES`] on the plugin list and [`STATE_VALUES`] on
//! the typed values one document parses. [`write_xml_state`] refuses the same
//! counts on its way in, so a document it writes is one [`parse`] reads, plus
//! [`STATE_LIST_DEPTH`] on one list's nesting — the depth the shared reader's
//! `llsd.xml-depth` leaves under the deepest fixed path a list can ride. The
//! blob's own bounds are the migration codec's (`yengine.migrate-bytes` and
//! the rest), and the base64 text is counted before it is decoded. XML
//! nesting is bounded by the shared reader (`llsd.xml-depth`).

use std::borrow::Cow;
use std::fmt;
use std::fmt::Write as _;
use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferroan_diag::{
    Kind, YENGINE_MIGRATE_BYTES, YENGINE_STATE_DETECTS, YENGINE_STATE_DOC_BYTES,
    YENGINE_STATE_LIST_DEPTH, YENGINE_STATE_PARAMS, YENGINE_STATE_PLUGINS, YENGINE_STATE_QUEUE,
    YENGINE_STATE_VALUES, log_boundary, push_log, refuse,
};
use ferroan_format::{self as format_crate, Value as FormatValue};
use ferroan_llsd::xml::{self, Element};
use uuid::Uuid;

use crate::codec::{MIGRATE_BYTES, MigrateArrays, MigrateReader, Slot, Value, element_code};
use crate::error::Failure;
use crate::object::Global;
use crate::slots::GlobalArray;
use crate::write::{ArrayData, Encode, MigrateWriter};

/// Bytes one state document may hold.
///
/// The pin caps no state document: `LoadInitialState` reads the whole `.state`
/// file (`XMRInstCtor.cs` 366-375). The largest snapshot the migration codec
/// accepts base64-encodes to 11,184,812 characters (8 MiB at four bytes per
/// three), and the wrapper adds the queue, the detect records, the plugins and
/// the attributes around it, so this bound sits above that total and refuses a
/// larger document before it is parsed.
pub const STATE_DOC_BYTES: u64 = 16_000_000;

/// Events one `<EventQueue>` may carry.
///
/// `RestoreEventQueue` (`XMRInstCtor.cs` 1238-1264) adds every `<Event>`
/// without a cap, and a restored queue is not the 64-event admission cap
/// (P4.2), so a cascade of crossings could in principle grow one. The bound
/// sits far above the live cap and above any queue a script can build while
/// running, and refuses the 1,025th event.
pub const STATE_QUEUE_EVENTS: u64 = 1_024;

/// Detect records one detect array may carry, the top-level `<DetectArray>`
/// and each event's own.
///
/// `RestoreDetectParams` (`XMRInstCtor.cs` 1271-1310) has no cap. A sensor
/// reports up to 32 objects by default (the shipped `SensorLimit`, PR #514),
/// a touch one and a land collision none, so the bound sits above the shipped
/// sensor cap with room for a configured one and refuses past it.
pub const STATE_DETECT_RECORDS: u64 = 256;

/// Parameters one queued `<Event>` may carry.
///
/// The largest LSL event signature takes a handful (an `http_response` five);
/// the bound refuses the 65th parameter of one event.
pub const STATE_EVENT_PARAMS: u64 = 64;

/// Entries one `<Plugins>` list may carry.
///
/// The plugin list is flat: a tag, a count and that many values per listener,
/// timer and sensor block (`AsyncCommandManager.GetSerializationData`,
/// `AsyncCommandManager.cs` 391-423). One listen serializes to seven values
/// (`ListenerInfo.GetSerializationData`, `WorldCommModule.cs` 1052-1066) and
/// the shipped cap is 65 listens per script (`script.listen-per-script`), so
/// a full listener block is 457 entries; the bound sits above that plus a
/// timer and a sensor block and refuses past it.
pub const STATE_PLUGIN_ENTRIES: u64 = 1_024;

/// Typed values one document may parse: queue parameters with their list
/// items, recursively, and the plugin entries.
///
/// The heap-reachable count, the same reasoning `yengine.migrate-items`
/// carries: the default `ScriptHeapSize` is 1024 KiB (`XMREngine.cs` 219) and
/// a list of shared strings costs 8 heap bytes per entry (`LSL_Types.cs` 825),
/// so about 131,072 entries fit; counting the list parameter itself, the
/// largest value count a running script's heap can have produced is about
/// 262,144 — the count the migration codec caps a blob at. A document that
/// carries more values than the heap could have produced is refused. The count
/// is reachable inside [`STATE_DOC_BYTES`]: every value is at least one
/// element and the smallest valid one (`<item type="i"/>`) is 16 bytes, so a
/// document at this cap is about 4.2 MB, well under the document cap.
pub const STATE_VALUES: u64 = 262_144;

/// The pin's `XMRInstance.migrationVersion` (`XMRInstMain.cs` 164).
///
/// The snapshot's first byte carries it. The pin's reader warns and parses
/// anyway when it differs (`MigrateInEventHandler`, `XMRInstCtor.cs`
/// 1379-1394: `m_StrictStateMigrationVersion` ships `false`, `XMREngine.cs` 95
/// and 216), and [`load_snapshot`] does the same: the byte rides on
/// [`HandlerState::migration_version`] and a mismatch warns under the item;
/// the parse itself decides whether the stream was readable.
pub const MIGRATION_VERSION: u8 = 12;

/// The marker `MigrateOut` writes before a pending new state code
/// (`XMRInstAbstract.cs` 1498-1501). An LSL function name cannot carry it —
/// the tokenizer admits no `*` in a name — so the marker is unambiguous in
/// the frame loop.
const NEW_STATE_CODE_MARKER: &str = "**newStateCode**";

/// The engine name the snapshot path requires
/// (`Yengine.ScriptEngineName`, checked at `XMRInstCtor.cs` 619-626).
const ENGINE_NAME: &str = "YEngine";

/// The route the frame refusal is reported under. It is not a catalog id, so
/// it has no `docs/LIMITS.md` row, the same as `script.yengine-only`.
pub const SNAPSHOT_FRAMES_ROUTE: &str = "script.snapshot-frames";

/// The route the bound hits and the migration version warning are reported
/// under.
const STATE_ROUTE: &str = "yengine.state";

/// What `LoadScriptState` could not read, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadFailure {
    /// The document is not a YEngine snapshot: no `<ScriptState>` element, or
    /// its `Engine` attribute is absent or another engine's. The `<Variables>`
    /// hypergrid form and a Phlox envelope land here; the caller routes them
    /// (P4.13a's reader and P4.15's refusal), and this row does not.
    NotSnapshot {
        /// Why the document is not this row's: what was looked for and found.
        reason: String,
    },
    /// Malformed XML, a bound hit, or a value the pin's reader rejects. The
    /// pin throws `ScriptStateLoadException` here and its caller resets the
    /// script (`LoadInitialState`, `XMRInstCtor.cs` 377-391); what Ferroan's
    /// load path does with a parse failure is the caller's decision.
    Malformed(Failure),
    /// The snapshot carries stack frames. [`load_snapshot`] reported it under
    /// [`SNAPSHOT_FRAMES_ROUTE`] naming the item: the script is not reset and
    /// is not started empty.
    Frames(FrameRefusal),
}

impl From<Failure> for LoadFailure {
    fn from(failure: Failure) -> Self {
        Self::Malformed(failure)
    }
}

/// A refused snapshot, as reported: the item it names and the line the report
/// carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameRefusal {
    /// The item the refused snapshot belongs to.
    pub item: Uuid,
    /// The route the report went out under, [`SNAPSHOT_FRAMES_ROUTE`].
    pub route: &'static str,
    /// The message `log_boundary` received.
    pub message: String,
}

/// The item's permissions the wrapper carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatePermissions {
    /// The `granter` attribute: the key that granted the permissions.
    pub granter: Uuid,
    /// The `mask` attribute: the granted permission bits.
    pub mask: i32,
}

/// One detect record: the ten fields `RestoreDetectParams`
/// (`XMRInstCtor.cs` 1271-1310) assigns from a `<DetectParams>` element, in
/// the element's own attribute order. This is the YEngine `DetectParams`
/// shape (`Helpers.cs` 95-134), not the Phlox `DetectVariables` one
/// ([`crate::detect`](crate::DetectRecord)): no touch face, ST, UV or touch
/// position, and a name, a rotation, a type and a velocity the Phlox record
/// does not carry.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectParam {
    /// The `key` attribute.
    pub key: Uuid,
    /// The `pos` attribute: the offset position (`OffsetPos`).
    pub offset_pos: [f64; 3],
    /// The `linkNum` attribute.
    pub link_num: i32,
    /// The `group` attribute.
    pub group: Uuid,
    /// The `name` attribute, verbatim.
    pub name: String,
    /// The `owner` attribute.
    pub owner: Uuid,
    /// The `position` attribute.
    pub position: [f64; 3],
    /// The `rotation` attribute.
    pub rotation: [f64; 4],
    /// The `type` attribute: the detect type bits.
    pub kind: i32,
    /// The `velocity` attribute.
    pub velocity: [f64; 3],
}

/// One value of a `<param>`, `<plugin>` or list `<item>` element, as
/// `ExtractXMLObjectValue` (`XMRInstCtor.cs` 1332-1364) resolves it.
///
/// The `type` attribute is a .NET type name: `list` builds a nested list,
/// `OpenMetaverse.UUID` parses (and a text that does not parse answers the
/// zero key), the six CLR primitives convert through `Convert.ChangeType`, and
/// the seven `LSL_Types` members build through their string constructors. A
/// type that resolves to nothing on the allow-list answers
/// [`ParamValue::Null`] — the pin returns `null` and the variable takes its
/// default. A text the allow-listed constructor rejects is not a null: the
/// primitive converts and the vector and rotation constructors throw, which
/// fails the whole document here (`LoadScriptState`'s catch), while inside a
/// detect record the same throw skips that one record.
#[derive(Clone, Debug, PartialEq)]
pub enum ParamValue {
    /// A type outside the allow-list, or one that resolves to nothing.
    Null,
    /// `LSLInteger` or `System.Int32`.
    Integer(i32),
    /// `LSLFloat` or `System.Double`.
    Float(f64),
    /// `System.Single`.
    Single(f32),
    /// `System.Int64`.
    Long(i64),
    /// `System.Boolean`.
    Bool(bool),
    /// `LSLString` or `System.String`.
    Text(String),
    /// `LSL_Types.Vector3`, through its span constructor.
    Vector([f64; 3]),
    /// `LSL_Types.Quaternion`, through its span constructor.
    Rotation([f64; 4]),
    /// `OpenMetaverse.UUID`; a text that does not parse is the zero key.
    Uuid(Uuid),
    /// `list`: the `<item>` children, each read the same way.
    List(Vec<ParamValue>),
}

/// One queued event: what `RestoreEventQueue` (`XMRInstCtor.cs` 1238-1264)
/// rebuilds from an `<Event>` element — the handler name, the parameters and
/// the detect records.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedEvent {
    /// The `Name` attribute; an event without one carries the empty name, as
    /// `GetAttribute` answers for a missing attribute.
    pub name: String,
    /// The `<param>` children, in the document's order.
    pub params: Vec<ParamValue>,
    /// The `<DetectParams>` children, in the document's order.
    pub detect: Vec<DetectParam>,
    /// The records this event's detect array dropped: a record whose attribute
    /// is missing, whose UUID or integer does not parse, or whose vector or
    /// rotation text reaches the constructors' unguarded range. The pin logs a
    /// warning per record and skips it (`XMRInstCtor.cs` 1302-1306); the count
    /// is Ferroan's readout of the same skip.
    pub detect_skipped: u64,
}

/// The parsed `<ScriptState>` wrapper, every child `LoadScriptState` reads.
#[derive(Clone, Debug, PartialEq)]
pub struct StateDocument {
    /// The `Asset` attribute; empty when absent, as `GetAttribute` answers.
    /// `LoadScriptState` compares it with the item's asset and throws on a
    /// mismatch (`XMRInstCtor.cs` 633-637); the comparison is the load path's
    /// (P4.24e), and this row carries the attribute.
    pub asset: String,
    /// The `SourceHash` attribute; empty when absent. `LoadScriptState`
    /// compares it with the compiled object's `sourceHash` and throws on a
    /// mismatch (`XMRInstCtor.cs` 640-643); as with the asset, the comparison
    /// is the load path's.
    pub source_hash: String,
    /// The `StateSchemaVersion` attribute; empty when absent. The pin warns on
    /// a mismatch and on a malformed value and reads on
    /// (`ValidateStateMetadata`, `XMRInstCtor.cs` 754-770).
    pub state_schema_version: String,
    /// The `MigrationVersion` attribute; empty when absent, warned like the
    /// schema version.
    pub migration_version: String,
    /// The `GlobalsSignature` attribute; empty when absent, warned like the
    /// schema version.
    pub globals_signature: String,
    /// The `ApiFingerprint` attribute; empty when absent, warned like the
    /// schema version.
    pub api_fingerprint: String,
    /// The `<Snapshot>` element's text, base64-decoded with
    /// `Convert.FromBase64String` semantics: the `MigrateOutEventHandler`
    /// stream, ready for [`decode`].
    pub snapshot: Vec<u8>,
    /// The `<Running>` element: whether the script accepts new events.
    /// `LoadScriptState` reads it with `bool.Parse` and ands it into the
    /// instance's flag (`XMRInstCtor.cs` 646-650).
    pub running: bool,
    /// The `<DoGblInit>` element: whether `default:state_entry()` initializes
    /// the globals.
    pub do_gbl_init: bool,
    /// The `<scrpTime>` element, when present and a `Double.TryParse` accepts
    /// it; a malformed text is ignored, as the pin's guarded parse does
    /// (`XMRInstCtor.cs` 654-658).
    pub scrp_time: Option<f64>,
    /// The `<mEvtDly>` element, when present; a malformed text fails the load,
    /// as `Double.Parse` does (`XMRInstCtor.cs` 662-664).
    pub min_event_delay: Option<f64>,
    /// The `<Permissions>` element: the grant the item carries.
    pub permissions: StatePermissions,
    /// The top-level `<DetectArray>`: the records the currently active event
    /// carries, when the capture had one (`XMRInstCapture.cs` 139-147).
    pub detect: Vec<DetectParam>,
    /// The records the top-level detect array dropped, as
    /// [`QueuedEvent::detect_skipped`].
    pub detect_skipped: u64,
    /// The `<EventQueue>` events, in the document's order.
    pub queue: Vec<QueuedEvent>,
    /// The `<Plugins>` entries, in the document's order: the flat
    /// tag/count/values list `CreateFromData` consumes
    /// (`AsyncCommandManager.cs` 425-461). This row carries them; re-arming
    /// the listeners, the timer and the sensor they name is the engine's.
    pub plugins: Vec<ParamValue>,
    /// The `<ExperienceKey>` element, when present.
    pub experience_key: Option<Uuid>,
    /// The `<LHeapUse>` element, when present: the local heap the capture
    /// reported in use.
    pub local_heap_use: Option<i32>,
}

/// The decoded snapshot blob: one `MigrateOutEventHandler` stream without its
/// frames.
pub struct HandlerState {
    /// The stream's first byte: the writer's `migrationVersion`.
    pub migration_version: u8,
    /// `doGblInit`, the boolean `MigrateOut` writes after `ehArgs`.
    pub do_gbl_init: bool,
    /// `stateCode`: the running state's index. The name is the compiled
    /// object's, which the caller holds (P4.24e compares it).
    pub state_code: i32,
    /// `eventCode`: the event being processed, `ScriptEventCode.None`
    /// (`-1`, `MMRScriptEventCode.cs` 46) between events.
    pub event_code: i32,
    /// The pending new state code, when the stream carried the
    /// `**newStateCode**` marker.
    pub new_state_code: Option<i32>,
    graph: MigrateArrays,
    eh_args: Slot,
}

impl fmt::Debug for HandlerState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HandlerState")
            .field("migration_version", &self.migration_version)
            .field("do_gbl_init", &self.do_gbl_init)
            .field("state_code", &self.state_code)
            .field("event_code", &self.event_code)
            .field("new_state_code", &self.new_state_code)
            .field("eh_args", &self.eh_args())
            .finish_non_exhaustive()
    }
}

impl HandlerState {
    /// `ehArgs`: the value `SendObjValue` wrote first — the arguments of the
    /// event being processed, or null between events. The value resolves
    /// against the same graph as the arrays, because the whole stream shares
    /// one reference table.
    #[must_use]
    pub fn eh_args(&self) -> Value<'_> {
        self.graph.value_of(&self.eh_args)
    }

    /// The eleven global arrays, as [`MigrateReader::read_arrays`] left them.
    #[must_use]
    pub fn arrays(&self) -> &MigrateArrays {
        &self.graph
    }
}

/// A wrapper and its decoded snapshot: what [`load_snapshot`] hands back when
/// the document is a YEngine snapshot without stack frames.
#[derive(Debug)]
pub struct LoadedState {
    /// The parsed wrapper.
    pub document: StateDocument,
    /// The decoded blob.
    pub handler: HandlerState,
}

/// Why [`decode`] refused a blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeFailure {
    /// The frame loop found at least one stack frame. Ferroan refuses the
    /// snapshot instead of restoring the frames (P4.27a is that row), and the
    /// bytes after the first frame are not read.
    Frames,
    /// The bytes are not the stream, or a bound tripped: the migration
    /// codec's own [`Failure`].
    Failure(Failure),
}

impl From<Failure> for DecodeFailure {
    fn from(failure: Failure) -> Self {
        Self::Failure(failure)
    }
}

/// Read one YEngine snapshot document for `item`: parse the wrapper, decode
/// the blob, and refuse a snapshot that carries stack frames.
///
/// The frame refusal is reported under [`SNAPSHOT_FRAMES_ROUTE`] naming the
/// item, the way a YEngine-only compile refusal is reported under
/// `script.yengine-only`: the script is not reset and is not started empty.
/// The pin's load-failure path resets the script to its default state
/// (`LoadInitialState`, `XMRInstCtor.cs` 377-391); Ferroan does not, for a
/// refused snapshot. A migration version other than [`MIGRATION_VERSION`]
/// warns under the item and reads on, as the pin's non-strict reader does.
///
/// # Errors
///
/// Returns [`LoadFailure::NotSnapshot`] when the document carries no
/// `<ScriptState>` element or its `Engine` attribute is not `YEngine`,
/// [`LoadFailure::Malformed`] when the document or blob cannot be read, and
/// [`LoadFailure::Frames`] — already reported — when the snapshot carries
/// stack frames.
pub fn load_snapshot(item: Uuid, document: &[u8]) -> Result<LoadedState, LoadFailure> {
    let parsed = match parse(document) {
        Ok(parsed) => parsed,
        Err(Failure::Object(reason)) if is_not_snapshot(&reason) => {
            return Err(LoadFailure::NotSnapshot { reason });
        }
        Err(other) => return Err(LoadFailure::Malformed(other)),
    };
    match decode(&parsed.snapshot) {
        Ok(handler) => {
            if handler.migration_version != MIGRATION_VERSION {
                push_log(
                    "warn",
                    "ferroan::script",
                    &format!(
                        "state snapshot migration version mismatch for item={item}: incoming={}, current={MIGRATION_VERSION}; attempting best-effort restore",
                        handler.migration_version
                    ),
                );
            }
            Ok(LoadedState {
                document: parsed,
                handler,
            })
        }
        Err(DecodeFailure::Frames) => Err(refuse_frames(item)),
        Err(DecodeFailure::Failure(failure)) => Err(LoadFailure::Malformed(failure)),
    }
}

/// The two `parse` failures that mean "not this row's document": the missing
/// `<ScriptState>` tag and the wrong `Engine` attribute. They carry fixed
/// texts, so the match is exact and nothing else lands in
/// [`LoadFailure::NotSnapshot`].
fn is_not_snapshot(reason: &str) -> bool {
    reason == "no <ScriptState> tag" || reason.starts_with("<ScriptState> Engine is ")
}

/// Report the frame refusal for `item` and return it. The report is one line
/// naming the item, the way [`crate::routing::refuse_yengine_only`] reports a
/// YEngine-only compile refusal.
fn refuse_frames(item: Uuid) -> LoadFailure {
    let message = format!(
        "item={item} reason=stack-frames: the YEngine snapshot carries stack frames and Ferroan does not restore them; the script is not reset and is not started empty"
    );
    log_boundary(SNAPSHOT_FRAMES_ROUTE, &message);
    LoadFailure::Frames(FrameRefusal {
        item,
        route: SNAPSHOT_FRAMES_ROUTE,
        message,
    })
}

/// Parse the `<ScriptState>` wrapper, without decoding the blob.
///
/// The document may be the `.state` file (root `<ScriptState>`), the full
/// `GetXMLState` output or an OAR block wrapping it; the first `<ScriptState>`
/// element in document order is the wrapper. The `Engine` attribute must be
/// `YEngine`.
///
/// # Errors
///
/// Returns [`Failure::Limit`] when a bound trips, [`Failure::Invalid`] or
/// [`Failure::Object`] when the document is malformed or carries a value the
/// pin's reader rejects. A document that is not a YEngine snapshot is reported
/// here as [`Failure::Object`]; [`load_snapshot`] turns it into
/// [`LoadFailure::NotSnapshot`], because a parse of the wrong document has no
/// [`StateDocument`] to return.
pub fn parse(document: &[u8]) -> Result<StateDocument, Failure> {
    let len = u64::try_from(document.len()).unwrap_or(u64::MAX);
    if len > STATE_DOC_BYTES {
        refuse(
            YENGINE_STATE_DOC_BYTES,
            Kind::Hard,
            STATE_DOC_BYTES,
            len,
            STATE_ROUTE,
        );
        return Err(Failure::Limit {
            id: YENGINE_STATE_DOC_BYTES,
        });
    }
    let root =
        xml::parse_document(document).map_err(|error| Failure::Object(format!("xml: {error}")))?;
    let Some(wrapper) = find_script_state(&root) else {
        return Err(Failure::Object("no <ScriptState> tag".to_string()));
    };
    let engine = wrapper.attr("Engine").unwrap_or("");
    if engine != ENGINE_NAME {
        return Err(Failure::Object(format!(
            "<ScriptState> Engine is {engine:?}, not {ENGINE_NAME:?}"
        )));
    }
    // The children are read in the pin's order (`LoadScriptState`,
    // `XMRInstCtor.cs` 646-716): Running, DoGblInit, scrpTime, mEvtDly,
    // DetectArray, EventQueue, Plugins, Snapshot, ExperienceKey, LHeapUse
    // and Permissions last. When a document carries two faults, the one the
    // pin would have hit first is the one reported here.
    let mut values = ValueBudget::new();
    let running = parse_flag(required(wrapper, "Running")?, "Running")?;
    let do_gbl_init = parse_flag(required(wrapper, "DoGblInit")?, "DoGblInit")?;
    let scrp_time = scrp_time(wrapper);
    let min_event_delay = min_event_delay(wrapper)?;
    let (detect, detect_skipped) = detect_array(wrapper)?;
    let queue = event_queue(wrapper, &mut values)?;
    let plugins = plugins(wrapper, &mut values)?;
    let snapshot = decode_base64(wrapper)?;
    let experience_key = experience_key(wrapper)?;
    let local_heap_use = local_heap_use(wrapper)?;
    let permissions = permissions(wrapper)?;
    Ok(StateDocument {
        asset: attr(wrapper, "Asset"),
        source_hash: attr(wrapper, "SourceHash"),
        state_schema_version: attr(wrapper, "StateSchemaVersion"),
        migration_version: attr(wrapper, "MigrationVersion"),
        globals_signature: attr(wrapper, "GlobalsSignature"),
        api_fingerprint: attr(wrapper, "ApiFingerprint"),
        snapshot,
        running,
        do_gbl_init,
        scrp_time,
        min_event_delay,
        permissions,
        detect,
        detect_skipped,
        queue,
        plugins,
        experience_key,
        local_heap_use,
    })
}

/// The counter [`STATE_VALUES`] charges: every typed value the document parses
/// — queue parameters with their list items, recursively, and the plugin
/// entries. Detect records are not typed values and are bounded by
/// [`STATE_DETECT_RECORDS`] instead.
struct ValueBudget {
    count: u64,
}

impl ValueBudget {
    fn new() -> Self {
        Self { count: 0 }
    }

    fn charge(&mut self) -> Result<(), Failure> {
        self.count = self.count.saturating_add(1);
        if self.count > STATE_VALUES {
            refuse(
                YENGINE_STATE_VALUES,
                Kind::Hard,
                STATE_VALUES,
                self.count,
                STATE_ROUTE,
            );
            return Err(Failure::Limit {
                id: YENGINE_STATE_VALUES,
            });
        }
        Ok(())
    }
}

/// The first `<ScriptState>` element in document order: the root itself, or
/// the first one below it, the way `GetElementsByTagName` walks
/// (`XMRInstCtor.cs` 802-804).
fn find_script_state(root: &Element) -> Option<&Element> {
    if root.name == "ScriptState" {
        return Some(root);
    }
    for child in root.elements() {
        if let Some(found) = find_script_state(child) {
            return Some(found);
        }
    }
    None
}

/// `XmlElement.GetAttribute`: the attribute's value, empty when absent.
fn attr(element: &Element, name: &str) -> String {
    element.attr(name).unwrap_or("").to_owned()
}

/// The element `LoadScriptState` requires; a missing one is the pin's
/// `NullReferenceException` on `.InnerText`, which its catch turns into the
/// parse failure.
fn required<'a>(wrapper: &'a Element, name: &str) -> Result<&'a Element, Failure> {
    wrapper
        .child(name)
        .ok_or_else(|| Failure::Object(format!("<ScriptState> missing <{name}> node")))
}

/// `bool.Parse`: `true` or `false`, in any case, and nothing else. The pin's
/// `bool.Parse` trims the Unicode white set — measured on .NET 10 at the pin
/// and recorded in `fixtures/experience/whitespace.json`, the set Rust's
/// `trim` carries — plus runs of NULs on both ends, repeated and
/// interleaved (the round-6 probe: a NUL-padded `True` reads, an interior
/// NUL throws), so the element's text trims here as it does there.
fn parse_flag(element: &Element, what: &str) -> Result<bool, Failure> {
    match element
        .text()
        .trim_matches(|c: char| c.is_whitespace() || c == char::from(0u8))
        .to_ascii_lowercase()
        .as_str()
    {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Failure::Object(format!("{what} is not a boolean"))),
    }
}

/// The `<Snapshot>` element's base64 text, decoded. The decoded length is
/// counted before the bytes are allocated, at the migration codec's own cap:
/// a blob larger than [`MIGRATE_BYTES`] cannot be read, so its base64 is
/// refused here rather than decoded to be refused.
fn decode_base64(wrapper: &Element) -> Result<Vec<u8>, Failure> {
    let snapshot = required(wrapper, "Snapshot")?;
    let text = snapshot.text();
    let decoded = ferroan_llsd::base64_decoded_len(&text);
    let decoded_u64 = u64::try_from(decoded).unwrap_or(u64::MAX);
    if decoded_u64 > MIGRATE_BYTES {
        refuse(
            YENGINE_MIGRATE_BYTES,
            Kind::Hard,
            MIGRATE_BYTES,
            decoded_u64,
            STATE_ROUTE,
        );
        return Err(Failure::Limit {
            id: YENGINE_MIGRATE_BYTES,
        });
    }
    ferroan_llsd::from_base64(&text)
        .ok_or_else(|| Failure::Object("Snapshot is not base64".to_string()))
}

/// `<scrpTime>`: the pin's guarded `Double.TryParse`
/// (`XMRInstCtor.cs` 654-658) — absent or malformed is ignored, not an error.
/// The overload is the default-style one (`NumberStyles.Float |
/// NumberStyles.AllowThousands`), so the text goes through the same
/// thousands-aware rule as the parameter path's [`parse_float_kind`].
fn scrp_time(wrapper: &Element) -> Option<f64> {
    wrapper
        .child("scrpTime")
        .and_then(|element| parse_float_kind(&element.text(), "scrpTime").ok())
}

/// `<mEvtDly>`: the pin's `Double.Parse`
/// (`XMRInstCtor.cs` 662-664) — present and malformed fails the load. Like
/// [`scrp_time`], the default-style overload reads group separators, so the
/// text goes through [`parse_float_kind`] too.
fn min_event_delay(wrapper: &Element) -> Result<Option<f64>, Failure> {
    let Some(element) = wrapper.child("mEvtDly") else {
        return Ok(None);
    };
    parse_float_kind(&element.text(), "mEvtDly").map(Some)
}

/// `<Permissions>`: required, and both attributes parse or the load fails. The
/// pin reads `granter` with `new UUID` and `mask` with `Convert.ToInt32`
/// (`XMRInstCtor.cs` 708-715); a missing attribute is the empty text, which
/// both reject.
fn permissions(wrapper: &Element) -> Result<StatePermissions, Failure> {
    let element = required(wrapper, "Permissions")?;
    let granter = parse_uuid_field(element.attr("granter").unwrap_or(""), "granter")?;
    let mask = parse_int32(element.attr("mask").unwrap_or(""), "mask")?;
    Ok(StatePermissions { granter, mask })
}

/// `<ExperienceKey>`: the pin's `UUID.Parse`
/// (`XMRInstCtor.cs` 697-699) — malformed fails the load. The text reaches
/// the parser untouched: the pin skips leading U+0020 only, so a leading tab
/// throws where a Rust `trim` would not.
fn experience_key(wrapper: &Element) -> Result<Option<Uuid>, Failure> {
    let Some(element) = wrapper.child("ExperienceKey") else {
        return Ok(None);
    };
    parse_uuid_field(&element.text(), "ExperienceKey").map(Some)
}

/// `<LHeapUse>`: the pin's `int.Parse` (`XMRInstCtor.cs` 701-703) — malformed
/// fails the load. The text reaches the parser untouched: the pin's numeric
/// parse drops a trailing run of NULs and trims U+0009 through U+000D and
/// space only (measured on .NET 10; the round-6 probe records the NULs), the
/// rule [`parse_int32`] applies; a Rust `trim` would admit more.
fn local_heap_use(wrapper: &Element) -> Result<Option<i32>, Failure> {
    let Some(element) = wrapper.child("LHeapUse") else {
        return Ok(None);
    };
    parse_int32(&element.text(), "LHeapUse").map(Some)
}

/// `new UUID(text)` (the granter attribute, `XMRInstCtor.cs` 714) and
/// `UUID.Parse(text)` (`<ExperienceKey>`, 697-699): the pin's constructor and
/// static Parse skip leading U+0020 only, read the first 36 or 32 characters
/// and ignore everything after them (`UUID.cs` 92-118 and 642-666 at the
/// pinned `a3596616`); a text the scan refuses throws `FormatException` and
/// fails the load.
fn parse_uuid_field(text: &str, what: &str) -> Result<Uuid, Failure> {
    ferroan_llsd::parse_uuid_lenient_str(text)
        .ok_or_else(|| Failure::Object(format!("{what} is not a UUID")))
}

/// `Int32.Parse(text)` with the default `NumberStyles.Integer`: a trailing
/// run of NULs dropped first (the runtime parser's, as the round-6 probe
/// records — `42` with a trailing NUL reads 42 while NUL-then-white, a
/// leading NUL and an interior one throw), then surrounding numeric white,
/// an optional sign and digits, and nothing else; overflow and anything else
/// throw. [`parse_i64`] drops the NULs the same way.
fn parse_int32(text: &str, what: &str) -> Result<i32, Failure> {
    let trimmed = trim_number_white(text.trim_end_matches(char::from(0u8)));
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Failure::Object(format!("{what} is not an integer")));
    }
    let parsed: i64 = digits
        .parse()
        .map_err(|_| Failure::Object(format!("{what} is out of range")))?;
    let value = if negative { -parsed } else { parsed };
    i32::try_from(value).map_err(|_| Failure::Object(format!("{what} is out of range")))
}

/// The characters `NumberStyles` allows around a number: U+0009 through U+000D
/// and space, both ends.
fn trim_number_white(text: &str) -> &str {
    text.trim_matches(|c: char| matches!(c, '\t'..='\r' | ' '))
}

/// The top-level `<DetectArray>`: optional, and each record the pin's
/// per-record catch keeps or skips.
fn detect_array(wrapper: &Element) -> Result<(Vec<DetectParam>, u64), Failure> {
    let Some(element) = wrapper.child("DetectArray") else {
        return Ok((Vec::new(), 0));
    };
    detect_records(element)
}

/// `<EventQueue>`: optional; each `<Event>` child, in order.
fn event_queue(wrapper: &Element, values: &mut ValueBudget) -> Result<Vec<QueuedEvent>, Failure> {
    let Some(element) = wrapper.child("EventQueue") else {
        return Ok(Vec::new());
    };
    let mut queue = Vec::new();
    let mut events = 0u64;
    for event in element.elements().filter(|el| el.name == "Event") {
        events = events.saturating_add(1);
        if events > STATE_QUEUE_EVENTS {
            refuse(
                YENGINE_STATE_QUEUE,
                Kind::Hard,
                STATE_QUEUE_EVENTS,
                events,
                STATE_ROUTE,
            );
            return Err(Failure::Limit {
                id: YENGINE_STATE_QUEUE,
            });
        }
        queue.push(queued_event(event, values)?);
    }
    Ok(queue)
}

/// One `<Event>`: the name, the `<param>` children and the `<DetectParams>`
/// children (`RestoreEventQueue`, `XMRInstCtor.cs` 1238-1264).
fn queued_event(event: &Element, values: &mut ValueBudget) -> Result<QueuedEvent, Failure> {
    let mut params = Vec::new();
    for param in event.elements().filter(|el| el.name == "param") {
        if params.len() as u64 >= STATE_EVENT_PARAMS {
            refuse(
                YENGINE_STATE_PARAMS,
                Kind::Hard,
                STATE_EVENT_PARAMS,
                params.len() as u64 + 1,
                STATE_ROUTE,
            );
            return Err(Failure::Limit {
                id: YENGINE_STATE_PARAMS,
            });
        }
        params.push(typed_value(param, values)?);
    }
    let (detect, detect_skipped) = detect_records(event)?;
    Ok(QueuedEvent {
        name: event.attr("Name").unwrap_or("").to_owned(),
        params,
        detect,
        detect_skipped,
    })
}

/// `<Plugins>`: required, and each `<plugin>` child one typed value
/// (`ExtractXMLObjectArray(pluginN, "plugin")`, `XMRInstCtor.cs` 676-684).
fn plugins(wrapper: &Element, values: &mut ValueBudget) -> Result<Vec<ParamValue>, Failure> {
    let element = required(wrapper, "Plugins")?;
    let mut plugins = Vec::new();
    for plugin in element.elements().filter(|el| el.name == "plugin") {
        if plugins.len() as u64 >= STATE_PLUGIN_ENTRIES {
            refuse(
                YENGINE_STATE_PLUGINS,
                Kind::Hard,
                STATE_PLUGIN_ENTRIES,
                plugins.len() as u64 + 1,
                STATE_ROUTE,
            );
            return Err(Failure::Limit {
                id: YENGINE_STATE_PLUGINS,
            });
        }
        plugins.push(typed_value(plugin, values)?);
    }
    Ok(plugins)
}

/// The `<DetectParams>` children of one array element, each kept or skipped as
/// `RestoreDetectParams` keeps or skips (`XMRInstCtor.cs` 1271-1310). The
/// bound counts the children the document carries, skipped ones included: a
/// document cannot pay for a skipped record's parse by carrying a thousand of
/// them.
fn detect_records(array: &Element) -> Result<(Vec<DetectParam>, u64), Failure> {
    let mut records = Vec::new();
    let mut skipped = 0u64;
    let mut seen = 0u64;
    for element in array.elements().filter(|el| el.name == "DetectParams") {
        seen = seen.saturating_add(1);
        if seen > STATE_DETECT_RECORDS {
            refuse(
                YENGINE_STATE_DETECTS,
                Kind::Hard,
                STATE_DETECT_RECORDS,
                seen,
                STATE_ROUTE,
            );
            return Err(Failure::Limit {
                id: YENGINE_STATE_DETECTS,
            });
        }
        match detect_record(element) {
            Ok(record) => records.push(record),
            // The pin's per-record catch: a missing attribute, a UUID or
            // integer that does not parse, or a vector or rotation text that
            // reaches the unguarded range costs the record, and the run goes
            // on with the next one.
            Err(()) => skipped = skipped.saturating_add(1),
        }
    }
    Ok((records, skipped))
}

/// One `<DetectParams>` record, or `Err(())` where the pin's record throws and
/// its catch skips it.
fn detect_record(element: &Element) -> Result<DetectParam, ()> {
    // The pin reads the attributes in a fixed order and each missing one
    // throws on the null `XmlNode`; every failure skips the record, so the
    // order is not observable. What is observable is the set: all ten must be
    // present and parse.
    let key = parse_uuid_lenient(required_attr(element, "key")?)?;
    let offset_pos = vector3_lenient(required_attr(element, "pos")?)?;
    let link_num = parse_int32_lenient(required_attr(element, "linkNum")?)?;
    let group = parse_uuid_lenient(required_attr(element, "group")?)?;
    let name = required_attr(element, "name")?.to_owned();
    let owner = parse_uuid_lenient(required_attr(element, "owner")?)?;
    let position = vector3_lenient(required_attr(element, "position")?)?;
    let rotation = quaternion_lenient(required_attr(element, "rotation")?)?;
    let kind = parse_int32_lenient(required_attr(element, "type")?)?;
    let velocity = vector3_lenient(required_attr(element, "velocity")?)?;
    Ok(DetectParam {
        key,
        offset_pos,
        link_num,
        group,
        name,
        owner,
        position,
        rotation,
        kind,
        velocity,
    })
}

/// `GetNamedItem(name).Value`: the attribute's raw value, or the null the pin
/// throws on.
fn required_attr<'a>(element: &'a Element, name: &str) -> Result<&'a str, ()> {
    element.attr(name).ok_or(())
}

/// `new UUID(text)` inside a detect record: a throw skips the record. The
/// constructor skips leading U+0020 only and ignores everything after the
/// first 36 or 32 characters (`UUID.cs` 92-118 at the pinned `a3596616`),
/// which [`ferroan_llsd::parse_uuid_lenient_str`] is.
fn parse_uuid_lenient(text: &str) -> Result<Uuid, ()> {
    ferroan_llsd::parse_uuid_lenient_str(text).ok_or(())
}

/// `Int32.Parse` inside a detect record: a throw skips the record.
fn parse_int32_lenient(text: &str) -> Result<i32, ()> {
    parse_int32(text, "detect").map_err(|_| ())
}

/// `new LSL_Types.Vector3(text)` inside a detect record: the span constructor
/// answers zeros for malformed text and throws only at the unguarded range,
/// which skips the record.
fn vector3_lenient(text: &str) -> Result<[f64; 3], ()> {
    vector3_from_text(text).map_err(|_| ())
}

/// `new LSL_Types.Quaternion(text)` inside a detect record, as
/// [`vector3_lenient`].
fn quaternion_lenient(text: &str) -> Result<[f64; 4], ()> {
    quaternion_from_text(text).map_err(|_| ())
}

/// `ExtractXMLObjectArray`: every `<tag>` child, each one typed value.
fn typed_value(element: &Element, values: &mut ValueBudget) -> Result<ParamValue, Failure> {
    values.charge()?;
    typed_value_body(element, values)
}

/// `ExtractXMLObjectValue` (`XMRInstCtor.cs` 1332-1364): the `type` attribute
/// decides. A missing one is the pin's null `XmlNode` dereference, which fails
/// the whole document.
fn typed_value_body(element: &Element, values: &mut ValueBudget) -> Result<ParamValue, Failure> {
    let Some(kind) = element.attr("type") else {
        return Err(Failure::Object(
            "a <param>, <plugin> or <item> element without a type attribute".to_string(),
        ));
    };
    let text = element.text();
    if kind == "list" {
        let mut items = Vec::new();
        for item in element.elements().filter(|el| el.name == "item") {
            values.charge()?;
            items.push(typed_value_body(item, values)?);
        }
        return Ok(ParamValue::List(items));
    }
    if kind == "OpenMetaverse.UUID" {
        // `UUID.TryParse(item.InnerText, out val)` with `val` pre-set to the
        // zero key: a text that does not parse answers the zero key, not a
        // null and not a failure. The text reaches the scan untouched — the
        // pin skips leading U+0020 only and requires spaces after the body.
        return Ok(ParamValue::Uuid(
            ferroan_llsd::parse_uuid_str(&text).unwrap_or_else(Uuid::nil),
        ));
    }
    // The allow-list (`IsAllowedXStateType`, `XMRInstCtor.cs` 1179-1186), in
    // the two resolutions `ReadXTypedValue` tries: the bare name first, then
    // the name qualified with the shared assembly.
    match kind {
        "System.Int32" => parse_int32(&text, "param").map(ParamValue::Integer),
        "System.Int64" => parse_i64(&text, "param").map(ParamValue::Long),
        "System.Double" => parse_float_kind(&text, "param").map(ParamValue::Float),
        "System.Single" => parse_single_kind(&text, "param").map(ParamValue::Single),
        "System.String" => Ok(ParamValue::Text(text)),
        "System.Boolean" => parse_bool(&text).map(ParamValue::Bool),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger" => {
            Ok(ParamValue::Integer(lsl_integer(&text)))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat" => {
            Ok(ParamValue::Float(lsl_float(&text)))
        }
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString" => Ok(ParamValue::Text(text)),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3" => vector3_from_text(&text)
            .map(ParamValue::Vector)
            .map_err(|()| {
                Failure::Object("a Vector3 parameter whose text ends in its separator".to_string())
            }),
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion" => quaternion_from_text(&text)
            .map(ParamValue::Rotation)
            .map_err(|()| {
                Failure::Object(
                    "a Quaternion parameter whose text ends in its separator".to_string(),
                )
            }),
        // `LSL_Types+list` resolves and is on the allow-list, but `list` has
        // no string constructor (`LSL_Types.cs` 799 is the only one), so
        // `Activator.CreateInstance` throws `MissingMethodException` and the
        // whole document fails, as the pin's does.
        "OpenSim.Region.ScriptEngine.Shared.LSL_Types+list" => Err(Failure::Object(
            "a list parameter under its qualified type name has no string constructor".to_string(),
        )),
        // Outside the allow-list, or resolving to nothing: the pin returns
        // null and the variable takes its default.
        _ => Ok(ParamValue::Null),
    }
}

/// `bool.Parse`, as `Convert.ChangeType` reaches it for `System.Boolean`
/// (`XMRInstCtor.cs` 1332-1364): the two words, in any case, on the text
/// trimmed of the Unicode white set and of NULs on both ends, repeated and
/// mixed — the measured set (`fixtures/experience/whitespace.json` for the
/// white characters, the round-6 probe for the NULs: a NUL-padded word
/// reads on either end in any count, an interior NUL throws).
fn parse_bool(text: &str) -> Result<bool, Failure> {
    match text
        .trim_matches(|c: char| c.is_whitespace() || c == char::from(0u8))
        .to_ascii_lowercase()
        .as_str()
    {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(Failure::Object(
            "a parameter that is not a boolean".to_string(),
        )),
    }
}

/// `Int64.Parse` with `NumberStyles.Integer`, as `Convert.ChangeType` reaches
/// it for `System.Int64`: the same trailing-NUL drop and digit rule
/// [`parse_int32`] applies. The digits parse one width wider: the minimum's
/// digits are one past the maximum's, and `Int64.Parse` reads the minimum as
/// the minimum (the writer's round trip found the narrow parse refusing
/// `-9223372036854775808`; docs/found/Q283.md records it).
fn parse_i64(text: &str, what: &str) -> Result<i64, Failure> {
    let trimmed = trim_number_white(text.trim_end_matches(char::from(0u8)));
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Failure::Object(format!("{what} is not an integer")));
    }
    let parsed: i128 = digits
        .parse()
        .map_err(|_| Failure::Object(format!("{what} is out of range")))?;
    let value = if negative { -parsed } else { parsed };
    i64::try_from(value).map_err(|_| Failure::Object(format!("{what} is out of range")))
}

/// `Double.Parse` / `Double.TryParse` with their default styles, as
/// `Convert.ChangeType` reaches them for `System.Double`
/// (`XMRInstCtor.cs` 1332-1364) and as the guarded `scrpTime` and the
/// strict `mEvtDly` call them (`XMRInstCtor.cs` 654-664):
/// [`runtime_double`]'s rule.
fn parse_float_kind(text: &str, what: &str) -> Result<f64, Failure> {
    runtime_double(text).ok_or_else(|| Failure::Object(format!("{what} is not a number")))
}

/// `Convert.ChangeType(text, typeof(float))` for `System.Single`
/// (`XMRInstCtor.cs` 1332-1364): [`runtime_single`]'s rule.
fn parse_single_kind(text: &str, what: &str) -> Result<f32, Failure> {
    runtime_single(text).ok_or_else(|| Failure::Object(format!("{what} is not a number")))
}

/// The runtime's numeric body for the float conversions, as they all reach
/// it — `Convert.ChangeType`, `Convert.ToSingle`/`ToDouble` and
/// `Double.Parse`/`TryParse` share the parser (the round-6 probe, runtime
/// 10.0.14 under the culture the pin fixes, recorded 2026-12-14): a
/// trailing run of NULs dropped first, then the numeric white set, then the
/// en-US group rule, then the ASCII keyword family refused before Rust's
/// parser sees it. The shape is `ferroan-scene`'s measured `to_single` (the
/// Q73 probe), which this round's probe re-confirms at both float widths.
/// The integer paths drop the same trailing NUL run — [`parse_int32`] and
/// [`parse_i64`] — and keep the `NumberStyles.Integer` digit rule.
fn runtime_numeric_body(text: &str) -> Option<String> {
    let trimmed = trim_number_white(text.trim_end_matches(char::from(0u8)));
    if trimmed.is_empty() {
        return None;
    }
    let plain = strip_en_us_groups(trimmed)?;
    if is_refused_keyword(&plain) {
        return None;
    }
    Some(plain)
}

/// The en-US group rule, stripped the way the runtime's parser strips it:
/// a comma is a group separator only in the integer portion and only after
/// a digit. Later groups may be empty or any width, and a trailing comma is
/// kept; a leading comma, or a comma in the fraction or the exponent, fails
/// (the probe: `1,000`, `1,,024`, `1024,`, `1,000.5` and `12,345.678e1`
/// read; `1.2,3` and `1e1,2` throw).
fn strip_en_us_groups(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut out = String::with_capacity(text.len());
    if bytes[0] == b'+' || bytes[0] == b'-' {
        out.push(bytes[0] as char);
        index = 1;
    }
    let mut seen_digit = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            seen_digit = true;
            out.push(byte as char);
            index += 1;
            continue;
        }
        if byte == b',' {
            if !seen_digit {
                return None;
            }
            index += 1;
            continue;
        }
        break;
    }
    if index < bytes.len() {
        let rest = &text[index..];
        if rest.as_bytes().contains(&b',') {
            return None;
        }
        out.push_str(rest);
    }
    if out.is_empty() || out == "+" || out == "-" {
        return None;
    }
    Some(out)
}

/// `[+-]?(inf|infinity|nan)` in any case: the ASCII keyword family the
/// runtime refuses under the reference culture and Rust's parser accepts,
/// so the numeric path refuses it before parsing. The words the runtime
/// does read as special values — the `nan` word and the culture's infinity
/// symbol — are [`special_word`]'s, not this family's: a NUL-padded or
/// otherwise malformed spelling never reaches them.
fn is_refused_keyword(text: &str) -> bool {
    let bare = match text.as_bytes().first() {
        Some(b'+') | Some(b'-') => &text[1..],
        _ => text,
    };
    bare.eq_ignore_ascii_case("inf")
        || bare.eq_ignore_ascii_case("infinity")
        || bare.eq_ignore_ascii_case("nan")
}

/// The runtime's special words, read on the Unicode-trimmed text with no
/// NUL strip: the `nan` family and the en-US infinity symbol with an
/// optional `+` and a required `-`. A NUL-padded spelling is not a word
/// here and throws, as the probe records for a NUL-padded `nan`.
enum SpecialWord {
    Nan,
    PosInf,
    NegInf,
}

fn special_word(text: &str) -> Option<SpecialWord> {
    let trimmed = text.trim();
    let (sign, word) = match trimmed.as_bytes().first() {
        Some(b'+') | Some(b'-') => (&trimmed[..1], &trimmed[1..]),
        _ => ("", trimmed),
    };
    if word.eq_ignore_ascii_case("nan") {
        // The runtime's NaN carries its sign bit under every spelling.
        return Some(SpecialWord::Nan);
    }
    if word == "\u{221E}" {
        return Some(if sign == "-" {
            SpecialWord::NegInf
        } else {
            SpecialWord::PosInf
        });
    }
    None
}

/// The runtime's float grammar at double width: the numeric body rides
/// [`ferroan_llsd::parse_double`]'s rule — its syntax gate over Rust's
/// correctly-rounded f64 parse, plus the culture's infinity symbols — and
/// the special-value fallback reads the `nan` word at the runtime's bits
/// on the Unicode-trimmed text, where the NUL-padded spellings stay
/// refused.
fn runtime_double(text: &str) -> Option<f64> {
    if let Some(body) = runtime_numeric_body(text)
        && let Some(value) = ferroan_llsd::parse_double(&body)
    {
        return Some(value);
    }
    match special_word(text) {
        // The probe's double bits: the runtime's NaN at its sign-bit
        // spelling and the infinity symbols at the culture's infinities.
        Some(SpecialWord::Nan) => Some(f64::from_bits(0xfff8_0000_0000_0000)),
        Some(SpecialWord::PosInf) => Some(f64::INFINITY),
        Some(SpecialWord::NegInf) => Some(f64::NEG_INFINITY),
        None => None,
    }
}

/// The same grammar at single width. The decimal body parses at float
/// width directly: the runtime rounds the text once, and an f64 route
/// double-rounds (the probe reads the text one part in 1e17 above the f32
/// midpoint as `0x3F800001`, where the double route lands on the midpoint
/// and ties to even). Out-of-range text saturates to the runtime's
/// infinities and zeroes, as the probe and the Q73 battery record — the
/// parser never refuses a range. The `nan` word and the infinity symbol
/// answer at the runtime's own bits.
fn runtime_single(text: &str) -> Option<f32> {
    if let Some(body) = runtime_numeric_body(text)
        && let Some(value) = body
            .parse::<f32>()
            .ok()
            .or_else(|| ferroan_llsd::parse_double(&body).map(|value| value as f32))
    {
        return Some(value);
    }
    match special_word(text) {
        Some(SpecialWord::Nan) => Some(f32::from_bits(0xffc0_0000)),
        Some(SpecialWord::PosInf) => Some(f32::INFINITY),
        Some(SpecialWord::NegInf) => Some(f32::NEG_INFINITY),
        None => None,
    }
}

/// `LSLInteger(ReadOnlySpan<char>)` (`LSL_Types.cs` 2574-2658): leading
/// spaces, then either a `0x`/`0X` hex run (non-hex digits end it), a sign and
/// decimal digits, with the rest ignored. A `checked` overflow answers `-1`
/// and any other failure answers `0`; the constructor never throws.
fn lsl_integer(text: &str) -> i32 {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let mut index = 0;
    while index < len && chars[index] == ' ' {
        index += 1;
    }
    if index >= len {
        return 0;
    }
    let mut c = chars[index];
    if c == '0' {
        index += 1;
        if index >= len {
            return 0;
        }
        c = chars[index];
        if c == 'x' || c == 'X' {
            let mut value: u32 = 0;
            index += 1;
            while index < len {
                c = chars[index];
                let Some(nibble) = hex_nibble_with_chk(c) else {
                    break;
                };
                // `checked { uvalue *= 16; uvalue += rc; }`: the pin's catch
                // answers -1 for the whole constructor, so a wrapped run
                // answers -1.
                match value
                    .checked_mul(16)
                    .and_then(|shifted| shifted.checked_add(nibble))
                {
                    Some(next) => value = next,
                    None => return -1,
                }
                index += 1;
            }
            return i32::from_ne_bytes(value.to_ne_bytes());
        }
    }
    let mut negative = false;
    if c == '+' || c == '-' {
        negative = c == '-';
        index += 1;
        if index >= len {
            return 0;
        }
        c = chars[index];
    }
    let mut value: i32 = 0;
    while c.is_ascii_digit() {
        let digit = i32::from(c as u8 - b'0');
        match value
            .checked_mul(10)
            .and_then(|shifted| shifted.checked_add(digit))
        {
            Some(next) => value = next,
            None => return -1,
        }
        index += 1;
        if index >= len {
            break;
        }
        c = chars[index];
    }
    if negative {
        // The magnitude accumulated is `checked`, so `i32::MIN` (whose
        // magnitude overflows first and answers -1) is unreachable here and
        // the negation cannot overflow.
        value = -value;
    }
    value
}

/// `Utils.HexNibbleWithChk`: one hex digit's value, or the stop signal.
fn hex_nibble_with_chk(c: char) -> Option<u32> {
    match c {
        '0'..='9' => Some(u32::from(c as u8 - b'0')),
        'a'..='f' => Some(u32::from(c as u8 - b'a') + 10),
        'A'..='F' => Some(u32::from(c as u8 - b'A') + 10),
        _ => None,
    }
}

/// `LSLFloat(ReadOnlySpan<char>)` (`LSL_Types.cs` 2968-2979): the whole text
/// under `NumberStyles.Float` first; failing that, the longest leading number
/// the way a C cast reads one (`LeadingNumber`, 2985-3010); failing that,
/// zero. It never throws.
fn lsl_float(text: &str) -> f64 {
    if let Some(value) = ferroan_llsd::parse_double(text) {
        return value;
    }
    match leading_number(text) {
        Some(number) => ferroan_llsd::parse_double(&number).unwrap_or(0.0),
        None => 0.0,
    }
}

/// `LSLFloat.LeadingNumber` (`LSL_Types.cs` 2985-3010): white, an optional
/// sign, digits with an optional point (at least one digit in the whole), and
/// an exponent only when digits follow it.
fn leading_number(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    let start = index;
    if index < chars.len() && (chars[index] == '+' || chars[index] == '-') {
        index += 1;
    }
    let mut digits = 0;
    while index < chars.len() && chars[index].is_ascii_digit() {
        index += 1;
        digits += 1;
    }
    if index < chars.len() && chars[index] == '.' {
        index += 1;
        while index < chars.len() && chars[index].is_ascii_digit() {
            index += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let mut end = index;
    if index < chars.len() && (chars[index] == 'e' || chars[index] == 'E') {
        let mut scan = index + 1;
        if scan < chars.len() && (chars[scan] == '+' || chars[scan] == '-') {
            scan += 1;
        }
        let mut exponent_digits = 0;
        while scan < chars.len() && chars[scan].is_ascii_digit() {
            scan += 1;
            exponent_digits += 1;
        }
        if exponent_digits > 0 {
            end = scan;
        }
    }
    Some(chars[start..end].iter().collect())
}

/// The scan the two span constructors share: `while (++comma < len)` looking
/// for `stop`, from the current `comma`. It ends at the first `stop` at or
/// after `comma + 1`, or at `len + 1` when `comma` already sat at `len` (the
/// pin's first increment overshoots), or at `len` when the scan runs out.
fn scan_for(chars: &[char], comma: usize, stop: char) -> usize {
    let len = chars.len();
    let mut comma = comma;
    loop {
        comma += 1;
        if comma >= len {
            return comma;
        }
        if chars[comma] == stop {
            return comma;
        }
    }
}

/// `LSL_Types.Vector3(ReadOnlySpan<char>)` (`LSL_Types.cs` 95-160), translated
/// index for index. The guards answer the zero vector; a field that does not
/// parse under `NumberStyles.Float` zeroes the whole vector, because every
/// failure branch zeroes the other two fields. `Err(())` is the
/// `ArgumentOutOfRangeException` the unguarded final slice raises when the text
/// ends at the second separator: the slice would run past the end.
fn vector3_from_text(text: &str) -> Result<[f64; 3], ()> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    if len < 5 {
        return Ok([0.0; 3]);
    }
    // The first ',' or '<' from the start; a do-while, so a text holding
    // neither ends the scan at `len` with the last character.
    let mut comma = 0;
    let mut c = chars[comma];
    while c != ',' && c != '<' {
        comma += 1;
        if comma >= len {
            break;
        }
        c = chars[comma];
    }
    let mut start = 0;
    if c == '<' {
        comma += 1;
        start = comma;
        comma = scan_for(&chars, comma, ',');
    }
    if comma > len - 3 {
        return Ok([0.0; 3]);
    }
    let Some(x) = field(&chars, start, comma)? else {
        return Ok([0.0; 3]);
    };
    comma += 1;
    start = comma;
    comma = scan_for(&chars, comma, ',');
    if comma > len - 1 {
        return Ok([0.0; 3]);
    }
    let Some(y) = field(&chars, start, comma)? else {
        return Ok([0.0; 3]);
    };
    comma += 1;
    start = comma;
    comma = scan_for(&chars, comma, '>');
    let Some(z) = field(&chars, start, comma)? else {
        return Ok([0.0; 3]);
    };
    Ok([x, y, z])
}

/// `LSL_Types.Quaternion(ReadOnlySpan<char>)` (`LSL_Types.cs` 490-583), as
/// [`vector3_from_text`]: four fields, the guards at `len - 5`, `len - 3` and
/// `len - 1`, and every parse failure answering the identity.
fn quaternion_from_text(text: &str) -> Result<[f64; 4], ()> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    if len < 7 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let mut comma = 0;
    let mut c = chars[comma];
    while c != ',' && c != '<' {
        comma += 1;
        if comma >= len {
            break;
        }
        c = chars[comma];
    }
    let mut start = 0;
    if c == '<' {
        comma += 1;
        start = comma;
        comma = scan_for(&chars, comma, ',');
    }
    if comma > len - 5 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let Some(x) = field(&chars, start, comma)? else {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    };
    comma += 1;
    start = comma;
    comma = scan_for(&chars, comma, ',');
    if comma > len - 3 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let Some(y) = field(&chars, start, comma)? else {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    };
    comma += 1;
    start = comma;
    comma = scan_for(&chars, comma, ',');
    if comma > len - 1 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let Some(z) = field(&chars, start, comma)? else {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    };
    comma += 1;
    start = comma;
    comma = scan_for(&chars, comma, '>');
    let Some(s) = field(&chars, start, comma)? else {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    };
    Ok([x, y, z, s])
}

/// `double.TryParse(str[start..comma], NumberStyles.Float, en-US)`: the field
/// text, or `None` where the field parses to nothing, or `Err(())` where the
/// pin's slice would run past the end — the `ArgumentOutOfRangeException` the
/// constructors do not guard.
fn field(chars: &[char], start: usize, comma: usize) -> Result<Option<f64>, ()> {
    if start > comma || comma > chars.len() {
        return Err(());
    }
    let text: String = chars[start..comma].iter().collect();
    Ok(ferroan_llsd::parse_double(&text))
}

/// Decode one snapshot blob: the `MigrateOutEventHandler` stream
/// (`XMRInstCapture.cs` 225-232) as `MigrateIn` reads it
/// (`XMRInstAbstract.cs` 1819-1855), refusing at the first stack frame.
///
/// The stream is the migration version byte, the constant `16` byte, then
/// `ehArgs`, `doGblInit`, `stateCode`, `eventCode`, the eleven arrays and the
/// frame loop. The version byte rides on the result and the `16` byte is read
/// and ignored, as the pin's reader does (`XMRInstCtor.cs` 1376-1377). The
/// frame loop reads strings until the empty terminator; the
/// `**newStateCode**` marker carries a pending new state code, and any other
/// string is a frame's function name — the first one ends the read with
/// [`DecodeFailure::Frames`], because Ferroan refuses the snapshot instead of
/// restoring the frames and does not parse what it refuses.
///
/// # Errors
///
/// Returns [`DecodeFailure::Frames`] at the first stack frame, and
/// [`DecodeFailure::Failure`] with the migration codec's [`Failure`] when the
/// bytes are truncated, carry a tag or slot the codec refuses, run past a
/// bound, or hold bytes after the terminator.
pub fn decode(snapshot: &[u8]) -> Result<HandlerState, DecodeFailure> {
    let mut reader = MigrateReader::new(snapshot)?;
    let migration_version = reader.read_byte()?;
    // The second lead byte: `MigrateOutEventHandler` writes the constant 16
    // and `MigrateInEventHandler` reads and ignores it. Ferroan reads it too
    // and ignores it, as the pin does.
    let _lead = reader.read_byte()?;
    let eh_args = reader.read_value_slot()?;
    let do_gbl_init = reader.read_flag()?;
    let state_code = reader.read_int()?;
    let event_code = reader.read_int()?;
    reader.read_arrays()?;
    let mut new_state_code = None;
    loop {
        let text = reader.read_text()?;
        if text.is_empty() {
            break;
        }
        if text == NEW_STATE_CODE_MARKER {
            new_state_code = Some(reader.read_int()?);
            continue;
        }
        // A frame's function name: the pin reads the call number and the
        // frame's array and rebuilds `stackFrames`; Ferroan refuses the
        // snapshot (P4.27a is the thread row) and does not read further.
        return Err(DecodeFailure::Frames);
    }
    if reader.position() != snapshot.len() {
        return Err(DecodeFailure::Failure(Failure::Object(
            "trailing".to_string(),
        )));
    }
    let graph = reader.into_arrays()?;
    Ok(HandlerState {
        migration_version,
        do_gbl_init,
        state_code,
        event_code,
        new_state_code,
        graph,
        eh_args,
    })
}

/// The `ApiFingerprint` attribute ([`BuildApiFingerprint`],
/// `XMRInstMain.cs` 300-320): `ApiManager.GetApis` (`ApiManager.cs` 37-57)
/// scans the shared assembly's exported concrete classes whose name ends in
/// `_Api` — `LS_Api`, `LSL_Api`, `MOD_Api`, `OSSL_Api` — strips the suffix
/// and sorts ordinal, which is `LS,LSL,MOD,OSSL`. The Q279 recording's
/// captures carry that value, the pin's reader only warns on a mismatch
/// (`ValidateStateMetadata`, `XMRInstCtor.cs` 786-795), and the writer emits
/// the fingerprint of the YEngine surface the document's format belongs to,
/// so a pin region reads a Ferroan-written document without the warning.
const API_FINGERPRINT: &str = "LS,LSL,MOD,OSSL";

/// The `StateSchemaVersion` attribute (`stateSchemaVersion`,
/// `XMRInstMain.cs` 167): the constant 1.
const STATE_SCHEMA_VERSION: i32 = 1;

/// How deep one value may nest in the document's lists.
///
/// A value written at recursion depth `d` (a `<param>` or `<plugin>` value at
/// 1, each `<item>` one deeper) lands at element level `4 + d` under the
/// queue's fixed path — `State`, `ScriptState`, `EventQueue`, `Event` — and
/// the shared reader allows level 256 (`llsd.xml-depth`, `xml.rs` 30 and
/// 301-310), so depth 252 is the deepest an element may sit and a list at the
/// bound refuses its children. The writer carries the bound so a document it
/// writes is one [`parse`] reads; the pin itself has no depth cap.
pub const STATE_LIST_DEPTH: u64 = 252;

/// One value of a `<param>`, `<plugin>` or list `<item>` element, as
/// [`GetXMLObject`] (`XMRInstCapture.cs` 321-339) writes it: the `type`
/// attribute is the value's CLR type name — or `list` for a list — and the
/// text is `o.ToString()`. The variants are the types the reader's allow-list
/// resolves (`IsAllowedXStateType`, `XMRInstCtor.cs` 1179-1186, over the
/// aliases at 38-44) plus `OpenMetaverse.UUID`, which `ExtractXMLObjectValue`
/// parses beside them (1343-1348). A `key` crosses as [`StateValue::LslText`]
/// or [`StateValue::Uuid`]: the engine's own `LSL_Key` is an alias of
/// `LSLString` (`XMRInstCtor.cs` 40). There is no null variant — the pin's
/// `GetXMLObject` calls `o.GetType()` on every element, so a null answers a
/// `NullReferenceException` out of the capture and no document ever carries
/// one.
///
/// [`GetXMLObject`]: `XMRInstCapture.cs` 321-339
#[derive(Clone, Debug, PartialEq)]
pub enum StateValue {
    /// `System.Boolean`: the text is `True` or `False`, `bool.ToString()`.
    Bool(bool),
    /// `System.Int32`, in decimal.
    Int(i32),
    /// `System.Int64`, in decimal. `ferroan-format` carries no 64-bit
    /// argument, and `Int64.ToString()` is the plain decimal Rust's `Display`
    /// writes, so the text is formatted directly.
    Long(i64),
    /// `System.Single`: its shortest round-trip text, the default `format-
    /// numbers` records for the width.
    Float(f32),
    /// `System.Double`: the same default text.
    Double(f64),
    /// `System.String`, verbatim (`LSL_Types.cs` 2441-2444 is the same shape
    /// for `LSLString`).
    Text(String),
    /// `LSL_Types+LSLInteger`: its `int` in decimal (`LSL_Types.cs`
    /// 2939-2942).
    LslInt(i32),
    /// `LSL_Types+LSLFloat`: `"{0:0.000000}"` under en-US (`LSL_Types.cs`
    /// 3180-3183), the `value` being the `double` it is.
    LslFloat(f64),
    /// `LSL_Types+LSLString`, verbatim.
    LslText(String),
    /// `LSL_Types+Vector3`: `"<{0:0.000000}, {1:0.000000}, {2:0.000000}>"`
    /// (`LSL_Types.cs` 178-182), the components the `double`s they are.
    Vector([f64; 3]),
    /// `LSL_Types+Quaternion`: the four-component pattern (`LSL_Types.cs`
    /// 694-698).
    Rotation([f64; 4]),
    /// `OpenMetaverse.UUID`: the canonical lowercase hyphenated text.
    Uuid(Uuid),
    /// `list`: the element carries `type="list"` and its `<item>` children,
    /// each written the same way (`GetXMLObject` 325-331).
    List(Vec<StateValue>),
}

impl StateValue {
    /// The `type` attribute `GetXMLObject` writes for this value: `o.GetType()
    /// .ToString()` for a scalar — the nested LSL types spelled with their
    /// `+` separator, the names the reader's allow-list matches verbatim —
    /// and `list` for a list.
    fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "System.Boolean",
            Self::Int(_) => "System.Int32",
            Self::Long(_) => "System.Int64",
            Self::Float(_) => "System.Single",
            Self::Double(_) => "System.Double",
            Self::Text(_) => "System.String",
            Self::LslInt(_) => "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger",
            Self::LslFloat(_) => "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat",
            Self::LslText(_) => "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString",
            Self::Vector(_) => "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3",
            Self::Rotation(_) => "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion",
            Self::Uuid(_) => "OpenMetaverse.UUID",
            Self::List(_) => "list",
        }
    }
}

/// The `string.Format` patterns the values' own `ToString` calls use and the
/// default text's, parsed once per document.
///
/// `vector`, `rotation` and `lsl_float` are the pin's own pattern strings —
/// `Vector3.ToString` (`LSL_Types.cs` 180), `Quaternion.ToString` (696) and
/// `LSLFloat.ToString` (3182), each under `Culture.FormatProvider`, the en-US
/// culture (`Culture.cs` 80-92) the harness sets. `default` is the `"{0}"`
/// hole `format-numbers` records the default text under: `bool.ToString()`,
/// `int.ToString()` and the two floats' shortest round trips.
struct Patterns {
    default: format_crate::Parsed,
    vector: format_crate::Parsed,
    rotation: format_crate::Parsed,
    lsl_float: format_crate::Parsed,
}

impl Patterns {
    fn new() -> Result<Self, Failure> {
        Ok(Self {
            default: parse_pattern("{0}")?,
            vector: parse_pattern("<{0:0.000000}, {1:0.000000}, {2:0.000000}>")?,
            rotation: parse_pattern("<{0:0.000000}, {1:0.000000}, {2:0.000000}, {3:0.000000}>")?,
            lsl_float: parse_pattern("{0:0.000000}")?,
        })
    }
}

/// Parse one of the four constant patterns above. They are literals this file
/// owns and the recording exercises, so a failure here is an internal
/// invariant, not outside input.
fn parse_pattern(pattern: &str) -> Result<format_crate::Parsed, Failure> {
    format_crate::parse(Some(pattern)).map_err(|error| {
        Failure::Object(format!(
            "the constant pattern {pattern:?} does not parse: {error}"
        ))
    })
}

/// Render one argument list through a parsed pattern, answering the
/// [`Failure`] an impossible render carries. A numeric argument under one of
/// the four patterns does not fail on .NET, and the recording compares every
/// rendered text.
fn render_with(parsed: &format_crate::Parsed, args: &[FormatValue]) -> Result<String, Failure> {
    format_crate::render(parsed, args)
        .map_err(|error| Failure::Object(format!("a value text does not render: {error}")))
}

/// The text `GetXMLObject` writes beside the `type` attribute: `o.ToString()`
/// for a scalar, under the server culture. The six-decimal texts go through
/// [`render_with`] with the pin's own patterns; the defaults through the
/// `"{0}"` hole; the integers and the boolean in their plain decimal and word
/// forms; the UUID in its canonical text. A stored string's own bytes are
/// borrowed, never cloned: the caller's `StateValue` outlives the write, and
/// the only copy of a text is the escaped one [`write_value`] charges for
/// before it builds.
fn value_text<'a>(value: &'a StateValue, patterns: &Patterns) -> Result<Cow<'a, str>, Failure> {
    let text = match value {
        StateValue::Bool(flag) => {
            if *flag {
                Cow::Borrowed("True")
            } else {
                Cow::Borrowed("False")
            }
        }
        StateValue::Int(v) => Cow::Owned(v.to_string()),
        StateValue::LslInt(v) => Cow::Owned(v.to_string()),
        StateValue::Long(v) => Cow::Owned(v.to_string()),
        StateValue::Float(v) => {
            Cow::Owned(render_with(&patterns.default, &[FormatValue::Single(*v)])?)
        }
        StateValue::Double(v) => {
            Cow::Owned(render_with(&patterns.default, &[FormatValue::Float(*v)])?)
        }
        StateValue::Text(v) | StateValue::LslText(v) => Cow::Borrowed(v.as_str()),
        StateValue::LslFloat(v) => {
            Cow::Owned(render_with(&patterns.lsl_float, &[FormatValue::Float(*v)])?)
        }
        StateValue::Vector(c) => Cow::Owned(render_with(
            &patterns.vector,
            &[
                FormatValue::Float(c[0]),
                FormatValue::Float(c[1]),
                FormatValue::Float(c[2]),
            ],
        )?),
        StateValue::Rotation(c) => Cow::Owned(render_with(
            &patterns.rotation,
            &[
                FormatValue::Float(c[0]),
                FormatValue::Float(c[1]),
                FormatValue::Float(c[2]),
                FormatValue::Float(c[3]),
            ],
        )?),
        StateValue::Uuid(v) => Cow::Owned(v.to_string()),
        // `write_value` matches the list variant before it reaches here; a
        // list carries its `<item>` children, not text.
        StateValue::List(_) => {
            return Err(Failure::Object(
                "a list value is written as its items, not as text".to_string(),
            ));
        }
    };
    Ok(text)
}

/// Escape one text node the way `XmlDocument.OuterXml` does: `&`, `<` and `>`
/// become their entities; the control characters below U+0020 other than tab,
/// LF and CR become `&#xHH;` references with uppercase hex and no padding,
/// and U+FFFE and U+FFFF join them; DEL, the C1 controls, U+FEFF, U+2028,
/// U+FFFD and every printable character are written as they are. The text
/// section of `fixtures/xmlstate/escape.txt` records the table against the
/// runtime the pin's harness ran on, and
/// `crates/ferroan-scene/src/xml.rs`'s `escape` writes the same table for the
/// object XML.
fn escape_text(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                let _ = write!(out, "&#x{:X};", c as u32);
            }
            other => out.push(other),
        }
    }
}

/// Escape one attribute value: the text rules, plus `"` as `&quot;` and the
/// two XML white spaces LF and CR as `&#xA;` and `&#xD;`, which an attribute
/// value cannot carry literally. The attr section of
/// `fixtures/xmlstate/escape.txt` records the table.
fn escape_attr(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                let _ = write!(out, "&#x{:X};", c as u32);
            }
            other => out.push(other),
        }
    }
}

/// The bytes [`escape_text`] writes for one character, counted without
/// writing it: the entity lengths, the control references' lengths by the
/// width of their hex — `&#x0;` is five bytes, `&#x1F;` six, `&#xFFFE;`
/// eight — and the character's own UTF-8 length for everything kept raw.
/// `the_escaped_lengths_mirror_the_escapers` proves the count against the
/// escaper for every BMP character and astral samples, so the charge and the
/// text it charges cannot drift apart silently.
fn escape_char_len(c: char) -> usize {
    match c {
        '&' => "&amp;".len(),
        '<' => "&lt;".len(),
        '>' => "&gt;".len(),
        '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
            3 + hex_ref_len(c as u32) + 1
        }
        other => other.len_utf8(),
    }
}

/// The bytes [`escape_attr`] writes for one character: the text rules, plus
/// the quote entity and the two XML white spaces' fixed references.
fn escape_attr_char_len(c: char) -> usize {
    match c {
        '&' => "&amp;".len(),
        '<' => "&lt;".len(),
        '>' => "&gt;".len(),
        '"' => "&quot;".len(),
        '\n' => "&#xA;".len(),
        '\r' => "&#xD;".len(),
        '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
            3 + hex_ref_len(c as u32) + 1
        }
        other => other.len_utf8(),
    }
}

/// The digits `{:X}` writes for one value, the width the control references'
/// hex carries.
fn hex_ref_len(value: u32) -> usize {
    if value == 0 {
        1
    } else {
        ((32 - value.leading_zeros()) as usize).div_ceil(4)
    }
}

/// The exact length [`escape_text`] writes for `text`, counted in a pass
/// over its characters that allocates nothing.
fn escaped_len(text: &str) -> usize {
    text.chars().map(escape_char_len).sum()
}

/// The exact length [`escape_attr`] writes for `text`, counted without
/// building it.
fn attr_escaped_len(text: &str) -> usize {
    text.chars().map(escape_attr_char_len).sum()
}

/// The document under construction: the text, the bytes charged against
/// [`STATE_DOC_BYTES`] and the typed values charged against [`STATE_VALUES`].
/// Every push is charged with the exact length it appends, so a document the
/// writer returns is one the bound accepts. The charge precedes the text:
/// `attribute`, `text_element` and the value's escaped text count their exact
/// escaped length — a pass over the characters through [`escaped_len`] and
/// [`attr_escaped_len`], which allocate nothing — and refuse under
/// [`STATE_DOC_BYTES`] before any buffer is built, and a stored string's own
/// bytes are borrowed, never cloned. A refusal therefore materialises nothing
/// past the bound; the counting functions sit beside the escapers they mirror
/// and `the_escaped_lengths_mirror_the_escapers` proves the two against every
/// BMP character, so the charge cannot drift from the text it charges.
struct Doc {
    out: String,
    bytes: u64,
    values: u64,
}

impl Doc {
    fn new() -> Self {
        Self {
            out: String::new(),
            bytes: 0,
            values: 0,
        }
    }

    /// Charge `extra` bytes, refusing the push that would carry the document
    /// past [`STATE_DOC_BYTES`].
    fn charge(&mut self, extra: usize) -> Result<(), Failure> {
        let total = self.bytes.saturating_add(extra as u64);
        if total > STATE_DOC_BYTES {
            return Err(refuse_limit(
                YENGINE_STATE_DOC_BYTES,
                STATE_DOC_BYTES,
                total,
            ));
        }
        self.bytes = total;
        Ok(())
    }

    fn push(&mut self, text: &str) -> Result<(), Failure> {
        self.charge(text.len())?;
        self.out.push_str(text);
        Ok(())
    }

    /// Append text a preceding [`Doc::charge`] already accounted for: the
    /// Snapshot's base64 is charged for its exact length before the encoding
    /// runs — standard base64 answers `(n + 2) / 3 * 4` characters for `n`
    /// bytes — and the escaped texts are charged for their counted length
    /// before their buffers are built, so a refusal allocates nothing past
    /// the bound and the document carries the text once against
    /// `yengine.state-doc-bytes`. `charged` is the length the caller charged
    /// for this text; it must be `text.len()`.
    fn push_charged(&mut self, text: &str, charged: usize) {
        debug_assert_eq!(
            text.len(),
            charged,
            "the charge must be the encoded text's exact length"
        );
        self.out.push_str(text);
    }

    /// One charge for one typed value, refusing past [`STATE_VALUES`] — the
    /// count the reader charges queue parameters with their list items and
    /// the plugin entries.
    fn charge_value(&mut self) -> Result<(), Failure> {
        let count = self.values.saturating_add(1);
        if count > STATE_VALUES {
            return Err(refuse_limit(YENGINE_STATE_VALUES, STATE_VALUES, count));
        }
        self.values = count;
        Ok(())
    }

    /// `<name`, an element opening.
    fn open(&mut self, name: &str) -> Result<(), Failure> {
        self.push("<")?;
        self.push(name)
    }

    /// ` key="value"`, the value escaped as an attribute value. The exact
    /// length — the space, the key, `="`, the counted escaped value and the
    /// closing quote — is charged before the buffer is built, so a value past
    /// the remaining bound refuses with nothing of it allocated.
    fn attribute(&mut self, key: &str, value: &str) -> Result<(), Failure> {
        let len = key.len() + attr_escaped_len(value) + 4;
        self.charge(len)?;
        self.attribute_charged(key, value, len);
        Ok(())
    }

    /// ` key="value"` for a length a preceding [`Doc::charge`] already
    /// accounted for: the globals-signature call site counts the attribute's
    /// length before it builds the signature string itself. `charged` must be
    /// the attribute's exact length; the assertion recomputes it from the
    /// value, so a drifted count fails a debug build here rather than
    /// mis-charging the document.
    fn attribute_charged(&mut self, key: &str, value: &str, charged: usize) {
        debug_assert_eq!(
            charged,
            key.len() + attr_escaped_len(value) + 4,
            "the charge must be the attribute's exact length"
        );
        let mut attr = String::with_capacity(charged);
        attr.push(' ');
        attr.push_str(key);
        attr.push_str("=\"");
        escape_attr(value, &mut attr);
        attr.push('"');
        self.push_charged(&attr, charged);
    }

    /// ` />`, the empty element's closing, `XmlDocument`'s own shape
    /// (`fixtures/xmlstate/escape.txt`, the shape section: `<Plugins />`).
    fn close_empty(&mut self) -> Result<(), Failure> {
        self.push(" />")
    }

    /// `>`, an element opening its children.
    fn open_children(&mut self) -> Result<(), Failure> {
        self.push(">")
    }

    /// `</name>`, an element's closing.
    fn close(&mut self, name: &str) -> Result<(), Failure> {
        self.push("</")?;
        self.push(name)?;
        self.push(">")
    }

    /// `<name>escaped text</name>`, an element holding one text node. The
    /// escaped text's counted length is charged before its buffer is built,
    /// the way [`Doc::attribute`] charges its value.
    fn text_element(&mut self, name: &str, text: &str) -> Result<(), Failure> {
        self.open(name)?;
        self.open_children()?;
        let len = escaped_len(text);
        self.charge(len)?;
        let mut escaped = String::with_capacity(len);
        escape_text(text, &mut escaped);
        self.push_charged(&escaped, len);
        self.close(name)
    }
}

/// Report a bound the writer refuses and answer the failure the reader's
/// refusal of the same bound carries.
fn refuse_limit(id: &'static str, configured: u64, observed: u64) -> Failure {
    refuse(id, Kind::Hard, configured, observed, STATE_ROUTE);
    Failure::Limit { id }
}

/// The count as the bounds' `u64`.
fn count(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

/// Write one value as one element: `<tag type="…">text</tag>`, or for a list
/// `<tag type="list">` with its `<item>` children. `depth` counts the
/// recursion, the value itself at 1, and [`STATE_LIST_DEPTH`] refuses past
/// it.
fn write_value(
    doc: &mut Doc,
    tag: &str,
    value: &StateValue,
    depth: u64,
    patterns: &Patterns,
) -> Result<(), Failure> {
    if depth > STATE_LIST_DEPTH {
        return Err(refuse_limit(
            YENGINE_STATE_LIST_DEPTH,
            STATE_LIST_DEPTH,
            depth,
        ));
    }
    doc.charge_value()?;
    doc.open(tag)?;
    doc.attribute("type", value.type_name())?;
    if let StateValue::List(items) = value
        && items.is_empty()
    {
        // `GetXMLObject` (`XMRInstCapture.cs` 321-339) creates the element,
        // sets `type="list"` and appends no child for an empty list, so
        // `OuterXml` answers the self-closing form the recording's
        // `Permissions` and `DetectParams` rows prove — not
        // `<param type="list"></param>`, which a writer that opens children
        // unconditionally produces. Both readers accept the shape the writer
        // emits: the pin's iterates the `<item>` children and finds none
        // (`ExtractXMLObjectValue`, `XMRInstCtor.cs` 1336-1339), and so does
        // this crate's.
        return doc.close_empty();
    }
    doc.open_children()?;
    if let StateValue::List(items) = value {
        for item in items {
            write_value(doc, "item", item, depth.saturating_add(1), patterns)?;
        }
    } else {
        // The text is borrowed from the value where it is a stored string,
        // and its escaped form's exact length is counted and charged before
        // the buffer is built, so a text past the remaining bound refuses
        // with nothing of it allocated — the charge precedes the growth the
        // way the Snapshot's base64 charge precedes its encoding.
        let text = value_text(value, patterns)?;
        let len = escaped_len(&text);
        doc.charge(len)?;
        let mut escaped = String::with_capacity(len);
        escape_text(&text, &mut escaped);
        doc.push_charged(&escaped, len);
    }
    doc.close(tag)
}

/// One `<DetectParams>` element: the ten attributes [`GetXMLDetect`]
/// (`XMRInstCapture.cs` 252-297) writes, in the element's own order — the
/// keys, link number and type as their plain texts, the three vectors and the
/// rotation through their six-decimal patterns, the name verbatim — each
/// value escaped as an attribute value, the element empty and self-closing.
///
/// [`GetXMLDetect`]: `XMRInstCapture.cs` 252-297
fn write_detect(doc: &mut Doc, record: &DetectParam, patterns: &Patterns) -> Result<(), Failure> {
    doc.open("DetectParams")?;
    doc.attribute("key", &record.key.to_string())?;
    doc.attribute("pos", &vector_text(&record.offset_pos, patterns)?)?;
    doc.attribute("linkNum", &record.link_num.to_string())?;
    doc.attribute("group", &record.group.to_string())?;
    doc.attribute("name", &record.name)?;
    doc.attribute("owner", &record.owner.to_string())?;
    doc.attribute("position", &vector_text(&record.position, patterns)?)?;
    doc.attribute("rotation", &rotation_text(&record.rotation, patterns)?)?;
    doc.attribute("type", &record.kind.to_string())?;
    doc.attribute("velocity", &vector_text(&record.velocity, patterns)?)?;
    doc.close_empty()
}

/// `Vector3.ToString` (`LSL_Types.cs` 180) for one detect record's vector.
fn vector_text(components: &[f64; 3], patterns: &Patterns) -> Result<String, Failure> {
    render_with(
        &patterns.vector,
        &[
            FormatValue::Float(components[0]),
            FormatValue::Float(components[1]),
            FormatValue::Float(components[2]),
        ],
    )
}

/// `Quaternion.ToString` (`LSL_Types.cs` 696) for one detect record's
/// rotation.
fn rotation_text(components: &[f64; 4], patterns: &Patterns) -> Result<String, Failure> {
    render_with(
        &patterns.rotation,
        &[
            FormatValue::Float(components[0]),
            FormatValue::Float(components[1]),
            FormatValue::Float(components[2]),
            FormatValue::Float(components[3]),
        ],
    )
}

/// `BuildGlobalsSignature` (`XMRInstMain.cs` 250-298): `sz=` the eleven
/// object-code sizes in `glblSizes` order — the [`GlobalArray::ALL`] order —
/// then one `;typeName:` group per declared type name in ordinal order, its
/// slots as `index=name` pairs in ascending index order. A script with no
/// declarations carries the bare `sz=` list, the frames capture's shape.
fn build_globals_signature(sizes: &[i32; 11], globals: &[Global]) -> String {
    let mut out = String::from("sz=");
    for (index, size) in sizes.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&size.to_string());
    }
    // The declared type names in ordinal order: `StringComparer.Ordinal` over
    // the dictionary's keys, which for these ASCII names is the byte order.
    let mut names: Vec<&str> = globals.iter().map(|g| g.type_name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        out.push(';');
        out.push_str(name);
        out.push(':');
        let mut slots: Vec<&Global> = globals.iter().filter(|g| g.type_name == name).collect();
        slots.sort_by_key(|g| g.index);
        for (position, slot) in slots.iter().enumerate() {
            if position > 0 {
                out.push(',');
            }
            out.push_str(&slot.index.to_string());
            out.push('=');
            out.push_str(&slot.name);
        }
    }
    out
}

/// The exact length [`build_globals_signature`]'s output has as an attribute
/// value, counted in a pass that allocates nothing — the relation
/// [`attr_escaped_len`] has to [`escape_attr`] — so the call site charges the
/// attribute before it builds the signature. The entry check has refused a
/// type name outside the eleven arrays, so the distinct group names are a
/// subset of [`GlobalArray::ALL`]'s names and every declaration lands in
/// exactly one group; the group order does not move the total, each group's
/// own bytes being the same wherever it sits. The digits and separators count
/// as [`build_globals_signature`] writes them and the names count through
/// [`attr_escaped_len`], exactly as the attribute escapes them.
/// `the_signature_count_mirrors_the_build` proves the count against the
/// build.
fn globals_signature_attr_len(sizes: &[i32; 11], globals: &[Global]) -> usize {
    // The space, the key, `="` and the closing quote.
    let mut len = "GlobalsSignature".len() + 4;
    // `sz=` the eleven sizes with their commas.
    len += "sz=".len()
        + sizes.len().saturating_sub(1)
        + sizes.iter().copied().map(decimal_len).sum::<usize>();
    // One group per declared type name: `;name:` and its slots as
    // `index=name` pairs with their commas.
    for array in GlobalArray::ALL {
        let name = array.type_name();
        let mut slots = 0usize;
        let mut slot_bytes = 0usize;
        for global in globals.iter().filter(|g| g.type_name == name) {
            slot_bytes += usize::from(slots > 0)
                + decimal_len(global.index)
                + 1
                + attr_escaped_len(&global.name);
            slots += 1;
        }
        if slots > 0 {
            len += 1 + attr_escaped_len(name) + 1 + slot_bytes;
        }
    }
    len
}

/// The decimal digits `i32::to_string` writes for one value, the sign
/// included — counted, not built.
fn decimal_len(value: i32) -> usize {
    let mut digits = usize::from(value < 0);
    let mut magnitude = value.unsigned_abs();
    let mut width = 1;
    while magnitude >= 10 {
        magnitude /= 10;
        width += 1;
    }
    digits += width;
    digits
}

/// The `MigrateOutEventHandler` stream (`XMRInstCapture.cs` 225-232) around
/// `MigrateOut` (`XMRInstAbstract.cs` 1484-1507): the migration version byte,
/// the constant `16` byte, `ehArgs`, `doGblInit`, `stateCode`, `eventCode`,
/// the eleven arrays, the pending new state code when it is non-negative, and
/// the empty closing string.
///
/// **No stack frames.** The pin's frame loop (`XMRInstAbstract.cs` 1501-1506)
/// writes a frozen handler's frames when a capture lands inside an event, and
/// [`decode`] refuses them at the first frame — a snapshot that carries them
/// is not this writer's document to produce. The writer assembles the
/// frameless stream: the closing empty string ends it, and the codec's bounds
/// (`yengine.migrate-bytes` and the rest) run over every write.
fn write_migrate_out_blob(
    eh_args: Option<&Rc<ArrayData>>,
    do_gbl_init: bool,
    state_code: i32,
    event_code: i32,
    globals: [Option<&Rc<ArrayData>>; 11],
    new_state_code: i32,
) -> Result<Vec<u8>, Failure> {
    let mut writer = MigrateWriter::new();
    writer.write_byte(MIGRATION_VERSION)?;
    writer.write_byte(16)?;
    match eh_args {
        None => writer.send(&Encode::Null)?,
        Some(data) => {
            // `ehArgs` is the event's `object[]` or nothing
            // (`XMRInstAbstract.cs` 1489); an element code other than `ob`
            // would write an array the pin never holds there.
            if data.code != element_code(GlobalArray::Objects) {
                return Err(Failure::Object(
                    "ehArgs is the event's object[] or nothing".to_string(),
                ));
            }
            writer.send(&Encode::Array(Rc::clone(data)))?;
        }
    }
    writer.write_flag(do_gbl_init)?;
    writer.write_int(state_code)?;
    writer.write_int(event_code)?;
    writer.send_arrays(globals)?;
    if new_state_code >= 0 {
        writer.write_raw_string(NEW_STATE_CODE_MARKER)?;
        writer.write_int(new_state_code)?;
    }
    // The frame loop is not written: Ferroan refuses a snapshot that carries
    // frames, and the empty closing string ends the stream for the reader.
    writer.write_raw_string("")?;
    Ok(writer.finish())
}

/// One queued event as the wrapper writes it: what `RestoreEventQueue`
/// (`XMRInstCtor.cs` 1238-1264) rebuilds, from the write side.
#[derive(Clone, Debug, PartialEq)]
pub struct WriteEvent<'a> {
    /// The `Name` attribute: `EventParams.EventName`, escaped as an attribute
    /// value.
    pub name: &'a str,
    /// The `<param>` children, in order, each at recursion depth 1.
    pub params: &'a [StateValue],
    /// The event's own `<DetectParams>` records, in order: what
    /// `AppendXMLDetectArray` writes for `EventParams.DetectParams`
    /// (`XMRInstCapture.cs` 158-171), empty when the event carries none.
    pub detect: &'a [DetectParam],
}

/// Everything [`write_xml_state`] writes: the item's and asset's ids, the
/// compiled object's source hash and declarations, the script's state, the
/// queue and the plugin list, each field the one `GetExecutionState`
/// (`XMRInstCapture.cs` 57-218) reads off the instance.
#[derive(Debug)]
pub struct XmlState<'a> {
    /// The outer `<State UUID>` attribute: the item's id.
    pub item: Uuid,
    /// The outer `<State Asset>` and the inner `<ScriptState Asset>`
    /// attributes: the item's asset id. `SetXMLState` copies the outer onto
    /// the inner (`XMREngine.cs` 1220), and the capture carries the same id
    /// on both.
    pub asset: Uuid,
    /// The inner `<ScriptState SourceHash>` attribute: the compiled object's
    /// `m_ObjCode.sourceHash` (`XMRInstCapture.cs` 69), the token-stream MD5
    /// P4.24 ports — not the sixbit cache key. A mismatch with the object the
    /// document is loaded onto throws and resets the script
    /// (`XMRInstCtor.cs` 640-643).
    pub source_hash: &'a str,
    /// The eleven object-code sizes `BuildGlobalsSignature` prints after
    /// `sz=`, in the [`GlobalArray::ALL`] order.
    pub globals_sizes: [i32; 11],
    /// The global declarations the signature groups by type: each
    /// [`Global`]'s `type_name` one of the eleven `iar*` names and its
    /// `index` the slot it holds.
    pub globals: &'a [Global],
    /// The eleven global arrays as they leave `SendArrays`, in the
    /// [`GlobalArray::ALL`] order: an instance holds all eleven (the unused
    /// ones empty, the Q279 recording's `arraylen` lines), and a `None` slot
    /// writes the null tag the codec writes for it.
    pub globals_arrays: [Option<&'a Rc<ArrayData>>; 11],
    /// `ehArgs`, the arguments of the last event the run loop started a
    /// handler for: an `object[]` whose element code is `ob`, or `None` for
    /// the null a completed handler leaves (`XMRInstAbstract.cs` 561 and
    /// 1489).
    pub eh_args: Option<&'a Rc<ArrayData>>,
    /// The `<Running>` text: whether the script accepts new events,
    /// `True` or `False`.
    pub running: bool,
    /// The `<DoGblInit>` text and the blob's flag byte: whether
    /// `default:state_entry()` initializes the globals.
    pub do_gbl_init: bool,
    /// The blob's `stateCode`: the running state's index.
    pub state_code: i32,
    /// The blob's `eventCode`: the event being processed, `-1`
    /// (`ScriptEventCode.None`) between events.
    pub event_code: i32,
    /// The blob's pending new state code: written with the
    /// `**newStateCode**` marker when it is non-negative, and not at all
    /// otherwise (`XMRInstAbstract.cs` 1496-1500).
    pub new_state_code: i32,
    /// The `<scrpTime>` text: the script's time in milliseconds, what
    /// `GetExecutionState` computes from the API's timer base
    /// (`XMRInstCapture.cs` 110-116). A running instance always has the API
    /// object, so the element is always written; the value moves between runs
    /// and the Q279 recording normalizes it to 0.
    pub script_time: f64,
    /// The `<mEvtDly>` text: the minimum event delay, written only when it is
    /// not `0.0` (`XMRInstCapture.cs` 118-123), `-0.0` included in that
    /// comparison the way C#'s is.
    pub min_event_delay: f64,
    /// The `<Permissions>` element's `granter` and `mask` attributes.
    pub permissions: StatePermissions,
    /// The top-level `<DetectArray>`: the active event's detect records,
    /// written when the capture had one (`XMRInstCapture.cs` 139-147) and
    /// omitted for the null an idle script carries; an empty slice writes the
    /// empty element, the shape a childless element answers.
    pub detect: Option<&'a [DetectParam]>,
    /// The `<EventQueue>` events, in queue order; an empty queue writes the
    /// empty element.
    pub queue: &'a [WriteEvent<'a>],
    /// The `<Plugins>` entries: `AsyncCommandManager.GetSerializationData`'s
    /// flat list for the item, an empty list writing the empty element.
    pub plugins: &'a [StateValue],
    /// The `<ExperienceKey>` text: the item's experience id, always written.
    pub experience_key: Uuid,
    /// The `<LHeapUse>` text: the local heap the capture reported in use,
    /// written only when it is positive (`XMRInstCapture.cs` 186-191).
    pub local_heap_use: i32,
}

/// Write the `GetXMLState` document for one script's state: the
/// `<State Engine="YEngine" UUID Asset>` envelope (`XMREngine.cs` 1132-1170)
/// around the `<ScriptState>` `GetExecutionState` builds (`XMRInstCapture.cs`
/// 57-218), element for element, attribute for attribute, in the pin's own
/// order, with the queue, the running flag and the rest of the capture's
/// children — and **no stack frames** in the blob.
///
/// The output is what the pin's `doc.OuterXml` answers for the same state:
/// no declaration, no indentation, attributes in insertion order, `<Tag />`
/// for an empty element, and the escaping `fixtures/xmlstate/escape.txt`
/// records. The blob is the `MigrateOutEventHandler` stream
/// ([`write_migrate_out_blob`]) base64-encoded the way `Convert.ToBase64String`
/// encodes it. The document is not written into object XML — P4.22 leaves the
/// `<GroupScriptStates>` block out — and [`parse_state_doc`] reads it back.
///
/// # Errors
///
/// Returns [`Failure::Limit`] under the bound ids in `docs/LIMITS.md` when an
/// input runs past the bound the document is read under — the queue, the
/// detect arrays, the parameters, the plugins, the typed values, the list
/// depth or the document's bytes, each reported under `yengine.state` — or
/// when the blob runs past the migration codec's bounds. Returns
/// [`Failure::Object`] when `ehArgs` is not an `object[]`, a declaration names
/// a type the eleven arrays do not carry, or a text the recording proves does
/// not render.
#[must_use = "the document is the answer"]
pub fn write_xml_state(state: &XmlState<'_>) -> Result<String, Failure> {
    // The bounds the document is read under, checked before anything is
    // written, so a refused write allocates nothing past them.
    if count(state.queue.len()) > STATE_QUEUE_EVENTS {
        return Err(refuse_limit(
            YENGINE_STATE_QUEUE,
            STATE_QUEUE_EVENTS,
            count(state.queue.len()),
        ));
    }
    if let Some(records) = state.detect
        && count(records.len()) > STATE_DETECT_RECORDS
    {
        return Err(refuse_limit(
            YENGINE_STATE_DETECTS,
            STATE_DETECT_RECORDS,
            count(records.len()),
        ));
    }
    for event in state.queue {
        if count(event.params.len()) > STATE_EVENT_PARAMS {
            return Err(refuse_limit(
                YENGINE_STATE_PARAMS,
                STATE_EVENT_PARAMS,
                count(event.params.len()),
            ));
        }
        if count(event.detect.len()) > STATE_DETECT_RECORDS {
            return Err(refuse_limit(
                YENGINE_STATE_DETECTS,
                STATE_DETECT_RECORDS,
                count(event.detect.len()),
            ));
        }
    }
    if count(state.plugins.len()) > STATE_PLUGIN_ENTRIES {
        return Err(refuse_limit(
            YENGINE_STATE_PLUGINS,
            STATE_PLUGIN_ENTRIES,
            count(state.plugins.len()),
        ));
    }
    for global in state.globals {
        if GlobalArray::from_type_name(&global.type_name).is_none() {
            return Err(Failure::Object(format!(
                "a global declaration names {} which is not one of the eleven arrays",
                global.type_name
            )));
        }
    }

    let blob = write_migrate_out_blob(
        state.eh_args,
        state.do_gbl_init,
        state.state_code,
        state.event_code,
        state.globals_arrays,
        state.new_state_code,
    )?;
    let patterns = Patterns::new()?;
    let mut doc = Doc::new();
    // The base64 text, charged before it is produced: four bytes per three,
    // padding included, the length `Convert.ToBase64String` answers. The
    // charge is the encoding's exact length, so the push below appends the
    // text without charging it a second time: the document carries every
    // byte once against the bound, and a blob just under the codec's own cap
    // still fits the document's bytes.
    let encoded_len = (blob.len().saturating_add(2)) / 3 * 4;
    doc.charge(encoded_len)?;

    // The outer envelope, `GetXMLState`'s own order: Engine, UUID, Asset.
    doc.open("State")?;
    doc.attribute("Engine", ENGINE_NAME)?;
    doc.attribute("UUID", &state.item.to_string())?;
    doc.attribute("Asset", &state.asset.to_string())?;
    doc.open_children()?;

    // The inner element, `GetExecutionState`'s own order.
    doc.open("ScriptState")?;
    doc.attribute("Engine", ENGINE_NAME)?;
    doc.attribute("Asset", &state.asset.to_string())?;
    doc.attribute("SourceHash", state.source_hash)?;
    doc.attribute("StateSchemaVersion", &STATE_SCHEMA_VERSION.to_string())?;
    doc.attribute("MigrationVersion", &MIGRATION_VERSION.to_string())?;
    // The signature's exact attribute length is counted before the string is
    // built, the way every text is charged before its escaped copy: a
    // signature past the remaining bound refuses with nothing of it
    // allocated, and the build runs only under a charge that covers it.
    let signature_len = globals_signature_attr_len(&state.globals_sizes, state.globals);
    doc.charge(signature_len)?;
    let signature = build_globals_signature(&state.globals_sizes, state.globals);
    doc.attribute_charged("GlobalsSignature", &signature, signature_len);
    doc.attribute("ApiFingerprint", API_FINGERPRINT)?;
    doc.open_children()?;

    doc.open("Snapshot")?;
    doc.open_children()?;
    let encoded = STANDARD.encode(&blob);
    doc.push_charged(&encoded, encoded_len);
    doc.close("Snapshot")?;

    doc.text_element("Running", if state.running { "True" } else { "False" })?;
    doc.text_element(
        "DoGblInit",
        if state.do_gbl_init { "True" } else { "False" },
    )?;
    doc.text_element("scrpTime", &double_text(state.script_time, &patterns)?)?;
    if state.min_event_delay != 0.0 {
        doc.text_element("mEvtDly", &double_text(state.min_event_delay, &patterns)?)?;
    }

    doc.open("Permissions")?;
    doc.attribute("granter", &state.permissions.granter.to_string())?;
    doc.attribute("mask", &state.permissions.mask.to_string())?;
    doc.close_empty()?;

    if let Some(records) = state.detect {
        doc.open("DetectArray")?;
        if records.is_empty() {
            // The pin creates the element and appends no children for an
            // empty array, and `OuterXml` answers `<DetectArray />` for a
            // childless element — the same branch the queue and the plugins
            // take.
            doc.close_empty()?;
        } else {
            doc.open_children()?;
            for record in records {
                write_detect(&mut doc, record, &patterns)?;
            }
            doc.close("DetectArray")?;
        }
    }

    doc.open("EventQueue")?;
    if state.queue.is_empty() {
        doc.close_empty()?;
    } else {
        doc.open_children()?;
        for event in state.queue {
            doc.open("Event")?;
            doc.attribute("Name", event.name)?;
            if event.params.is_empty() && event.detect.is_empty() {
                // The pin appends no child for empty params and empty
                // detects — `AppendXMLObjectArray` and
                // `AppendXMLDetectArray` loop over nothing
                // (`XMRInstCapture.cs` 158-171) — and `OuterXml` answers the
                // self-closing form for every childless element, the shape
                // the recording's own `<Plugins />` proves. A queued
                // paramless event, a `timer` with nothing behind it, is this
                // shape at the pin.
                doc.close_empty()?;
            } else {
                doc.open_children()?;
                for param in event.params {
                    write_value(&mut doc, "param", param, 1, &patterns)?;
                }
                for record in event.detect {
                    write_detect(&mut doc, record, &patterns)?;
                }
                doc.close("Event")?;
            }
        }
        doc.close("EventQueue")?;
    }

    doc.open("Plugins")?;
    if state.plugins.is_empty() {
        doc.close_empty()?;
    } else {
        doc.open_children()?;
        for plugin in state.plugins {
            write_value(&mut doc, "plugin", plugin, 1, &patterns)?;
        }
        doc.close("Plugins")?;
    }

    doc.text_element("ExperienceKey", &state.experience_key.to_string())?;
    if state.local_heap_use > 0 {
        doc.text_element("LHeapUse", &state.local_heap_use.to_string())?;
    }

    doc.close("ScriptState")?;
    doc.close("State")?;
    Ok(doc.out)
}

/// The default text of one `double` — `scrpTime` and `mEvtDly` are
/// `double.ToString()` (`XMRInstCapture.cs` 115 and 121) — through the
/// `"{0}"` hole the recording proves.
fn double_text(value: f64, patterns: &Patterns) -> Result<String, Failure> {
    render_with(&patterns.default, &[FormatValue::Float(value)])
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod tests {
    use super::{
        DecodeFailure, Failure, LoadFailure, MIGRATE_BYTES, MIGRATION_VERSION, ParamValue,
        SNAPSHOT_FRAMES_ROUTE, STATE_DETECT_RECORDS, STATE_DOC_BYTES, STATE_EVENT_PARAMS,
        STATE_PLUGIN_ENTRIES, STATE_QUEUE_EVENTS, STATE_VALUES, Value, ValueBudget, decode,
        leading_number, load_snapshot, lsl_float, lsl_integer, parse, parse_float_kind,
        parse_int32, quaternion_from_text, scan_for, vector3_from_text,
    };
    use crate::codec::TAG_NULL;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use ferroan_diag::{
        YENGINE_MIGRATE_BYTES, YENGINE_STATE_DETECTS, YENGINE_STATE_DOC_BYTES,
        YENGINE_STATE_PARAMS, YENGINE_STATE_PLUGINS, YENGINE_STATE_QUEUE, YENGINE_STATE_VALUES,
    };
    use uuid::Uuid;

    const GRANTER: &str = "00000000-0000-0000-0000-000000000001";
    const OWNER: &str = "00000000-0000-0000-0000-000000000002";
    const GROUP: &str = "00000000-0000-0000-0000-000000000003";

    /// The children `LoadScriptState` requires besides `<Snapshot>` and
    /// `<Plugins>`; the tests append `<Plugins/>` through [`document`].
    const REQUIRED_HEAD: &str = concat!(
        r#"<Running>True</Running><DoGblInit>False</DoGblInit>"#,
        r#"<Permissions granter="00000000-0000-0000-0000-000000000001" mask="7"/>"#,
    );

    /// The bytes before the frame loop: version, lead byte, ehArgs (null),
    /// doGblInit, stateCode 3, eventCode -1 and the eleven null array slots.
    fn blob_prefix() -> Vec<u8> {
        let mut blob = vec![
            MIGRATION_VERSION,
            16,
            TAG_NULL,
            1,
            3,
            0,
            0,
            0,
            255,
            255,
            255,
            255,
        ];
        blob.extend(std::iter::repeat_n(TAG_NULL, 11));
        blob
    }

    /// A whole stream without frames: the prefix and the empty terminator.
    fn minimal_blob() -> Vec<u8> {
        let mut blob = blob_prefix();
        blob.push(0);
        blob
    }

    /// A stream whose frame loop finds `touch_start`: refused, unread past
    /// the name.
    fn frame_blob() -> Vec<u8> {
        let mut blob = blob_prefix();
        blob.push(b"touch_start".len() as u8);
        blob.extend_from_slice(b"touch_start");
        blob
    }

    /// A stream carrying the pending-new-state-code marker and then the
    /// terminator. The marker is spelled, not imported: the test pins the
    /// constant's text against the pin's own write (`XMRInstAbstract.cs`
    /// 1496-1500), so a drift in the constant reddens this test.
    fn marker_blob() -> Vec<u8> {
        let mut blob = blob_prefix();
        let marker = b"**newStateCode**";
        blob.push(marker.len() as u8);
        blob.extend_from_slice(marker);
        blob.extend_from_slice(&7_i32.to_le_bytes());
        blob.push(0);
        blob
    }

    /// A `.state` file around `body`, the way `GetExecutionState` writes it.
    fn document(snapshot: &[u8], body: &str) -> String {
        format!(
            r#"<ScriptState Engine="YEngine" Asset="asset-1" SourceHash="hash-1" StateSchemaVersion="1" MigrationVersion="12" GlobalsSignature="sig-1" ApiFingerprint="fp-1"><Snapshot>{}</Snapshot>{body}<Plugins/></ScriptState>"#,
            STANDARD.encode(snapshot)
        )
    }

    #[test]
    fn parses_a_minimal_state_file() {
        let blob = minimal_blob();
        let parsed = parse(document(&blob, REQUIRED_HEAD).as_bytes()).unwrap();
        assert_eq!(parsed.asset, "asset-1");
        assert_eq!(parsed.source_hash, "hash-1");
        assert_eq!(parsed.state_schema_version, "1");
        assert_eq!(parsed.migration_version, "12");
        assert_eq!(parsed.globals_signature, "sig-1");
        assert_eq!(parsed.api_fingerprint, "fp-1");
        assert_eq!(parsed.snapshot, blob);
        assert!(parsed.running);
        assert!(!parsed.do_gbl_init);
        assert_eq!(parsed.scrp_time, None);
        assert_eq!(parsed.min_event_delay, None);
        assert_eq!(parsed.permissions.granter, GRANTER.parse::<Uuid>().unwrap());
        assert_eq!(parsed.permissions.mask, 7);
        assert!(parsed.queue.is_empty());
        assert!(parsed.detect.is_empty());
        assert_eq!(parsed.detect_skipped, 0);
        assert!(parsed.plugins.is_empty());
        assert_eq!(parsed.experience_key, None);
        assert_eq!(parsed.local_heap_use, None);
    }

    #[test]
    fn parses_the_getxmlstate_envelope() {
        let blob = minimal_blob();
        let inner = document(&blob, REQUIRED_HEAD);
        let envelope =
            format!(r#"<State Engine="YEngine" UUID="{GRANTER}" Asset="asset-1">{inner}</State>"#);
        let parsed = parse(envelope.as_bytes()).unwrap();
        assert_eq!(parsed.asset, "asset-1");
        assert_eq!(parsed.snapshot, blob);
    }

    #[test]
    fn finds_script_state_below_an_arbitrary_root() {
        let blob = minimal_blob();
        let inner = document(&blob, REQUIRED_HEAD);
        let wrapped = format!("<SavedScriptStates><Entry>{inner}</Entry></SavedScriptStates>");
        let parsed = parse(wrapped.as_bytes()).unwrap();
        assert_eq!(parsed.snapshot, blob);
    }

    #[test]
    fn refuses_a_non_yengine_document() {
        let text = document(&minimal_blob(), REQUIRED_HEAD)
            .replace("Engine=\"YEngine\"", "Engine=\"XEngine\"");
        match parse(text.as_bytes()) {
            Err(Failure::Object(message)) => {
                assert!(message.starts_with("<ScriptState> Engine is"))
            }
            other => panic!("expected the engine refusal, got {other:?}"),
        }
        match load_snapshot(Uuid::nil(), text.as_bytes()) {
            Err(LoadFailure::NotSnapshot { reason }) => assert!(reason.contains("XEngine")),
            other => panic!("expected NotSnapshot, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_engine_attribute_is_not_a_snapshot() {
        let text = document(&minimal_blob(), REQUIRED_HEAD).replace(" Engine=\"YEngine\"", "");
        match load_snapshot(Uuid::nil(), text.as_bytes()) {
            Err(LoadFailure::NotSnapshot { reason }) => {
                assert!(reason.contains("Engine is \"\""))
            }
            other => panic!("expected NotSnapshot, got {other:?}"),
        }
    }

    #[test]
    fn refuses_a_document_without_script_state() {
        match load_snapshot(Uuid::nil(), br#"<State Engine="YEngine"/>"#) {
            Err(LoadFailure::NotSnapshot { reason }) => {
                assert_eq!(reason, "no <ScriptState> tag")
            }
            other => panic!("expected NotSnapshot, got {other:?}"),
        }
    }

    #[test]
    fn refuses_malformed_xml() {
        match load_snapshot(Uuid::nil(), b"<ScriptState>") {
            Err(LoadFailure::Malformed(_)) => {}
            other => panic!("expected Malformed, got {other:?}"),
        }
    }

    #[test]
    fn missing_required_children_fail_the_load() {
        let b64 = STANDARD.encode(minimal_blob());
        let cases = [
            (
                format!(
                    r#"<ScriptState Engine="YEngine"><Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="7"/><Plugins/></ScriptState>"#
                ),
                "Snapshot",
            ),
            (
                format!(
                    r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="7"/><Plugins/></ScriptState>"#
                ),
                "Running",
            ),
            (
                format!(
                    r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><Running>True</Running><Permissions granter="{GRANTER}" mask="7"/><Plugins/></ScriptState>"#
                ),
                "DoGblInit",
            ),
            (
                format!(
                    r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><Running>True</Running><DoGblInit>False</DoGblInit><Plugins/></ScriptState>"#
                ),
                "Permissions",
            ),
            (
                format!(
                    r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="7"/></ScriptState>"#
                ),
                "Plugins",
            ),
        ];
        for (xml, name) in cases {
            match parse(xml.as_bytes()) {
                Err(Failure::Object(message)) => assert!(
                    message.contains(&format!("missing <{name}> node")),
                    "expected the missing <{name}> node, got {message:?}"
                ),
                other => panic!("expected a missing <{name}> node, got {other:?}"),
            }
        }
    }

    #[test]
    fn refuses_bad_base64() {
        let text = format!(
            r#"<ScriptState Engine="YEngine"><Snapshot>!!!!</Snapshot>{REQUIRED_HEAD}<Plugins/></ScriptState>"#
        );
        match parse(text.as_bytes()) {
            Err(Failure::Object(message)) => assert!(message.contains("not base64")),
            other => panic!("expected the base64 refusal, got {other:?}"),
        }
    }

    #[test]
    fn flags_are_case_insensitive_booleans() {
        let blob = minimal_blob();
        let body = r#"<Running>false</Running><DoGblInit>FALSE</DoGblInit><Permissions granter="00000000-0000-0000-0000-000000000001" mask="7"/>"#;
        let parsed = parse(document(&blob, body).as_bytes()).unwrap();
        assert!(!parsed.running);
        assert!(!parsed.do_gbl_init);

        let body = r#"<Running>yes</Running><DoGblInit>False</DoGblInit><Permissions granter="00000000-0000-0000-0000-000000000001" mask="7"/>"#;
        assert!(matches!(
            parse(document(&blob, body).as_bytes()),
            Err(Failure::Object(_))
        ));
    }

    #[test]
    fn scrp_time_is_guarded_and_m_evt_dly_is_not() {
        let blob = minimal_blob();
        let text = document(
            &blob,
            &format!("{REQUIRED_HEAD}<scrpTime>1234.5</scrpTime><mEvtDly>0.25</mEvtDly>"),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, Some(1234.5));
        assert_eq!(parsed.min_event_delay, Some(0.25));

        // The pin's guarded TryParse ignores a malformed scrpTime...
        let text = document(&blob, &format!("{REQUIRED_HEAD}<scrpTime>abc</scrpTime>"));
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, None);
        // ...and its Double.Parse fails the load on a malformed mEvtDly.
        let text = document(&blob, &format!("{REQUIRED_HEAD}<mEvtDly>xyz</mEvtDly>"));
        assert!(matches!(parse(text.as_bytes()), Err(Failure::Object(_))));
    }

    #[test]
    fn parses_grouped_timer_and_delay_texts() {
        let blob = minimal_blob();
        // The pin reads both texts with the default-style overloads, which
        // accept `NumberStyles.AllowThousands`: `1,234.5` is 1234.5 there.
        let text = document(
            &blob,
            &format!("{REQUIRED_HEAD}<scrpTime>1,234.5</scrpTime><mEvtDly>1,234.5</mEvtDly>"),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, Some(1234.5));
        assert_eq!(parsed.min_event_delay, Some(1234.5));

        // The measured rule's leading comma still fails: the load fails on the
        // mEvtDly, and the guarded scrpTime stays `None`.
        let text = document(&blob, &format!("{REQUIRED_HEAD}<mEvtDly>,234.5</mEvtDly>"));
        assert!(matches!(parse(text.as_bytes()), Err(Failure::Object(_))));
        let text = document(
            &blob,
            &format!("{REQUIRED_HEAD}<scrpTime>,234.5</scrpTime>"),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, None);
    }

    #[test]
    fn permissions_reject_bad_texts() {
        let b64 = STANDARD.encode(minimal_blob());
        for granter in ["zz", "", "00000000-0000-0000-0000-00000000000"] {
            let text = format!(
                r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{granter}" mask="7"/><Plugins/></ScriptState>"#
            );
            assert!(
                matches!(parse(text.as_bytes()), Err(Failure::Object(_))),
                "granter {granter:?} must fail"
            );
        }
        for mask in ["abc", "", "2147483648"] {
            let text = format!(
                r#"<ScriptState Engine="YEngine"><Snapshot>{b64}</Snapshot><Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="{mask}"/><Plugins/></ScriptState>"#
            );
            assert!(
                matches!(parse(text.as_bytes()), Err(Failure::Object(_))),
                "mask {mask:?} must fail"
            );
        }
    }

    #[test]
    fn experience_key_and_lheap_use() {
        let blob = minimal_blob();
        let text = document(
            &blob,
            &format!(
                "{REQUIRED_HEAD}<ExperienceKey>{GRANTER}</ExperienceKey><LHeapUse>4096</LHeapUse>"
            ),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(
            parsed.experience_key,
            Some(GRANTER.parse::<Uuid>().unwrap())
        );
        assert_eq!(parsed.local_heap_use, Some(4096));

        let text = document(
            &blob,
            &format!("{REQUIRED_HEAD}<ExperienceKey>zz</ExperienceKey>"),
        );
        assert!(matches!(parse(text.as_bytes()), Err(Failure::Object(_))));
        let text = document(&blob, &format!("{REQUIRED_HEAD}<LHeapUse>abc</LHeapUse>"));
        assert!(matches!(parse(text.as_bytes()), Err(Failure::Object(_))));
    }

    #[test]
    fn parses_queue_events_with_every_typed_value() {
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="touch_start"><param type="System.Int32">42</param><param type="System.Int64">9000000000</param><param type="System.Double">1.5</param><param type="System.Single">2.5</param><param type="System.String">hi</param><param type="System.Boolean">True</param><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger">0x1F</param><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat">1.25</param><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString">txt</param><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3">&lt;1, 2, 3&gt;</param><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion">&lt;1, 0, 0, 0&gt;</param><param type="OpenMetaverse.UUID">{GRANTER}</param><param type="System.Decimal">7</param></Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.queue.len(), 1);
        let event = &parsed.queue[0];
        assert_eq!(event.name, "touch_start");
        assert_eq!(event.params.len(), 13);
        assert_eq!(event.params[0], ParamValue::Integer(42));
        assert_eq!(event.params[1], ParamValue::Long(9_000_000_000));
        assert_eq!(event.params[2], ParamValue::Float(1.5));
        assert_eq!(event.params[3], ParamValue::Single(2.5));
        assert_eq!(event.params[4], ParamValue::Text("hi".to_string()));
        assert_eq!(event.params[5], ParamValue::Bool(true));
        assert_eq!(event.params[6], ParamValue::Integer(31));
        assert_eq!(event.params[7], ParamValue::Float(1.25));
        assert_eq!(event.params[8], ParamValue::Text("txt".to_string()));
        assert_eq!(event.params[9], ParamValue::Vector([1.0, 2.0, 3.0]));
        assert_eq!(event.params[10], ParamValue::Rotation([1.0, 0.0, 0.0, 0.0]));
        assert_eq!(event.params[11], ParamValue::Uuid(GRANTER.parse().unwrap()));
        // Outside the allow-list: the pin answers null and the variable
        // takes its default.
        assert_eq!(event.params[12], ParamValue::Null);
        assert!(event.detect.is_empty());
        assert_eq!(event.detect_skipped, 0);
    }

    #[test]
    fn an_event_without_a_name_carries_the_empty_name() {
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event><param type="System.String">x</param></Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.queue[0].name, "");
    }

    #[test]
    fn typed_value_type_rules() {
        // A missing type attribute: the pin dereferences a null XmlNode and
        // the whole document fails.
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param>42</param></Event></EventQueue>"#
        );
        assert!(matches!(
            parse(document(&minimal_blob(), &body).as_bytes()),
            Err(Failure::Object(_))
        ));
        // The qualified list type resolves and is on the allow-list, but
        // `list` has no string constructor: the pin's Activator throws
        // MissingMethodException and the whole document fails.
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="OpenSim.Region.ScriptEngine.Shared.LSL_Types+list">1;2</param></Event></EventQueue>"#
        );
        assert!(matches!(
            parse(document(&minimal_blob(), &body).as_bytes()),
            Err(Failure::Object(_))
        ));
    }

    #[test]
    fn a_uuid_param_that_does_not_parse_is_the_zero_key() {
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="OpenMetaverse.UUID">not-a-uuid</param></Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.queue[0].params[0], ParamValue::Uuid(Uuid::nil()));
    }

    #[test]
    fn uuid_field_reads_match_the_pin_s_parse_and_constructor() {
        // `<ExperienceKey>`: the pin's `UUID.Parse` (`XMRInstCtor.cs`
        // 697-699) skips leading U+0020 only and ignores everything after
        // the first 36 or 32 characters (`UUID.cs` 642-666 at the pinned
        // `a3596616`); the granter attribute's `new UUID` (714) reads by the
        // same rule (`UUID.cs` 92-118).
        let body = format!(r#"{REQUIRED_HEAD}<ExperienceKey>{GRANTER}xyz</ExperienceKey>"#);
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(
            parsed.experience_key,
            Some(GRANTER.parse::<Uuid>().unwrap())
        );

        let body = format!(r#"{REQUIRED_HEAD}<ExperienceKey>  {GRANTER}  </ExperienceKey>"#);
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(
            parsed.experience_key,
            Some(GRANTER.parse::<Uuid>().unwrap())
        );

        // A leading tab throws in the pin: only U+0020 is skipped.
        let body = format!("{REQUIRED_HEAD}<ExperienceKey>\t{GRANTER}</ExperienceKey>");
        assert!(matches!(
            parse(document(&minimal_blob(), &body).as_bytes()),
            Err(Failure::Object(_))
        ));

        // The granter attribute's tail: the pin's `new UUID` ignores it.
        let body = format!(
            r#"<Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}xyz" mask="7"/>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.permissions.granter, GRANTER.parse::<Uuid>().unwrap());
    }

    #[test]
    fn heap_and_uuid_param_reads_match_the_pin_s_white_sets() {
        // `<LHeapUse>`: the pin's `int.Parse` (`XMRInstCtor.cs` 701-703)
        // trims U+0009 through U+000D and space only, measured on .NET 10 —
        // a no-break space throws.
        let nbsp = '\u{A0}';
        let body = format!("{REQUIRED_HEAD}<LHeapUse>{nbsp}5</LHeapUse>");
        assert!(matches!(
            parse(document(&minimal_blob(), &body).as_bytes()),
            Err(Failure::Object(_))
        ));
        // A tab is in the pin's set and parses.
        let body = format!("{REQUIRED_HEAD}<LHeapUse>\t5</LHeapUse>");
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.local_heap_use, Some(5));

        // The queued UUID parameter: `UUID.TryParse` skips leading U+0020
        // only and requires spaces after the body, so a tab- or
        // no-break-space-leading text and a text carrying a tail answer the
        // zero key.
        for text in [
            format!("\t{GRANTER}"),
            format!("{nbsp}{GRANTER}"),
            format!("{GRANTER}xyz"),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="OpenMetaverse.UUID">{text}</param></Event></EventQueue>"#
            );
            let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
            assert_eq!(
                parsed.queue[0].params[0],
                ParamValue::Uuid(Uuid::nil()),
                "{text:?} must answer the zero key"
            );
        }
        // Spaces are skipped and allowed after the body: the text parses.
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="OpenMetaverse.UUID"> {GRANTER} </param></Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(
            parsed.queue[0].params[0],
            ParamValue::Uuid(GRANTER.parse::<Uuid>().unwrap())
        );
    }

    /// The round-6 probe (runtime 10.0.14, en-US, recorded 2026-12-14): the
    /// `System.Boolean` parameter reaches `bool.Parse` through
    /// `Convert.ChangeType` (`XMRInstCtor.cs` 1332-1364), whose trim set is
    /// the Unicode white set plus NULs on both ends, repeated and mixed — a
    /// NUL-padded word reads on either end, in any count and interleaved
    /// with white, while an interior NUL throws. The `<Running>` and
    /// `<DoGblInit>` flags reach the same method (`XMRInstCtor.cs`
    /// 646-650); the white set alone is what
    /// `fixtures/experience/whitespace.json` records.
    #[test]
    fn boolean_reads_take_the_measured_trim_set_and_nuls() {
        let nul = char::from(0u8);
        let nbsp = '\u{A0}';
        for (text, expected) in [
            (format!("{nbsp}true{nbsp}"), true),
            (format!("true{nul}"), true),
            (format!("{nul}false"), false),
            (format!("true{nul}{nbsp}"), true),
            (format!("{nul}{nul}true"), true),
            (format!("{nbsp}TRUE{nbsp}"), true),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Boolean">{text}</param></Event></EventQueue>"#
            );
            let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
            assert_eq!(
                parsed.queue[0].params[0],
                ParamValue::Bool(expected),
                "{text:?} must read {expected}"
            );
        }
        // The interior stays exact and the two words stay the only words.
        for text in [
            format!("t{nul}rue"),
            format!("{nbsp}yes{nbsp}"),
            "1".to_string(),
            String::new(),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Boolean">{text}</param></Event></EventQueue>"#
            );
            assert!(
                matches!(
                    parse(document(&minimal_blob(), &body).as_bytes()),
                    Err(Failure::Object(_))
                ),
                "{text:?} must fail the load"
            );
        }
        // The flags read the same way: a NUL-padded `<Running>` loads.
        let head = format!(
            r#"<Running>True{nul}</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="7"/>"#
        );
        let parsed = parse(document(&minimal_blob(), &head).as_bytes()).unwrap();
        assert!(parsed.running);
    }

    /// The round-6 probe: `System.Single` reads through
    /// `Convert.ChangeType(text, typeof(float))` (`XMRInstCtor.cs`
    /// 1332-1364), and the runtime parses the decimal once at float width —
    /// the text one part in 1e17 above the f32 midpoint reads the bit above
    /// the midpoint, where an f64 route lands on the midpoint and ties to
    /// even — saturates past the range to the runtime's infinities and
    /// zeroes instead of refusing, reads the en-US group separators, drops
    /// trailing NULs, and reads the `nan` word and the culture's infinity
    /// symbol at the runtime's bits (the symbol's spelling is recorded by
    /// the Q73 probe; the NaN bits by this round's).
    #[test]
    fn single_param_rounds_once_at_float_width() {
        let nul = char::from(0u8);
        let nbsp = '\u{A0}';
        let inf = '\u{221E}';
        let rows: Vec<(String, u32)> = vec![
            ("1.000000059604644785390625".to_string(), 0x3F80_0001),
            ("1.000000059604644775390625".to_string(), 0x3F80_0000),
            ("1e40".to_string(), 0x7F80_0000),
            ("1e400".to_string(), 0x7F80_0000),
            ("3.4028235e38".to_string(), 0x7F7F_FFFF),
            ("3.4028236e38".to_string(), 0x7F80_0000),
            ("1e-400".to_string(), 0x0000_0000),
            ("1e-45".to_string(), 0x0000_0001),
            ("5e-46".to_string(), 0x0000_0000),
            ("1,000".to_string(), 0x447A_0000),
            ("12,345.678e1".to_string(), 0x47F1_2064),
            ("-0.0".to_string(), 0x8000_0000),
            ("nan".to_string(), 0xFFC0_0000),
            (format!("12{nul}"), 0x4140_0000),
            (format!(" 12{nul}"), 0x4140_0000),
            (inf.to_string(), 0x7F80_0000),
            (format!("-{inf}"), 0xFF80_0000),
            // The no-break-space-padded symbol: the Q73 probe records it
            // reading at the infinity bits, and the special-word fallback
            // trims the full Unicode white set to get there.
            (format!("{nbsp}{inf}"), 0x7F80_0000),
        ];
        for (text, bits) in rows {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Single">{text}</param></Event></EventQueue>"#
            );
            let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
            match &parsed.queue[0].params[0] {
                ParamValue::Single(value) => assert_eq!(
                    value.to_bits(),
                    bits,
                    "{text:?} must read the bits {bits:#010X}"
                ),
                other => panic!("{text:?} must read a Single, got {other:?}"),
            }
        }
        // The refused spellings fail the whole load, as the probe's
        // FormatException rows do: a misplaced group separator, the
        // no-break space the numeric white set refuses, the NUL placements
        // the parser refuses, the sign-then-space text and the ASCII
        // infinity family.
        for text in [
            "1.2,3".to_string(),
            "1e1,2".to_string(),
            format!("{nbsp}12"),
            format!("{nul}12"),
            format!("12{nul}\t"),
            format!("12{nul} "),
            "+ 12".to_string(),
            "inf".to_string(),
            "Infinity".to_string(),
            format!("nan{nul}"),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Single">{text}</param></Event></EventQueue>"#
            );
            assert!(
                matches!(
                    parse(document(&minimal_blob(), &body).as_bytes()),
                    Err(Failure::Object(_))
                ),
                "{text:?} must fail the load"
            );
        }
    }

    /// The round-6 probe: every numeric conversion in the load shares the
    /// runtime's parser — `Convert.ChangeType` for the typed parameters and
    /// `Double.TryParse`/`Double.Parse` for the guarded timer and the delay
    /// — and its grammar is the measured one: the en-US group separators in
    /// the integer portion only, trailing NULs, the numeric white set, and
    /// the special words on the Unicode-trimmed text (the no-break-space-
    /// padded `NaN` reads at the runtime's bits, as `docs/found/Q73.md`
    /// records for the same grammar at single width, while a NUL-padded
    /// spelling throws).
    #[test]
    fn numeric_reads_take_the_runtime_s_grammar() {
        let nul = char::from(0u8);
        let nbsp = '\u{A0}';
        let inf = '\u{221E}';
        // The double parameter reads at its own width: the group spellings
        // at the bits the probe records, the sign of a negative zero kept,
        // the overflow saturating, and the special words at the runtime's
        // NaN and infinity bits.
        for (text, bits) in [
            ("1,23".to_string(), 0x405E_C000_0000_0000u64),
            ("1024,".to_string(), 0x4090_0000_0000_0000),
            ("0.1".to_string(), 0x3FB9_9999_9999_999A),
            ("-0.0".to_string(), 0x8000_0000_0000_0000),
            ("1e400".to_string(), 0x7FF0_0000_0000_0000),
            ("nan".to_string(), 0xFFF8_0000_0000_0000),
            (format!("12{nul}"), 0x4028_0000_0000_0000),
            (format!("{nbsp}NaN{nbsp}"), 0xFFF8_0000_0000_0000),
            (inf.to_string(), 0x7FF0_0000_0000_0000),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Double">{text}</param></Event></EventQueue>"#
            );
            let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
            match &parsed.queue[0].params[0] {
                ParamValue::Float(value) => assert_eq!(
                    value.to_bits(),
                    bits,
                    "{text:?} must read the bits {bits:#018X}"
                ),
                other => panic!("{text:?} must read a Float, got {other:?}"),
            }
        }
        // The refused spellings fail the whole load.
        for text in [
            "1.2,3".to_string(),
            "1e1,2".to_string(),
            format!("{nbsp}12"),
            format!("{nul}12"),
            format!("12{nul}\t"),
            format!("12{nul} "),
            "+ 12".to_string(),
            "inf".to_string(),
            "Infinity".to_string(),
            format!("nan{nul}"),
        ] {
            let body = format!(
                r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="System.Double">{text}</param></Event></EventQueue>"#
            );
            assert!(
                matches!(
                    parse(document(&minimal_blob(), &body).as_bytes()),
                    Err(Failure::Object(_))
                ),
                "{text:?} must fail the load"
            );
        }
        // The guarded timer ignores a malformed text and keeps a NUL-padded
        // one; the delay fails the load on the malformed text.
        let body = format!("{REQUIRED_HEAD}<scrpTime>12{nul}</scrpTime>");
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, Some(12.0));
        let body = format!("{REQUIRED_HEAD}<scrpTime>1.2,3</scrpTime>");
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.scrp_time, None);
        let body = format!("{REQUIRED_HEAD}<scrpTime>{nbsp}NaN{nbsp}</scrpTime>");
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(
            parsed.scrp_time.map(f64::to_bits),
            Some(0xFFF8_0000_0000_0000)
        );
        let body = format!("{REQUIRED_HEAD}<mEvtDly>12{nul}</mEvtDly>");
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.min_event_delay, Some(12.0));
        let body = format!("{REQUIRED_HEAD}<mEvtDly>1.2,3</mEvtDly>");
        assert!(matches!(
            parse(document(&minimal_blob(), &body).as_bytes()),
            Err(Failure::Object(_))
        ));
    }

    #[test]
    fn list_items_nest() {
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="e"><param type="list"><item type="System.Int32">1</item><item type="list"><item type="System.String">in</item></item></param></Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        match &parsed.queue[0].params[0] {
            ParamValue::List(outer) => {
                assert_eq!(outer.len(), 2);
                assert_eq!(outer[0], ParamValue::Integer(1));
                match &outer[1] {
                    ParamValue::List(inner) => {
                        assert_eq!(inner, &[ParamValue::Text("in".to_string())])
                    }
                    other => panic!("expected a nested list, got {other:?}"),
                }
            }
            other => panic!("expected a list, got {other:?}"),
        }
    }

    #[test]
    fn detect_records_are_kept_or_skipped() {
        let good = format!(
            r#"<DetectParams key="{GRANTER}" pos="&lt;0, 0, 0&gt;" linkNum="1" group="{GROUP}" name="obj" owner="{OWNER}" position="&lt;256, 128, 30&gt;" rotation="&lt;0, 0, 0, 1&gt;" type="35" velocity="&lt;1.5, 0, 0&gt;"/>"#
        );
        // Missing one attribute: the pin throws on the null XmlNode.
        let missing = r#"<DetectParams pos="&lt;0, 0, 0&gt;" linkNum="1" group="00000000-0000-0000-0000-000000000003" name="obj" owner="00000000-0000-0000-0000-000000000002" position="&lt;0, 0, 0&gt;" rotation="&lt;0, 0, 0, 1&gt;" type="1" velocity="&lt;0, 0, 0&gt;"/>"#;
        // A UUID that does not parse.
        let bad_uuid = good.replace(&format!("key=\"{GRANTER}\""), "key=\"zz\"");
        // An integer that does not parse.
        let bad_int = good.replace("linkNum=\"1\"", "linkNum=\"abc\"");
        // A vector whose text ends at its separator: the constructor throws.
        let throw_text = good.replace("position=\"&lt;256, 128, 30&gt;\"", "position=\"12,3,\"");
        // A UUID carrying a tail: the pin reads the record's UUIDs with
        // `new UUID`, which ignores everything after the first 36 or 32
        // characters (`UUID.cs` 92-118 at the pinned `a3596616`;
        // `XMRInstCtor.cs` 1284-1286), so the pin keeps this record.
        let tailed = good.replace(
            &format!("key=\"{GRANTER}\""),
            &format!("key=\"{GRANTER}xyz\""),
        );
        assert!(bad_uuid != good && bad_int != good && throw_text != good && tailed != good);

        let array = format!(
            "<DetectArray>{good}{tailed}{missing}{bad_uuid}{bad_int}{throw_text}</DetectArray>"
        );
        let text = document(&minimal_blob(), &format!("{REQUIRED_HEAD}{array}"));
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.detect.len(), 2);
        assert_eq!(parsed.detect_skipped, 4);
        let record = &parsed.detect[0];
        assert_eq!(record.key, GRANTER.parse::<Uuid>().unwrap());
        assert_eq!(record.offset_pos, [0.0, 0.0, 0.0]);
        assert_eq!(record.link_num, 1);
        assert_eq!(record.group, GROUP.parse::<Uuid>().unwrap());
        assert_eq!(record.name, "obj");
        assert_eq!(record.owner, OWNER.parse::<Uuid>().unwrap());
        assert_eq!(record.position, [256.0, 128.0, 30.0]);
        assert_eq!(record.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(record.kind, 35);
        assert_eq!(record.velocity, [1.5, 0.0, 0.0]);
        // The tailed record: the constructor read GRANTER and ignored the tail.
        assert_eq!(parsed.detect[1].key, GRANTER.parse::<Uuid>().unwrap());
    }

    #[test]
    fn an_event_carries_its_own_detect_records() {
        let record = format!(
            r#"<DetectParams key="{GRANTER}" pos="&lt;0, 0, 0&gt;" linkNum="0" group="{GROUP}" name="n" owner="{OWNER}" position="&lt;0, 0, 0&gt;" rotation="&lt;0, 0, 0, 1&gt;" type="1" velocity="&lt;0, 0, 0&gt;"/>"#
        );
        let body = format!(
            r#"{REQUIRED_HEAD}<EventQueue><Event Name="touch"><DetectParams/>{record}</Event></EventQueue>"#
        );
        let parsed = parse(document(&minimal_blob(), &body).as_bytes()).unwrap();
        assert_eq!(parsed.queue[0].detect.len(), 1);
        // The empty record is skipped, not failed: the pin's per-record
        // catch keeps the run going.
        assert_eq!(parsed.queue[0].detect_skipped, 1);
    }

    #[test]
    fn the_queue_bound_refuses_one_past() {
        let text = document(
            &minimal_blob(),
            &format!("{REQUIRED_HEAD}{}", queue_xml(STATE_QUEUE_EVENTS as usize)),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.queue.len(), STATE_QUEUE_EVENTS as usize);

        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                queue_xml(STATE_QUEUE_EVENTS as usize + 1)
            ),
        );
        assert!(matches!(
            parse(text.as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_STATE_QUEUE
            })
        ));
    }

    fn queue_xml(events: usize) -> String {
        let mut out = String::from("<EventQueue>");
        for index in 0..events {
            out.push_str(&format!(r#"<Event Name="e{index}"/>"#));
        }
        out.push_str("</EventQueue>");
        out
    }

    #[test]
    fn the_detect_bound_counts_skipped_records() {
        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                detects_xml(STATE_DETECT_RECORDS as usize)
            ),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.detect.len(), 0);
        assert_eq!(parsed.detect_skipped, STATE_DETECT_RECORDS);

        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                detects_xml(STATE_DETECT_RECORDS as usize + 1)
            ),
        );
        assert!(matches!(
            parse(text.as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_STATE_DETECTS
            })
        ));
    }

    fn detects_xml(records: usize) -> String {
        let mut out = String::from("<DetectArray>");
        for _ in 0..records {
            out.push_str("<DetectParams/>");
        }
        out.push_str("</DetectArray>");
        out
    }

    #[test]
    fn the_param_bound_refuses_one_past() {
        let text = document(
            &minimal_blob(),
            &format!("{REQUIRED_HEAD}{}", params_xml(STATE_EVENT_PARAMS as usize)),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.queue[0].params.len(), STATE_EVENT_PARAMS as usize);

        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                params_xml(STATE_EVENT_PARAMS as usize + 1)
            ),
        );
        assert!(matches!(
            parse(text.as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_STATE_PARAMS
            })
        ));
    }

    fn params_xml(params: usize) -> String {
        let mut out = String::from(r#"<EventQueue><Event Name="e">"#);
        for _ in 0..params {
            out.push_str(r#"<param type="System.String">x</param>"#);
        }
        out.push_str("</Event></EventQueue>");
        out
    }

    #[test]
    fn the_plugin_bound_refuses_one_past() {
        // The body's own <Plugins> comes first in document order, so it is
        // the one `required` finds; the empty one `document` appends is
        // never read, as the pin's named lookup ignores it too.
        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                plugins_xml(STATE_PLUGIN_ENTRIES as usize)
            ),
        );
        let parsed = parse(text.as_bytes()).unwrap();
        assert_eq!(parsed.plugins.len(), STATE_PLUGIN_ENTRIES as usize);

        let text = document(
            &minimal_blob(),
            &format!(
                "{REQUIRED_HEAD}{}",
                plugins_xml(STATE_PLUGIN_ENTRIES as usize + 1)
            ),
        );
        assert!(matches!(
            parse(text.as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_STATE_PLUGINS
            })
        ));
    }

    fn plugins_xml(entries: usize) -> String {
        let mut out = String::from("<Plugins>");
        for _ in 0..entries {
            out.push_str(r#"<plugin type="System.String">x</plugin>"#);
        }
        out.push_str("</Plugins>");
        out
    }

    #[test]
    fn the_value_budget_refuses_one_past_the_cap() {
        let mut budget = ValueBudget::new();
        for _ in 0..STATE_VALUES {
            budget.charge().unwrap();
        }
        assert!(matches!(
            budget.charge(),
            Err(Failure::Limit {
                id: YENGINE_STATE_VALUES
            })
        ));
    }

    #[test]
    fn the_value_bound_is_reachable_and_charged_per_item() {
        // One list parameter whose items carry the document past the cap:
        // the parameter itself is one charge and every item is one more, so
        // the cap holds at STATE_VALUES - 1 items and refuses at
        // STATE_VALUES. Every value is at least one element and the smallest
        // valid one is 16 bytes, so the one-past document is about 4.2 MB —
        // inside STATE_DOC_BYTES, which is what makes this bound reachable
        // at all.
        let at_cap = list_param_xml((STATE_VALUES - 1) as usize);
        let text = document(&minimal_blob(), &format!("{REQUIRED_HEAD}{at_cap}"));
        let parsed = parse(text.as_bytes()).unwrap();
        match &parsed.queue[0].params[0] {
            ParamValue::List(items) => {
                assert_eq!(items.len(), (STATE_VALUES - 1) as usize)
            }
            other => panic!("expected a list, got {other:?}"),
        }

        let one_past = list_param_xml(STATE_VALUES as usize);
        let text = document(&minimal_blob(), &format!("{REQUIRED_HEAD}{one_past}"));
        assert!(matches!(
            parse(text.as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_STATE_VALUES
            })
        ));
    }

    fn list_param_xml(items: usize) -> String {
        let mut out = String::from(r#"<EventQueue><Event Name="e"><param type="list">"#);
        for _ in 0..items {
            out.push_str(r#"<item type="i"/>"#);
        }
        out.push_str("</param></Event></EventQueue>");
        out
    }

    #[test]
    fn the_document_bound_refuses_before_parsing() {
        let document_bytes = vec![b'a'; STATE_DOC_BYTES as usize + 1];
        assert!(matches!(
            parse(&document_bytes),
            Err(Failure::Limit {
                id: YENGINE_STATE_DOC_BYTES
            })
        ));
    }

    #[test]
    fn the_snapshot_bound_refuses_one_past_the_cap() {
        // The wrapper charges the decoded length before it allocates: a
        // `<Snapshot>` whose base64 decodes to more than the migration
        // codec's cap is refused under that cap's id, and the charge routes
        // through ferroan-diag like the other bounds. The base64 text sits
        // inside the document bound (11,184,812 characters of the 16 MB cap).
        let at_cap = STANDARD.encode(vec![0u8; MIGRATE_BYTES as usize]);
        // Exactly the cap: the bound allows it, and the blob itself fails
        // later — zeros are no stream — but under no limit id.
        assert!(!matches!(
            parse(snapshot_document(&at_cap).as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_MIGRATE_BYTES
            })
        ));
        // One byte past: the charge refuses before any allocation.
        let over = STANDARD.encode(vec![0u8; MIGRATE_BYTES as usize + 1]);
        assert!(matches!(
            parse(snapshot_document(&over).as_bytes()),
            Err(Failure::Limit {
                id: YENGINE_MIGRATE_BYTES
            })
        ));
    }

    /// A document whose `<Snapshot>` is the given base64 text.
    fn snapshot_document(snapshot_b64: &str) -> String {
        format!(
            r#"<ScriptState Engine="YEngine"><Snapshot>{snapshot_b64}</Snapshot><Running>True</Running><DoGblInit>False</DoGblInit><Permissions granter="{GRANTER}" mask="7"/><Plugins/></ScriptState>"#
        )
    }

    #[test]
    fn decodes_a_minimal_blob() {
        let handler = decode(&minimal_blob()).unwrap();
        assert_eq!(handler.migration_version, MIGRATION_VERSION);
        assert!(handler.do_gbl_init);
        assert_eq!(handler.state_code, 3);
        assert_eq!(handler.event_code, -1);
        assert_eq!(handler.new_state_code, None);
        assert!(matches!(handler.eh_args(), Value::Null));
        let text = format!("{handler:?}");
        assert!(text.contains("HandlerState"));
    }

    #[test]
    fn decode_refuses_at_the_first_frame() {
        assert!(matches!(decode(&frame_blob()), Err(DecodeFailure::Frames)));
        // The refusal is terminal: the frame's call number and array are
        // not read, so garbage after the function name changes nothing.
        let mut blob = frame_blob();
        blob.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        assert!(matches!(decode(&blob), Err(DecodeFailure::Frames)));
    }

    #[test]
    fn decode_reads_the_new_state_code_marker() {
        let handler = decode(&marker_blob()).unwrap();
        assert_eq!(handler.new_state_code, Some(7));
        assert_eq!(handler.state_code, 3);
    }

    #[test]
    fn decode_refuses_trailing_bytes() {
        let mut blob = minimal_blob();
        blob.push(0);
        match decode(&blob) {
            Err(DecodeFailure::Failure(Failure::Object(message))) => {
                assert_eq!(message, "trailing")
            }
            other => panic!("expected the trailing refusal, got {other:?}"),
        }
    }

    #[test]
    fn decode_refuses_a_truncated_stream() {
        let blob = minimal_blob();
        let truncated = blob[..blob.len() - 1].to_vec();
        assert!(matches!(
            decode(&truncated),
            Err(DecodeFailure::Failure(Failure::Object(_)))
        ));
        let truncated = blob[..12].to_vec();
        assert!(matches!(
            decode(&truncated),
            Err(DecodeFailure::Failure(Failure::Object(_)))
        ));
    }

    #[test]
    fn a_foreign_migration_version_warns_and_reads() {
        let mut blob = minimal_blob();
        blob[0] = 13;
        let text = document(&blob, REQUIRED_HEAD);
        let loaded = load_snapshot(Uuid::nil(), text.as_bytes()).unwrap();
        assert_eq!(loaded.handler.migration_version, 13);
        assert_eq!(loaded.document.snapshot, blob);
    }

    #[test]
    fn load_snapshot_reads_a_clean_document() {
        let blob = minimal_blob();
        let text = document(
            &blob,
            &format!("{REQUIRED_HEAD}<EventQueue><Event Name=\"e\"/></EventQueue>"),
        );
        let item = Uuid::nil();
        let loaded = load_snapshot(item, text.as_bytes()).unwrap();
        assert_eq!(loaded.document.snapshot, blob);
        assert_eq!(loaded.document.queue.len(), 1);
        assert_eq!(loaded.handler.state_code, 3);
        assert_eq!(loaded.handler.event_code, -1);
    }

    #[test]
    fn the_frame_refusal_names_the_item() {
        let item = Uuid::parse_str("00000000-0000-0000-0000-0000000000ff").unwrap();
        let text = document(&frame_blob(), REQUIRED_HEAD);
        match load_snapshot(item, text.as_bytes()) {
            Err(LoadFailure::Frames(refusal)) => {
                assert_eq!(refusal.item, item);
                assert_eq!(refusal.route, SNAPSHOT_FRAMES_ROUTE);
                assert!(refusal.message.contains(&item.to_string()));
                assert!(refusal.message.contains("stack-frames"));
                assert!(refusal.message.contains("not reset"));
                assert!(refusal.message.contains("not started empty"));
            }
            other => panic!("expected Frames, got {other:?}"),
        }
    }

    #[test]
    fn vector3_text_translation() {
        // The plain form and the angle-bracket form both read.
        assert_eq!(vector3_from_text("<1, 2, 3>").unwrap(), [1.0, 2.0, 3.0]);
        assert_eq!(vector3_from_text("1, 2, 3").unwrap(), [1.0, 2.0, 3.0]);
        // Fewer than five characters: the zero vector.
        assert_eq!(vector3_from_text("1,2").unwrap(), [0.0; 3]);
        assert_eq!(vector3_from_text("").unwrap(), [0.0; 3]);
        // A field that does not parse zeroes the whole vector.
        assert_eq!(vector3_from_text("a, 2, 3").unwrap(), [0.0; 3]);
        // No separator at all: the first scan runs to the end and the guard
        // catches it.
        assert_eq!(vector3_from_text("12345").unwrap(), [0.0; 3]);
        // Negative and fractional fields.
        assert_eq!(vector3_from_text("-1.5, 2, -3").unwrap(), [-1.5, 2.0, -3.0]);
        // The second separator at the last character: the final unguarded
        // slice throws, and the record is skipped (Err).
        assert_eq!(vector3_from_text("12,3,"), Err(()));
        assert_eq!(vector3_from_text("<12,3,"), Err(()));
    }

    #[test]
    fn quaternion_text_translation() {
        assert_eq!(
            quaternion_from_text("<1, 0, 0, 0>").unwrap(),
            [1.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            quaternion_from_text("0, 0, 0, 1").unwrap(),
            [0.0, 0.0, 0.0, 1.0]
        );
        // Fewer than seven characters: the identity.
        assert_eq!(quaternion_from_text("1,2,3").unwrap(), [0.0, 0.0, 0.0, 1.0]);
        // A field that does not parse answers the identity.
        assert_eq!(
            quaternion_from_text("a, 0, 0, 1").unwrap(),
            [0.0, 0.0, 0.0, 1.0]
        );
        // The third separator at the last character: the throw, as a record
        // skip.
        assert_eq!(quaternion_from_text("12,3,4,"), Err(()));
        assert_eq!(quaternion_from_text("<12,3,4,"), Err(()));
    }

    #[test]
    fn lsl_integer_translation() {
        assert_eq!(lsl_integer("0"), 0);
        assert_eq!(lsl_integer("42"), 42);
        assert_eq!(lsl_integer("-42"), -42);
        assert_eq!(lsl_integer("+42"), 42);
        assert_eq!(lsl_integer("  42"), 42);
        // The rest of the text is ignored once the digits end.
        assert_eq!(lsl_integer("42abc"), 42);
        assert_eq!(lsl_integer("0x1F"), 31);
        assert_eq!(lsl_integer("0Xff"), 255);
        // The hex run stops at the first non-digit; a lone prefix is zero.
        assert_eq!(lsl_integer("0x1g"), 1);
        assert_eq!(lsl_integer("0x"), 0);
        assert_eq!(lsl_integer("2147483647"), i32::MAX);
        // The magnitude accumulates under `checked`, so i32::MIN's own text
        // overflows and answers -1 like any other overflow.
        assert_eq!(lsl_integer("-2147483648"), -1);
        assert_eq!(lsl_integer("2147483648"), -1);
        assert_eq!(lsl_integer("-2147483649"), -1);
        assert_eq!(lsl_integer("99999999999999999999"), -1);
        // The hex path accumulates in u32 and reinterprets: 4294967295 is
        // -1 as an int, and one nibble past u32 overflows.
        assert_eq!(lsl_integer("0xFFFFFFFF"), -1);
        assert_eq!(lsl_integer("0x100000000"), -1);
        // Any other failure answers 0.
        assert_eq!(lsl_integer("abc"), 0);
        assert_eq!(lsl_integer(""), 0);
        assert_eq!(lsl_integer("-"), 0);
        assert_eq!(lsl_integer("+"), 0);
        assert_eq!(lsl_integer("   "), 0);
    }

    #[test]
    fn lsl_float_translation() {
        assert_eq!(lsl_float("1.5"), 1.5);
        assert_eq!(lsl_float("abc"), 0.0);
        // The leading number, as a C cast reads one: the pin's own examples.
        assert_eq!(lsl_float("12abc"), 12.0);
        assert_eq!(lsl_float("1ef"), 1.0);
        assert_eq!(lsl_float("-1.E+5.0"), -100000.0);
        assert_eq!(lsl_float("e10"), 0.0);
        assert_eq!(lsl_float(".5"), 0.5);
        assert_eq!(lsl_float("  7  "), 7.0);
        assert_eq!(lsl_float("1e3"), 1000.0);
        // The exponent needs digits after it.
        assert_eq!(lsl_float("1e"), 1.0);
        // A string the whole of which parses is read as before.
        assert!(lsl_float("NaN").is_nan());
    }

    #[test]
    fn leading_number_translation() {
        assert_eq!(leading_number("12abc"), Some("12".to_string()));
        assert_eq!(leading_number("-1.E+5.0"), Some("-1.E+5".to_string()));
        assert_eq!(leading_number("e10"), None);
        assert_eq!(leading_number("  42  x"), Some("42".to_string()));
        assert_eq!(leading_number("1e"), Some("1".to_string()));
        assert_eq!(leading_number("."), None);
        assert_eq!(leading_number("1.5e-3z"), Some("1.5e-3".to_string()));
    }

    #[test]
    fn int32_text_translation() {
        assert_eq!(parse_int32("42", "t").unwrap(), 42);
        assert_eq!(parse_int32("-42", "t").unwrap(), -42);
        assert_eq!(parse_int32("+42", "t").unwrap(), 42);
        assert_eq!(parse_int32(" 42 ", "t").unwrap(), 42);
        assert_eq!(parse_int32("2147483647", "t").unwrap(), i32::MAX);
        assert!(parse_int32("2147483648", "t").is_err());
        assert!(parse_int32("-2147483649", "t").is_err());
        assert!(parse_int32("42.5", "t").is_err());
        assert!(parse_int32("abc", "t").is_err());
        assert!(parse_int32("", "t").is_err());
        assert!(parse_int32("  ", "t").is_err());
        // The round-6 probe (runtime 10.0.14, en-US, recorded 2026-12-14):
        // the integer parser drops a trailing run of NULs — `42` with NULs,
        // and white-then-NUL, read 42 — while NUL-then-white, a leading NUL
        // and an interior NUL throw, as does a grouped text.
        let nul = char::from(0u8);
        assert_eq!(parse_int32(&format!("42{nul}"), "t").unwrap(), 42);
        assert_eq!(parse_int32(&format!(" 42{nul}"), "t").unwrap(), 42);
        assert_eq!(parse_int32(&format!("42{nul}{nul}"), "t").unwrap(), 42);
        assert!(parse_int32(&format!("42{nul} "), "t").is_err());
        assert!(parse_int32(&format!("{nul}42"), "t").is_err());
        assert!(parse_int32(&format!("4{nul}2"), "t").is_err());
        assert!(parse_int32("1,000", "t").is_err());
    }

    #[test]
    fn float_kind_comma_rule() {
        // The runtime's group rule, as the round-6 probe and the Q73
        // battery record it: a comma is a group separator only in the
        // integer portion and only after a digit; a leading comma, or a
        // comma in the fraction or the exponent, fails.
        assert_eq!(parse_float_kind("1.5", "t").unwrap(), 1.5);
        assert_eq!(parse_float_kind("1,234.5", "t").unwrap(), 1234.5);
        assert_eq!(parse_float_kind("1,23", "t").unwrap(), 123.0);
        assert_eq!(parse_float_kind("1,,234", "t").unwrap(), 1234.0);
        assert_eq!(parse_float_kind("1024,", "t").unwrap(), 1024.0);
        assert!(parse_float_kind(",1.5", "t").is_err());
        assert!(parse_float_kind("1.2,3", "t").is_err());
        assert!(parse_float_kind("1e1,2", "t").is_err());
        assert!(parse_float_kind("abc", "t").is_err());
        assert!(parse_float_kind("", "t").is_err());
        // The trailing-NUL drop and the special words ride the same rule:
        // a NUL-padded number reads, a NUL behind white does not, a
        // no-break-space-padded number never does, and the `nan` word
        // reads at the runtime's bits while a NUL-padded spelling throws.
        let nul = char::from(0u8);
        let nbsp = '\u{A0}';
        assert_eq!(parse_float_kind(&format!("12{nul}"), "t").unwrap(), 12.0);
        assert!(parse_float_kind(&format!("12{nul}\t"), "t").is_err());
        assert!(parse_float_kind(&format!("{nbsp}12"), "t").is_err());
        assert!(parse_float_kind(&format!("nan{nul}"), "t").is_err());
        assert_eq!(
            parse_float_kind("nan", "t").unwrap().to_bits(),
            0xFFF8_0000_0000_0000
        );
    }

    #[test]
    fn scan_for_matches_the_c_sharp_loop() {
        let chars: Vec<char> = "abc".chars().collect();
        // The first stop at or after comma + 1.
        assert_eq!(scan_for(&chars, 0, 'c'), 2);
        // Not found: len, or len + 1 when the scan starts at len.
        assert_eq!(scan_for(&chars, 1, 'z'), 3);
        assert_eq!(scan_for(&chars, 3, 'z'), 4);
    }
}

// ── P4.25b (Q283): the write side ────────────────────────────────────────────

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]
mod write_tests {
    use super::{
        ArrayData, DetectParam, Doc, Encode, Failure, FormatValue, Global, GlobalArray,
        MigrateWriter, NEW_STATE_CODE_MARKER, ParamValue, Patterns, STATE_DETECT_RECORDS,
        STATE_DOC_BYTES, STATE_EVENT_PARAMS, STATE_LIST_DEPTH, STATE_PLUGIN_ENTRIES,
        STATE_QUEUE_EVENTS, STATE_VALUES, StatePermissions, StateValue, WriteEvent, XmlState,
        attr_escaped_len, build_globals_signature, decode, escape_attr, escape_text, escaped_len,
        globals_signature_attr_len, load_snapshot, parse, parse_i64, render_with, rotation_text,
        value_text, vector_text, write_detect, write_migrate_out_blob, write_xml_state,
    };
    use crate::codec::{MIGRATE_STRING, Value as CodecValue};
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use ferroan_diag::{
        YENGINE_STATE_DETECTS, YENGINE_STATE_DOC_BYTES, YENGINE_STATE_LIST_DEPTH,
        YENGINE_STATE_PARAMS, YENGINE_STATE_PLUGINS, YENGINE_STATE_QUEUE, YENGINE_STATE_VALUES,
    };
    use std::rc::Rc;
    use uuid::Uuid;

    /// The .NET writer recording: the escaping, binary and composite-text
    /// authorities beside the pin's capture (fixtures/xmlstate/README.md).
    const RECORDING: &str = include_str!("../../../fixtures/xmlstate/escape.txt");

    /// One recording section's lines as their tab-separated fields, keyword
    /// stripped. The key matches whole: `text` does not collect `typename`.
    fn recorded(keyword: &str) -> Vec<Vec<String>> {
        RECORDING
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(key, _)| *key == keyword)
            .map(|(_, rest)| rest.split('\t').map(str::to_owned).collect())
            .collect()
    }

    /// A recorded text — its UTF-16 code units as four-digit uppercase hex.
    /// A field starting `throw:` is the recording reporting that the pin's
    /// call threw; the test stops by that name.
    fn decoded(hex: &str) -> String {
        assert!(
            !hex.starts_with("throw:"),
            "the pin's write threw {}",
            &hex["throw:".len()..]
        );
        assert_eq!(
            hex.len() % 4,
            0,
            "a recorded text whose hex is not code units"
        );
        let units: Vec<u16> = hex
            .as_bytes()
            .chunks(4)
            .map(|chunk| {
                u16::from_str_radix(std::str::from_utf8(chunk).expect("hex digits"), 16)
                    .expect("hex digits")
            })
            .collect();
        String::from_utf16(&units).expect("the recording's surrogate pairs")
    }

    /// Bytes as lowercase hex, the recording's binary form.
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Lowercase hex bytes decoded.
    fn bytes_from_hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex bytes"))
            .collect()
    }

    /// Sixteen hex digits as one double's bits.
    fn bits_to_f64(text: &str) -> f64 {
        f64::from_bits(u64::from_str_radix(text, 16).expect("sixteen hex digits"))
    }

    /// The permissions every minimal state carries: the zero granter and no
    /// bits, the shape both captures hold.
    fn no_permissions() -> StatePermissions {
        StatePermissions {
            granter: Uuid::nil(),
            mask: 0,
        }
    }

    /// The smallest state [`write_xml_state`] accepts: no globals, no queue,
    /// no plugins, no detect, the idle script's codes. Every branch test
    /// varies one field of this.
    fn minimal() -> XmlState<'static> {
        XmlState {
            item: Uuid::nil(),
            asset: Uuid::nil(),
            source_hash: "hash",
            globals_sizes: [0; 11],
            globals: &[],
            globals_arrays: [None; 11],
            eh_args: None,
            running: true,
            do_gbl_init: false,
            state_code: 0,
            event_code: -1,
            new_state_code: -1,
            script_time: 0.0,
            min_event_delay: 0.0,
            permissions: no_permissions(),
            detect: None,
            queue: &[],
            plugins: &[],
            experience_key: Uuid::nil(),
            local_heap_use: 0,
        }
    }

    /// The queued capture's own detect record (the `qdetect` line of
    /// fixtures/script-oracle/snapshot.txt), at the recording's full
    /// precision.
    fn captured_detect() -> DetectParam {
        DetectParam {
            key: Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap(),
            offset_pos: [0.0, 0.0, 0.0],
            link_num: 0,
            group: Uuid::nil(),
            name: "testfirstname testlastname".to_owned(),
            owner: Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap(),
            position: [12.5, 45.0, 23.0],
            rotation: [0.0, 0.0, 0.021197397261857986, 0.9997752904891968],
            kind: 1,
            velocity: [0.0, 0.0, 0.0],
        }
    }

    /// One of the eleven arrays as an empty `ArrayData`, the shape the pin's
    /// instance holds for a slot the script fills with nothing.
    fn empty_array(code: &'static str) -> Rc<ArrayData> {
        Rc::new(ArrayData {
            code,
            items: Vec::new(),
        })
    }

    // ── The recording's matrices, against the writer's own calls ───────────

    /// Every attribute value of the matrix through the writer's attribute
    /// call: the same `<e attr="…" />` the runtime's `OuterXml` answered.
    #[test]
    fn the_attr_matrix_matches_the_recording() {
        let lines = recorded("attr");
        assert!(lines.len() >= 30, "the recording lost its attribute matrix");
        let mut seen: Vec<&str> = Vec::new();
        for fields in &lines {
            assert_eq!(fields.len(), 3, "an attr line carries 3 fields");
            let (id, value) = (fields[0].as_str(), decoded(&fields[1]));
            let mut doc = Doc::new();
            doc.open("e").unwrap();
            doc.attribute("attr", &value).unwrap();
            doc.close_empty().unwrap();
            assert_eq!(doc.out, decoded(&fields[2]), "attribute id {id}");
            seen.push(id);
        }
        // The matrix's sharp edges: the rows a wrong escape table gets wrong
        // while every other row still passes.
        for id in [
            "quot", "lf", "cr", "nul", "fffe", "ffff", "del-7f", "feff", "emoji", "mixed",
        ] {
            assert!(seen.contains(&id), "the recording lost attribute id {id}");
        }
    }

    /// Every value of the matrix as one text node: the same `<e>…</e>` the
    /// runtime answered, where the `<param>`, `<plugin>` and `<Snapshot>`
    /// texts ride.
    #[test]
    fn the_text_matrix_matches_the_recording() {
        let lines = recorded("text");
        assert!(lines.len() >= 30, "the recording lost its text matrix");
        let mut seen: Vec<&str> = Vec::new();
        for fields in &lines {
            assert_eq!(fields.len(), 3, "a text line carries 3 fields");
            let (id, value) = (fields[0].as_str(), decoded(&fields[1]));
            let mut doc = Doc::new();
            doc.text_element("e", &value).unwrap();
            assert_eq!(doc.out, decoded(&fields[2]), "text id {id}");
            seen.push(id);
        }
        for id in [
            "amp", "lt", "gt", "quot", "lf", "cr", "nul", "del-7f", "feff", "emoji", "mixed",
        ] {
            assert!(seen.contains(&id), "the recording lost text id {id}");
        }
    }

    /// The five element shapes, rebuilt with the writer's own calls and the
    /// inputs the oracle feeds them (tools/xmlstate-oracle/Program.cs).
    #[test]
    fn the_shapes_match_the_recording() {
        let lines = recorded("shape");
        assert_eq!(lines.len(), 6, "the recording lost a shape line");
        for fields in &lines {
            assert_eq!(fields.len(), 2, "a shape line carries 2 fields");
            let (id, want) = (fields[0].as_str(), decoded(&fields[1]));
            let mut doc = Doc::new();
            match id {
                "Plugins" | "EventQueue" => {
                    doc.open(id).unwrap();
                    doc.close_empty().unwrap();
                }
                "Permissions" => {
                    doc.open(id).unwrap();
                    doc.attribute("granter", "00000000-0000-0000-0000-000000000000")
                        .unwrap();
                    doc.attribute("mask", "0").unwrap();
                    doc.close_empty().unwrap();
                }
                "DetectParams" => {
                    doc.open(id).unwrap();
                    doc.attribute("key", "00000000-0000-0000-0000-00000000c3c3")
                        .unwrap();
                    doc.attribute("linkNum", "0").unwrap();
                    doc.close_empty().unwrap();
                }
                "Running" => doc.text_element(id, "True").unwrap(),
                "Snapshot" => doc.text_element(id, "DBAAAAAAAAD/////").unwrap(),
                other => panic!("the recording gained a shape {other}"),
            }
            assert_eq!(doc.out, want, "shape {id}");
        }
    }

    /// Every `BinaryWriter.Write` shape around the codec's arrays, the bytes
    /// the runtime wrote. The marker's spelling is the recording's, not this
    /// file's: the constant is checked against the recorded bytes beside the
    /// write that carries it.
    #[test]
    fn the_binary_writes_match_the_recording() {
        let lines = recorded("binary");
        assert_eq!(lines.len(), 9, "the recording lost a binary line");
        for fields in &lines {
            assert_eq!(fields.len(), 2, "a binary line carries 2 fields");
            let (id, want) = (fields[0].as_str(), fields[1].as_str());
            let mut writer = MigrateWriter::new();
            match id {
                "marker-string" => writer.write_raw_string(NEW_STATE_CODE_MARKER).unwrap(),
                "int-seven" => writer.write_int(7).unwrap(),
                "int-minus-one" => writer.write_int(-1).unwrap(),
                "empty-string" => writer.write_raw_string("").unwrap(),
                "true" => writer.write_flag(true).unwrap(),
                "false" => writer.write_flag(false).unwrap(),
                "string-200" => writer.write_raw_string(&"x".repeat(200)).unwrap(),
                "string-e-acute" => writer.write_raw_string("\u{e9}").unwrap(),
                "marker-then-int" => {
                    writer.write_raw_string(NEW_STATE_CODE_MARKER).unwrap();
                    writer.write_int(7).unwrap();
                }
                other => panic!("the recording gained a binary {other}"),
            }
            assert_eq!(hex(&writer.finish()), want, "binary {id}");
        }
        // The marker's own spelling: length byte 0x10 and the sixteen ASCII
        // characters the pin writes (XMRInstAbstract.cs 1496-1500).
        let marker = lines
            .iter()
            .find(|fields| fields[0] == "marker-string")
            .expect("the marker line");
        let bytes = bytes_from_hex(&marker[1]);
        assert_eq!(bytes[0], 16, "the marker's recorded length byte");
        assert_eq!(
            &bytes[1..],
            b"**newStateCode**",
            "the marker's recorded text"
        );
        assert_eq!(NEW_STATE_CODE_MARKER, "**newStateCode**");
    }

    /// The composite texts — `Vector3.ToString`, `Quaternion.ToString` and
    /// `LSLFloat.ToString` under en-US — through the patterns the writer
    /// renders with, against the runtime's own renderings: the capture's
    /// values first, then the rounding forms, the tie at the seventh decimal
    /// and the non-finite forms.
    #[test]
    fn the_composite_texts_match_the_recording() {
        let patterns = Patterns::new().unwrap();
        let vectors = recorded("vector");
        assert_eq!(vectors.len(), 9, "the recording lost a vector line");
        for fields in &vectors {
            assert_eq!(fields.len(), 3, "a vector line carries 3 fields");
            let bits = &fields[1];
            assert_eq!(bits.len(), 48, "a vector line's bits are three doubles");
            let components = [
                bits_to_f64(&bits[0..16]),
                bits_to_f64(&bits[16..32]),
                bits_to_f64(&bits[32..48]),
            ];
            assert_eq!(
                vector_text(&components, &patterns).unwrap(),
                decoded(&fields[2]),
                "vector {}",
                fields[0]
            );
        }
        let rotations = recorded("rotation");
        assert_eq!(rotations.len(), 4, "the recording lost a rotation line");
        for fields in &rotations {
            assert_eq!(fields.len(), 3, "a rotation line carries 3 fields");
            let bits = &fields[1];
            assert_eq!(bits.len(), 64, "a rotation line's bits are four doubles");
            let components = [
                bits_to_f64(&bits[0..16]),
                bits_to_f64(&bits[16..32]),
                bits_to_f64(&bits[32..48]),
                bits_to_f64(&bits[48..64]),
            ];
            assert_eq!(
                rotation_text(&components, &patterns).unwrap(),
                decoded(&fields[2]),
                "rotation {}",
                fields[0]
            );
        }
        let floats = recorded("lslfloat");
        assert_eq!(floats.len(), 10, "the recording lost an lslfloat line");
        for fields in &floats {
            assert_eq!(fields.len(), 3, "an lslfloat line carries 3 fields");
            let value = bits_to_f64(&fields[1]);
            let text = render_with(&patterns.lsl_float, &[FormatValue::Float(value)]).unwrap();
            assert_eq!(text, decoded(&fields[2]), "lslfloat {}", fields[0]);
        }
        // The capture's own values are in the recording, so the writer's
        // texts for the detect attributes and the LSL float parameter are
        // pinned twice: here and by the capture comparison.
        let captured = vector_text(&[12.5, 45.0, 23.0], &Patterns::new().unwrap()).unwrap();
        assert_eq!(captured, "<12.500000, 45.000000, 23.000000>");
    }

    /// The nested-type convention the recording spells, and the writer's
    /// thirteen `type` attributes beside it.
    #[test]
    fn the_typename_convention_matches_the_recording() {
        let short = recorded("typename");
        assert_eq!(short.len(), 1, "the recording lost its typename line");
        let name = decoded(&short[0][0]);
        let full = recorded("typename-fullname");
        assert_eq!(full.len(), 1, "the recording lost its fullname line");
        assert_eq!(
            decoded(&full[0][0]),
            name,
            "FullName and ToString disagree for a nested type"
        );
        // The convention: the namespace is dotted, the nested separator is
        // "+", and the writer's LSL_Types names follow it exactly.
        let (namespace, nested) = name
            .split_once('+')
            .expect("the recording's type is not nested");
        assert!(
            namespace.contains('.'),
            "the recording's namespace is not dotted"
        );
        assert!(!nested.contains('.'), "the nested part is dotted");
        for value in [
            StateValue::LslInt(0),
            StateValue::LslFloat(0.0),
            StateValue::LslText(String::new()),
            StateValue::Vector([0.0; 3]),
            StateValue::Rotation([0.0; 4]),
        ] {
            let type_name = value.type_name();
            let (_, member) = type_name
                .rsplit_once('+')
                .expect("the writer's LSL name is not nested");
            assert!(
                type_name.starts_with("OpenSim.Region.ScriptEngine.Shared.LSL_Types+"),
                "the writer's LSL name left its namespace: {type_name}"
            );
            assert!(!member.contains('.'), "the member name is dotted: {member}");
        }
        // The spellings verbatim: the reader's allow-list matches them
        // word for word (IsAllowedXStateType, XMRInstCtor.cs 1179-1186).
        let cases = [
            (StateValue::Bool(true), "System.Boolean"),
            (StateValue::Int(0), "System.Int32"),
            (StateValue::Long(0), "System.Int64"),
            (StateValue::Float(0.0), "System.Single"),
            (StateValue::Double(0.0), "System.Double"),
            (StateValue::Text(String::new()), "System.String"),
            (
                StateValue::LslInt(0),
                "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger",
            ),
            (
                StateValue::LslFloat(0.0),
                "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLFloat",
            ),
            (
                StateValue::LslText(String::new()),
                "OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLString",
            ),
            (
                StateValue::Vector([0.0; 3]),
                "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Vector3",
            ),
            (
                StateValue::Rotation([0.0; 4]),
                "OpenSim.Region.ScriptEngine.Shared.LSL_Types+Quaternion",
            ),
            (StateValue::Uuid(Uuid::nil()), "OpenMetaverse.UUID"),
            (StateValue::List(Vec::new()), "list"),
        ];
        for (value, want) in cases {
            assert_eq!(value.type_name(), want, "the type name of {value:?}");
        }
    }

    /// Every value the writer carries, through the writer's own text call:
    /// the defaults the format-numbers corpus records, the six-decimal forms
    /// the recording pins, the capture's own detect values and the canonical
    /// UUID text.
    #[test]
    fn the_value_texts_are_the_pins_own() {
        let patterns = Patterns::new().unwrap();
        let cases: Vec<(StateValue, &str)> = vec![
            (StateValue::Bool(true), "True"),
            (StateValue::Bool(false), "False"),
            (StateValue::Int(42), "42"),
            (StateValue::Int(i32::MIN), "-2147483648"),
            (StateValue::Long(i64::MAX), "9223372036854775807"),
            (StateValue::Long(i64::MIN), "-9223372036854775808"),
            // A 32-bit float's default text uses at most nine digits; the
            // corpus's bits 3DCCCCCD are "0.1".
            (StateValue::Float(0.1), "0.1"),
            (StateValue::Double(1.5), "1.5"),
            (StateValue::Double(0.0), "0"),
            (StateValue::Double(-0.0), "-0"),
            (StateValue::Double(0.1), "0.1"),
            (StateValue::Text("hi".to_owned()), "hi"),
            (StateValue::LslInt(-7), "-7"),
            (StateValue::LslFloat(1.5), "1.500000"),
            (StateValue::LslFloat(0.3333333333333333), "0.333333"),
            (StateValue::LslText("hi".to_owned()), "hi"),
            (
                StateValue::Vector([12.5, 45.0, 23.0]),
                "<12.500000, 45.000000, 23.000000>",
            ),
            (
                StateValue::Rotation([0.0, 0.0, 0.021197397261857986, 0.9997752904891968]),
                "<0.000000, 0.000000, 0.021197, 0.999775>",
            ),
            (
                StateValue::Uuid(Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap()),
                "00000000-0000-0000-0000-00000000c3c3",
            ),
        ];
        for (value, want) in cases {
            assert_eq!(
                value_text(&value, &patterns).unwrap().as_ref(),
                want,
                "the text of {value:?}"
            );
        }
        // A list carries its items, not a text.
        let err = value_text(&StateValue::List(vec![StateValue::Int(1)]), &patterns).unwrap_err();
        assert!(matches!(err, Failure::Object(_)), "{err:?}");
    }

    /// The counting functions mirror the escapers exactly: for every
    /// character of the BMP — the whole range the escapers' special arms
    /// reach into, plus every character they keep raw — and astral samples,
    /// the counted length equals the length the escaper writes, in the text
    /// form and the attribute form. The charge precedes the copy, so a drift
    /// between the two would mis-charge every document: too low and
    /// `push_charged`'s own assertion catches it in a debug build, too high
    /// and a text inside the bound refuses. This test is what catches a
    /// drift in every profile.
    #[test]
    fn the_escaped_lengths_mirror_the_escapers() {
        for code in 0x0..=0xFFFFu32 {
            let Some(c) = char::from_u32(code) else {
                continue; // the surrogates are not characters
            };
            let mut buf = [0u8; 4];
            let text = c.encode_utf8(&mut buf);
            let mut t = String::new();
            escape_text(text, &mut t);
            assert_eq!(escaped_len(text), t.len(), "the text count of {c:?}");
            let mut a = String::new();
            escape_attr(text, &mut a);
            assert_eq!(
                attr_escaped_len(text),
                a.len(),
                "the attribute count of {c:?}"
            );
        }
        for code in [0x2FFFFu32, 0x1F600, 0xE0000, 0x10FFFE, 0x10FFFF] {
            let c = char::from_u32(code).expect("an astral code point");
            let mut buf = [0u8; 4];
            let text = c.encode_utf8(&mut buf);
            let mut t = String::new();
            escape_text(text, &mut t);
            assert_eq!(escaped_len(text), t.len(), "the text count of {c:?}");
            let mut a = String::new();
            escape_attr(text, &mut a);
            assert_eq!(
                attr_escaped_len(text),
                a.len(),
                "the attribute count of {c:?}"
            );
        }
        // Mixed strings over both arms, the recording's own values included.
        for text in [
            "",
            "a",
            "testfirstname testlastname",
            "<12.500000, 45.000000, 23.000000>",
            "am&b<c>d\"e\nf\rg",
            "\u{0}\u{7}\u{8}\u{b}\u{c}\u{e}\u{1b}\u{1f}\u{7f}\u{80}\u{85}\u{a0}\u{fffd}\u{fffe}\u{ffff}",
            "世é\u{1F600}",
        ] {
            let mut t = String::new();
            escape_text(text, &mut t);
            assert_eq!(escaped_len(text), t.len(), "the mixed text {text:?}");
            let mut a = String::new();
            escape_attr(text, &mut a);
            assert_eq!(
                attr_escaped_len(text),
                a.len(),
                "the mixed attribute {text:?}"
            );
        }
    }

    /// The signature count mirrors the build: for every case, the counted
    /// attribute length equals the built attribute's exact length — the key,
    /// the escaped signature and the two quotes. The cases carry the queued
    /// capture's own declarations (the integration test parses that
    /// attribute from the fixture and compares the whole document), all
    /// eleven types with several slots each, shuffled arrival, the sizes and
    /// indices at both `i32` extremes, and a name whose characters the
    /// attribute escapes.
    #[test]
    fn the_signature_count_mirrors_the_build() {
        let cases: Vec<([i32; 11], Vec<Global>)> = vec![
            ([0; 11], vec![]),
            (
                [0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0],
                vec![
                    Global {
                        name: "gRate".to_owned(),
                        type_name: "iarFloats".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gCount".to_owned(),
                        type_name: "iarIntegers".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gLabel".to_owned(),
                        type_name: "iarStrings".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gOffset".to_owned(),
                        type_name: "iarVectors".to_owned(),
                        index: 0,
                    },
                ],
            ),
            (
                // The same declarations in shuffled arrival: the build sorts
                // the groups, the count does not care, and the totals agree.
                [0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0],
                vec![
                    Global {
                        name: "gOffset".to_owned(),
                        type_name: "iarVectors".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gLabel".to_owned(),
                        type_name: "iarStrings".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gRate".to_owned(),
                        type_name: "iarFloats".to_owned(),
                        index: 0,
                    },
                    Global {
                        name: "gCount".to_owned(),
                        type_name: "iarIntegers".to_owned(),
                        index: 0,
                    },
                ],
            ),
            (
                // Every one of the eleven types, three slots each, the sizes
                // and one index at both extremes.
                [i32::MIN, i32::MAX, 0, 1, 2, 3, 4, 5, 6, 7, 8],
                GlobalArray::ALL
                    .iter()
                    .flat_map(|array| {
                        let name = array.type_name();
                        [0, 1, i32::MAX].map(move |index| Global {
                            name: format!("{name}-{index}"),
                            type_name: name.to_owned(),
                            index,
                        })
                    })
                    .collect(),
            ),
            (
                // A name whose characters the attribute escapes: the count
                // charges the escaped form the way the attribute writes it.
                [0; 11],
                vec![Global {
                    name: "g&<>\u{1}Label".to_owned(),
                    type_name: "iarArrays".to_owned(),
                    index: 0,
                }],
            ),
        ];
        for (sizes, globals) in cases {
            let built = build_globals_signature(&sizes, &globals);
            assert_eq!(
                globals_signature_attr_len(&sizes, &globals),
                "GlobalsSignature".len() + attr_escaped_len(&built) + 4,
                "the count of {built:?}"
            );
        }
    }

    /// A queued event with no params and no detects — a paramless `timer`,
    /// which the pin queues — writes the self-closing `<Event Name="timer" />`,
    /// the childless shape `OuterXml` answers (`XMRInstCapture.cs` 158-171
    /// appends no child to it), and the reader parses back as the one event
    /// with neither a param nor a detect.
    #[test]
    fn a_childless_event_writes_the_self_closing_element() {
        let queue = [WriteEvent {
            name: "timer",
            params: &[],
            detect: &[],
        }];
        let state = XmlState {
            queue: &queue,
            ..minimal()
        };
        let written = write_xml_state(&state).expect("the write refused");
        assert!(
            written.contains("<Event Name=\"timer\" />"),
            "the childless event is not the self-closing shape: {written}"
        );
        assert!(
            !written.contains("<Event Name=\"timer\"></Event>"),
            "the childless event kept the paired form"
        );
        let loaded = load_snapshot(state.item, written.as_bytes())
            .unwrap_or_else(|failure| panic!("the written document does not load: {failure:?}"));
        assert_eq!(
            loaded.document.queue.len(),
            1,
            "the event did not parse back"
        );
        assert_eq!(loaded.document.queue[0].name, "timer");
        assert!(loaded.document.queue[0].params.is_empty());
        assert!(loaded.document.queue[0].detect.is_empty());
    }

    /// `BuildGlobalsSignature` (XMRInstMain.cs 250-298) against the two
    /// captures' own attributes and the ordering rules: type names in
    /// ordinal order, slots in ascending index order, whatever order the
    /// declarations arrive in.
    #[test]
    fn the_globals_signature_matches_the_recordings() {
        // The queued capture's attribute, verbatim.
        let sizes = [0, 0, 1, 1, 0, 0, 0, 1, 1, 0, 0];
        let globals = vec![
            Global {
                name: "gOffset".to_owned(),
                type_name: "iarVectors".to_owned(),
                index: 0,
            },
            Global {
                name: "gLabel".to_owned(),
                type_name: "iarStrings".to_owned(),
                index: 0,
            },
            Global {
                name: "gCount".to_owned(),
                type_name: "iarIntegers".to_owned(),
                index: 0,
            },
            Global {
                name: "gRate".to_owned(),
                type_name: "iarFloats".to_owned(),
                index: 0,
            },
        ];
        assert_eq!(
            build_globals_signature(&sizes, &globals),
            "sz=0,0,1,1,0,0,0,1,1,0,0;iarFloats:0=gRate;iarIntegers:0=gCount;iarStrings:0=gLabel;iarVectors:0=gOffset"
        );
        // The frames capture's: no declarations, the bare size list.
        assert_eq!(
            build_globals_signature(&[0; 11], &[]),
            "sz=0,0,0,0,0,0,0,0,0,0,0"
        );
        // One type name's slots in ascending index order, the type names in
        // ordinal order, with the declarations shuffled.
        let sizes = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let globals = vec![
            Global {
                name: "b".to_owned(),
                type_name: "iarArrays".to_owned(),
                index: 1,
            },
            Global {
                name: "z".to_owned(),
                type_name: "iarChars".to_owned(),
                index: 0,
            },
            Global {
                name: "a".to_owned(),
                type_name: "iarArrays".to_owned(),
                index: 0,
            },
        ];
        assert_eq!(
            build_globals_signature(&sizes, &globals),
            "sz=2,0,0,0,0,0,0,0,0,0,0;iarArrays:0=a,1=b;iarChars:0=z"
        );
    }

    // ── The blob ────────────────────────────────────────────────────────────

    /// The frameless stream, byte for byte: version, lead byte, the ehArgs
    /// value, the flag and the two codes, the eleven slots as the codec
    /// writes them, and the empty closing string — and nothing between the
    /// arrays and the closing string.
    #[test]
    fn the_blob_is_the_frameless_stream() {
        // All-null slots: every write is one tag byte.
        let plain = write_migrate_out_blob(None, false, 0, -1, [None; 11], -1).unwrap();
        let mut want: Vec<u8> = vec![12, 16, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        want.extend(std::iter::repeat_n(0, 11));
        want.push(0);
        assert_eq!(plain, want, "the all-null stream");

        // The queued capture's arrays: four slots filled, seven empty, each
        // slot carrying its own element code.
        let floats = Rc::new(ArrayData {
            code: "do",
            items: vec![Encode::Double(1.5)],
        });
        let integers = Rc::new(ArrayData {
            code: "in",
            items: vec![Encode::Int(42)],
        });
        let strings = Rc::new(ArrayData {
            code: "st",
            items: vec![Encode::Str(Rc::from("hi"))],
        });
        let vectors = Rc::new(ArrayData {
            code: "ve",
            items: vec![Encode::Vector(1.0, 2.0, 3.0)],
        });
        let arrays: [Option<&Rc<ArrayData>>; 11] = [
            Some(&empty_array("xa")),
            Some(&empty_array("ch")),
            Some(&floats),
            Some(&integers),
            Some(&empty_array("li")),
            Some(&empty_array("ob")),
            Some(&empty_array("ro")),
            Some(&strings),
            Some(&vectors),
            Some(&empty_array("sc")),
            Some(&empty_array("de[]")),
        ];
        let blob = write_migrate_out_blob(None, false, 0, -1, arrays, -1).unwrap();
        // The hex the pin's own queued blob carries, transcribed from the
        // capture's Snapshot element: the eleven SYSARRAY slots and the
        // closing string.
        assert_eq!(
            hex(&blob),
            concat!(
                "0c10",
                "00",                                 // ehArgs null
                "00",                                 // doGblInit false
                "00000000",                           // stateCode 0
                "ffffffff",                           // eventCode -1
                "0902786100000000",                   // xa[] 0
                "0902636800000000",                   // ch[] 0
                "0902646f010000000a000000000000f83f", // do[] 1.5
                "0902696e010000000c2a000000",         // in[] 42
                "09026c6900000000",                   // li[] 0
                "09026f6200000000",                   // ob[] 0
                "0902726f00000000",                   // ro[] 0
                "09027374010000000d026869",           // st[] "hi"
                "090276650100000008000000000000f03f00000000000000400000000000000840", // ve[] <1,2,3>
                "0902736300000000",                                                   // sc[] 0
                "090464655b5d00000000",                                               // de[][] 0
                "00", // the closing string
            ),
            "the queued capture's stream"
        );
    }

    /// The pending new state code: the marker and the code between the
    /// arrays and the closing string when non-negative — `0` included, the
    /// pin's own boundary (`XMRInstAbstract.cs` 1496-1500) — and not at all
    /// otherwise.
    #[test]
    fn the_blob_carries_the_marker_only_for_a_nonnegative_new_state_code() {
        let base = write_migrate_out_blob(None, false, 0, -1, [None; 11], -1).unwrap();
        // The base without its closing string.
        let head = &base[..base.len() - 1];
        for new_state in [7, 0] {
            let blob = write_migrate_out_blob(None, false, 0, -1, [None; 11], new_state).unwrap();
            let mut want = head.to_vec();
            want.extend_from_slice(&[16]);
            want.extend_from_slice(b"**newStateCode**");
            want.extend_from_slice(&new_state.to_le_bytes());
            want.push(0);
            assert_eq!(blob, want, "new_state_code {new_state}");
        }
        for new_state in [-1, -2] {
            let blob = write_migrate_out_blob(None, false, 0, -1, [None; 11], new_state).unwrap();
            assert_eq!(blob, base, "new_state_code {new_state}");
        }
        // The marker and the code are the recording's binary section's, in
        // the place the stream puts them: between the arrays and the closing
        // string.
        let marker = recorded("binary")
            .into_iter()
            .find(|fields| fields[0] == "marker-then-int")
            .expect("the marker line");
        let recorded_bytes = bytes_from_hex(&marker[1]);
        let blob = write_migrate_out_blob(None, false, 0, -1, [None; 11], 7).unwrap();
        let start = blob.len() - 1 - recorded_bytes.len();
        assert_eq!(
            blob[start..blob.len() - 1],
            recorded_bytes[..],
            "the marker write is not the recorded bytes"
        );
    }

    /// What was written reads back: the migration byte, the flag, the two
    /// codes, the marker's code, the ehArgs value and the arrays.
    #[test]
    fn the_blob_decodes_back_to_what_was_written() {
        let eh = Rc::new(ArrayData {
            code: "ob",
            items: vec![Encode::Int(1)],
        });
        let floats = Rc::new(ArrayData {
            code: "do",
            items: vec![Encode::Double(2.5)],
        });
        let mut arrays: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        arrays[2] = Some(&floats);
        let blob = write_migrate_out_blob(Some(&eh), true, 3, 21, arrays, 5).unwrap();
        let state = decode(&blob).unwrap();
        assert_eq!(state.migration_version, 12);
        assert!(state.do_gbl_init);
        assert_eq!(state.state_code, 3);
        assert_eq!(state.event_code, 21);
        assert_eq!(state.new_state_code, Some(5));
        match state.eh_args() {
            CodecValue::Array { code, items } => {
                assert_eq!(code, "ob");
                assert_eq!(items.len(), 1);
                assert_eq!(items.get(0), Some(CodecValue::I32(1)));
            }
            other => panic!("ehArgs is not the object array: {other:?}"),
        }
        assert_eq!(
            state.arrays().get(GlobalArray::Floats, 0),
            Some(CodecValue::F64(2.5f64.to_bits()))
        );
        assert!(state.arrays().get(GlobalArray::Floats, 1).is_none());
        // A null slot reads as a null value, an empty array as an empty one.
        let plain = write_migrate_out_blob(None, false, 0, -1, [None; 11], -1).unwrap();
        let plain_state = decode(&plain).unwrap();
        assert!(matches!(plain_state.eh_args(), CodecValue::Null));
        assert_eq!(plain_state.new_state_code, None);
    }

    /// `ehArgs` is the event's `object[]` or nothing (XMRInstAbstract.cs
    /// 1489): an array under any other element code is refused before a
    /// byte is written for it.
    #[test]
    fn eh_args_outside_the_objects_array_is_refused() {
        let wrong = Rc::new(ArrayData {
            code: "in",
            items: vec![Encode::Int(1)],
        });
        let err = write_migrate_out_blob(Some(&wrong), false, 0, -1, [None; 11], -1).unwrap_err();
        assert!(matches!(err, Failure::Object(_)), "{err:?}");
    }

    /// `Int64.Parse` reads the minimum as the minimum — the digits of
    /// "-9223372036854775808" are one past the maximum's. The writer emits
    /// the `System.Int64` text from [`StateValue::Long`], and its round trip
    /// is what caught the narrow parse refusing the minimum
    /// (docs/found/Q283.md records it).
    #[test]
    fn the_i64_reader_reads_its_minimum() {
        assert_eq!(
            parse_i64("-9223372036854775808", "param").unwrap(),
            i64::MIN
        );
        assert_eq!(parse_i64("9223372036854775807", "param").unwrap(), i64::MAX);
        assert_eq!(
            parse_i64("-9223372036854775807", "param").unwrap(),
            i64::MIN + 1
        );
        for text in [
            "9223372036854775808",
            "-9223372036854775809",
            "99999999999999999999999999",
        ] {
            let err = parse_i64(text, "param").unwrap_err();
            assert!(matches!(err, Failure::Object(_)), "{text}: {err:?}");
        }
    }

    /// A declaration must name one of the eleven arrays: the signature groups
    /// by the declaration's type name and the arrays are keyed by it, so a
    /// name outside the eleven would write a group nothing carries.
    #[test]
    fn a_declaration_outside_the_eleven_arrays_is_refused() {
        let globals = [Global {
            name: "x".to_owned(),
            type_name: "iarNope".to_owned(),
            index: 0,
        }];
        let state = XmlState {
            globals: &globals,
            ..minimal()
        };
        let err = write_xml_state(&state).unwrap_err();
        assert!(matches!(err, Failure::Object(_)), "{err:?}");
        // Every one of the eleven names passes the check.
        for name in [
            "iarArrays",
            "iarChars",
            "iarFloats",
            "iarIntegers",
            "iarLists",
            "iarObjects",
            "iarRotations",
            "iarStrings",
            "iarVectors",
            "iarSDTClObjs",
            "iarSDTIntfObjs",
        ] {
            let globals = [Global {
                name: "x".to_owned(),
                type_name: name.to_owned(),
                index: 0,
            }];
            let state = XmlState {
                globals: &globals,
                ..minimal()
            };
            assert!(write_xml_state(&state).is_ok(), "the declaration {name}");
        }
    }

    // ── The document's shape and branches ──────────────────────────────────

    /// The envelope and the inner element: the pin's own attribute order,
    /// `GetXMLState`'s envelope around `GetExecutionState`'s element, and the
    /// constants both captures carry.
    #[test]
    fn the_envelope_is_the_pins_own_shape() {
        let item = Uuid::parse_str("00000000-0000-0000-0000-000000002791").unwrap();
        let asset = Uuid::parse_str("00000000-0000-0000-0000-000000002792").unwrap();
        let state = XmlState {
            item,
            asset,
            source_hash: "D0D4FAD6C795FC18F02CE990D20F4231",
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        let (head, rest) = doc.split_once("<Snapshot>").expect("the Snapshot element");
        assert_eq!(
            head,
            format!(
                r#"<State Engine="YEngine" UUID="{item}" Asset="{asset}"><ScriptState Engine="YEngine" Asset="{asset}" SourceHash="D0D4FAD6C795FC18F02CE990D20F4231" StateSchemaVersion="1" MigrationVersion="12" GlobalsSignature="sz=0,0,0,0,0,0,0,0,0,0,0" ApiFingerprint="LS,LSL,MOD,OSSL">"#
            )
        );
        let (snapshot, tail) = rest.split_once("</Snapshot>").expect("the closing tag");
        // The blob the writer assembled, base64-encoded the standard way.
        // What this pins is the encoder and the blob `write_xml_state` handed
        // it: both sides come from `write_migrate_out_blob`, so a wrong blob
        // moves them together and the assertion would still pass. The blob's
        // own content has its outside authority in
        // `tests/state_write_oracle.rs`, which compares the whole document
        // against the pin's capture byte for byte.
        let blob = write_migrate_out_blob(None, false, 0, -1, [None; 11], -1).unwrap();
        assert_eq!(snapshot, STANDARD.encode(&blob), "the Snapshot text");
        assert!(tail.starts_with("<Running>True</Running>"));
        assert!(doc.ends_with("</ScriptState></State>"));
    }

    /// The `<DetectParams>` element: the ten attributes `GetXMLDetect`
    /// (XMRInstCapture.cs 252-297) writes, in the element's own order, the
    /// values the queued capture's record carries and the texts its element
    /// holds — the full-precision rotation rendering to six decimals, the
    /// vectors escaped as attribute values.
    #[test]
    fn the_detect_element_carries_the_ten_attributes_in_order() {
        let patterns = Patterns::new().unwrap();
        let mut doc = Doc::new();
        write_detect(&mut doc, &captured_detect(), &patterns).unwrap();
        assert_eq!(
            doc.out,
            r#"<DetectParams key="00000000-0000-0000-0000-00000000c3c3" pos="&lt;0.000000, 0.000000, 0.000000&gt;" linkNum="0" group="00000000-0000-0000-0000-000000000000" name="testfirstname testlastname" owner="00000000-0000-0000-0000-00000000c3c3" position="&lt;12.500000, 45.000000, 23.000000&gt;" rotation="&lt;0.000000, 0.000000, 0.021197, 0.999775&gt;" type="1" velocity="&lt;0.000000, 0.000000, 0.000000&gt;" />"#
        );
    }

    /// The `<Event>` element: the `Name` attribute, the `<param>` children in
    /// order, then the event's own `<DetectParams>` records.
    #[test]
    fn the_event_element_carries_name_then_params_then_detects() {
        let params = [StateValue::Int(1)];
        let record = captured_detect();
        let event = WriteEvent {
            name: "touch_start",
            params: &params,
            detect: &[record],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(
            doc.contains(
                r#"<EventQueue><Event Name="touch_start"><param type="System.Int32">1</param><DetectParams key="00000000-0000-0000-0000-00000000c3c3""#
            ),
            "the event's head is not the capture's shape"
        );
        assert!(
            doc.contains(
                r#" velocity="&lt;0.000000, 0.000000, 0.000000&gt;" /></Event></EventQueue>"#
            ),
            "the event's tail is not the capture's shape"
        );
    }

    /// The typed element's shape: the `type` attribute, the text between the
    /// open and close tags — the empty text as the open-close form the
    /// capture's empty-string plugins carry, and the list as its `<item>`
    /// children.
    #[test]
    fn the_typed_elements_carry_the_type_and_the_text() {
        let plugins = [
            StateValue::Text(String::new()),
            StateValue::List(vec![StateValue::Bool(true)]),
        ];
        let state = XmlState {
            plugins: &plugins,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(
            doc.contains(
                r#"<Plugins><plugin type="System.String"></plugin><plugin type="list"><item type="System.Boolean">True</item></plugin></Plugins>"#
            ),
            "the plugins are not the capture's shape"
        );
    }

    /// Texts and attribute values escape through the document's own paths:
    /// the text nodes by the text table, the event name by the attribute
    /// table.
    #[test]
    fn texts_and_attributes_escape_in_the_document() {
        let plugins = [StateValue::Text("a<b>&c\"d'e".to_owned())];
        let state = XmlState {
            plugins: &plugins,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(
            doc.contains(r#"<plugin type="System.String">a&lt;b&gt;&amp;c"d'e</plugin>"#),
            "the plugin text is not escaped by the text table"
        );
        let event = WriteEvent {
            name: "a\"b&c<d",
            params: &[],
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        // The event carries no params and no detects, so the pin appends no
        // child and `OuterXml` self-closes the element (XMRInstCapture.cs
        // 158-171); the escaped name still proves the attribute table.
        assert!(
            doc.contains(r#"<Event Name="a&quot;b&amp;c&lt;d" />"#),
            "the event name is not escaped by the attribute table"
        );
    }

    /// The optional elements follow the capture's rules: `mEvtDly` only when
    /// not `0.0` — `-0.0` included in that comparison the way C#'s is
    /// (XMRInstCapture.cs 118-123) — `LHeapUse` only when positive
    /// (186-191), `scrpTime` always (110-116), `DetectArray` only when the
    /// capture had one, and the empty queue and plugins as the empty element.
    #[test]
    fn the_optional_elements_follow_the_pins_rules() {
        for delay in [0.0, -0.0] {
            let state = XmlState {
                min_event_delay: delay,
                ..minimal()
            };
            let doc = write_xml_state(&state).unwrap();
            assert!(!doc.contains("<mEvtDly>"), "mEvtDly written for {delay}");
        }
        let state = XmlState {
            min_event_delay: 0.5,
            ..minimal()
        };
        assert!(
            write_xml_state(&state)
                .unwrap()
                .contains("<mEvtDly>0.5</mEvtDly>")
        );
        let state = XmlState {
            min_event_delay: -0.25,
            ..minimal()
        };
        assert!(
            write_xml_state(&state)
                .unwrap()
                .contains("<mEvtDly>-0.25</mEvtDly>")
        );

        for heap in [0, -3, i32::MIN] {
            let state = XmlState {
                local_heap_use: heap,
                ..minimal()
            };
            let doc = write_xml_state(&state).unwrap();
            assert!(!doc.contains("<LHeapUse>"), "LHeapUse written for {heap}");
        }
        let state = XmlState {
            local_heap_use: 7,
            ..minimal()
        };
        assert!(
            write_xml_state(&state)
                .unwrap()
                .contains("<LHeapUse>7</LHeapUse>")
        );

        for time in [0.0, 1234.5, -2.0] {
            let state = XmlState {
                script_time: time,
                ..minimal()
            };
            let doc = write_xml_state(&state).unwrap();
            assert!(doc.contains("<scrpTime>"), "scrpTime missing for {time}");
        }
        let state = XmlState {
            script_time: 1234.5,
            ..minimal()
        };
        assert!(
            write_xml_state(&state)
                .unwrap()
                .contains("<scrpTime>1234.5</scrpTime>")
        );

        let state = XmlState {
            running: false,
            do_gbl_init: true,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains("<Running>False</Running><DoGblInit>True</DoGblInit>"));

        let state = XmlState {
            detect: None,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(
            !doc.contains("<DetectArray>"),
            "DetectArray written for null"
        );
        let record = captured_detect();
        let state = XmlState {
            detect: Some(&[record]),
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains("<DetectArray><DetectParams "));
        assert!(doc.contains(" /></DetectArray>"));

        let doc = write_xml_state(&minimal()).unwrap();
        assert!(doc.contains("<EventQueue /><Plugins />"));
    }

    /// An empty top-level detect array takes the empty-element branch, the
    /// shape the pin's `doc.OuterXml` answers for a childless element
    /// (`fixtures/xmlstate/escape.txt`, the shape section, and the
    /// `AppendXMLDetectArray` call that appends nothing to it) — not the
    /// `<DetectArray></DetectArray>` a writer without the branch produces —
    /// and the reader reads the shape back as no records.
    #[test]
    fn the_empty_detect_array_writes_the_empty_element_shape() {
        let state = XmlState {
            detect: Some(&[]),
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains("<DetectArray />"), "{doc}");
        assert!(!doc.contains("<DetectArray>"), "{doc}");
        let parsed = parse(doc.as_bytes()).unwrap();
        assert!(parsed.detect.is_empty());
        assert_eq!(parsed.detect_skipped, 0);
    }

    /// An empty list writes the self-closing element the pin's `GetXMLObject`
    /// answers for it — `XMRInstCapture.cs` 321-339 creates the element, sets
    /// `type="list"` and appends no child for an empty list, so `OuterXml`
    /// gives `<param type="list" />` — and not `<param type="list"></param>`,
    /// which a writer that opens children unconditionally produces. A plugin
    /// entry carries the same value under the same rule, a list with one item
    /// still opens children, and both shapes read back as an empty list or an
    /// item rather than a refusal.
    #[test]
    fn an_empty_list_writes_the_self_closing_element() {
        let params = vec![StateValue::List(Vec::new())];
        let queue = vec![WriteEvent {
            name: "touch_start",
            params: &params,
            detect: &[],
        }];
        let state = XmlState {
            queue: &queue,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains(r#"<param type="list" />"#), "{doc}");
        assert!(!doc.contains(r#"<param type="list">"#), "{doc}");

        // The shape reads back as the empty list the pin's own reader answers
        // for it (`ExtractXMLObjectValue`, `XMRInstCtor.cs` 1336-1339).
        let parsed = parse(doc.as_bytes()).unwrap();
        assert_eq!(parsed.queue.len(), 1);
        assert_eq!(parsed.queue[0].params.len(), 1);
        assert!(
            matches!(&parsed.queue[0].params[0], ParamValue::List(items) if items.is_empty()),
            "{:?}",
            parsed.queue[0].params[0]
        );

        // A plugin entry is the same element under a different tag.
        let plugins = vec![StateValue::List(Vec::new())];
        let state = XmlState {
            plugins: &plugins,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains(r#"<plugin type="list" />"#), "{doc}");
        assert!(!doc.contains(r#"<plugin type="list">"#), "{doc}");

        // The branch is for the empty list alone: one item opens children.
        let params = vec![StateValue::List(vec![StateValue::Int(7)])];
        let queue = vec![WriteEvent {
            name: "touch_start",
            params: &params,
            detect: &[],
        }];
        let state = XmlState {
            queue: &queue,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        assert!(doc.contains(r#"<param type="list">"#), "{doc}");
        assert!(
            doc.contains(r#"<item type="System.Int32">7</item>"#),
            "{doc}"
        );
        let parsed = parse(doc.as_bytes()).unwrap();
        assert!(
            matches!(&parsed.queue[0].params[0], ParamValue::List(items) if items.len() == 1),
            "{:?}",
            parsed.queue[0].params[0]
        );
    }

    /// The optional elements sit where `GetExecutionState` puts them
    /// (XMRInstCapture.cs 110-191): scrpTime, mEvtDly, Permissions,
    /// DetectArray, EventQueue, Plugins, ExperienceKey, LHeapUse, each after
    /// the one before it. The captures never carry mEvtDly or LHeapUse, so
    /// no byte comparison pins those two positions; this does.
    #[test]
    fn the_optional_elements_sit_at_the_pins_positions() {
        let record = captured_detect();
        let event = WriteEvent {
            name: "e",
            params: &[],
            detect: &[],
        };
        let plugins = [StateValue::Int(1)];
        let state = XmlState {
            min_event_delay: 0.5,
            detect: Some(&[record]),
            queue: &[event],
            plugins: &plugins,
            local_heap_use: 7,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        let needles = [
            "<scrpTime>",
            "<mEvtDly>",
            "<Permissions ",
            "<DetectArray>",
            "<EventQueue>",
            "<Plugins>",
            "<ExperienceKey>",
            "<LHeapUse>",
        ];
        let mut last = 0;
        for needle in needles {
            let at = doc
                .find(needle)
                .unwrap_or_else(|| panic!("the document carries no {needle}"));
            assert!(
                at > last,
                "{needle} does not sit after the element before it"
            );
            last = at;
        }
    }

    // ── The bounds ──────────────────────────────────────────────────────────

    /// The queue bound refuses the 1,025th event and writes the 1,024th.
    #[test]
    fn the_queue_bound_refuses_past_a_thousand_twenty_four() {
        let events: Vec<WriteEvent> = (0..=STATE_QUEUE_EVENTS)
            .map(|_| WriteEvent {
                name: "e",
                params: &[],
                detect: &[],
            })
            .collect();
        let state = XmlState {
            queue: &events,
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_QUEUE
            }
        );
        let events: Vec<WriteEvent> = (0..STATE_QUEUE_EVENTS)
            .map(|_| WriteEvent {
                name: "e",
                params: &[],
                detect: &[],
            })
            .collect();
        let state = XmlState {
            queue: &events,
            ..minimal()
        };
        assert!(write_xml_state(&state).is_ok());
    }

    /// The parameter bound refuses the 65th parameter of one event and
    /// writes the 64th.
    #[test]
    fn the_param_bound_refuses_past_sixty_four() {
        let params: Vec<StateValue> = (0..=STATE_EVENT_PARAMS)
            .map(|index| StateValue::Int(index as i32))
            .collect();
        let event = WriteEvent {
            name: "e",
            params: &params,
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_PARAMS
            }
        );
        let params: Vec<StateValue> = (0..STATE_EVENT_PARAMS)
            .map(|index| StateValue::Int(index as i32))
            .collect();
        let event = WriteEvent {
            name: "e",
            params: &params,
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert!(write_xml_state(&state).is_ok());
    }

    /// The detect bound refuses the 257th record at the top level and inside
    /// one event, and writes 256 in both places.
    #[test]
    fn the_detect_bound_refuses_past_two_hundred_fifty_six() {
        let records: Vec<DetectParam> = (0..=STATE_DETECT_RECORDS)
            .map(|index| {
                let mut record = captured_detect();
                record.link_num = index as i32;
                record
            })
            .collect();
        let state = XmlState {
            detect: Some(&records),
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_DETECTS
            }
        );
        let event = WriteEvent {
            name: "e",
            params: &[],
            detect: &records,
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_DETECTS
            }
        );
        let records: Vec<DetectParam> = records
            .into_iter()
            .take(STATE_DETECT_RECORDS as usize)
            .collect();
        let state = XmlState {
            detect: Some(&records),
            ..minimal()
        };
        assert!(write_xml_state(&state).is_ok());
        let event = WriteEvent {
            name: "e",
            params: &[],
            detect: &records,
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert!(write_xml_state(&state).is_ok());
    }

    /// The plugin bound refuses the 1,025th entry and writes the 1,024th.
    #[test]
    fn the_plugin_bound_refuses_past_a_thousand_twenty_four() {
        let plugins: Vec<StateValue> = (0..=STATE_PLUGIN_ENTRIES)
            .map(|index| StateValue::Int(index as i32))
            .collect();
        let state = XmlState {
            plugins: &plugins,
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_PLUGINS
            }
        );
        let plugins: Vec<StateValue> = (0..STATE_PLUGIN_ENTRIES)
            .map(|index| StateValue::Int(index as i32))
            .collect();
        let state = XmlState {
            plugins: &plugins,
            ..minimal()
        };
        assert!(write_xml_state(&state).is_ok());
    }

    /// The value bound counts the typed values the reader charges: the
    /// parameter and its 262,144 items are 262,145 and refuse; the parameter
    /// and 262,143 items are exactly 262,144 and write.
    #[test]
    fn the_value_bound_refuses_one_value_past_the_count() {
        let items: Vec<StateValue> =
            std::iter::repeat_n(StateValue::Int(0), STATE_VALUES as usize).collect();
        let param = StateValue::List(items);
        let event = WriteEvent {
            name: "e",
            params: &[param],
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_VALUES
            }
        );
        let items: Vec<StateValue> =
            std::iter::repeat_n(StateValue::Int(0), (STATE_VALUES - 1) as usize).collect();
        let param = StateValue::List(items);
        let event = WriteEvent {
            name: "e",
            params: &[param],
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        // The bound is the count, not the bytes: the document is past eight
        // megabytes and still under the sixteen.
        assert!(((STATE_DOC_BYTES / 2) as usize) < doc.len());
    }

    /// The depth bound: a chain whose innermost value sits at recursion depth
    /// 253 refuses, and the chain at 252 writes — and the reader reads it
    /// back, which is what the bound is for. The element of the innermost
    /// value lands at level 4 + 252 = 256, the reader's own limit.
    #[test]
    fn the_depth_bound_refuses_one_level_past_it_and_the_reader_reads_the_bound() {
        let mut deep = StateValue::Int(7);
        for _ in 0..STATE_LIST_DEPTH {
            deep = StateValue::List(vec![deep]);
        }
        let event = WriteEvent {
            name: "e",
            params: &[deep],
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_LIST_DEPTH
            }
        );

        let mut chain = StateValue::Int(7);
        for _ in 0..STATE_LIST_DEPTH - 1 {
            chain = StateValue::List(vec![chain]);
        }
        let event = WriteEvent {
            name: "e",
            params: &[chain],
            detect: &[],
        };
        let state = XmlState {
            queue: &[event],
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        let parsed = parse(doc.as_bytes()).unwrap();
        let mut want = ParamValue::Integer(7);
        for _ in 0..STATE_LIST_DEPTH - 1 {
            want = ParamValue::List(vec![want]);
        }
        assert_eq!(parsed.queue[0].params[0], want);
    }

    /// The document bound refuses a text past sixteen million bytes.
    #[test]
    fn the_document_bound_refuses_past_sixteen_megabytes() {
        let big = StateValue::Text("x".repeat(STATE_DOC_BYTES as usize + 1));
        let state = XmlState {
            plugins: &[big],
            ..minimal()
        };
        assert_eq!(
            write_xml_state(&state).unwrap_err(),
            Failure::Limit {
                id: YENGINE_STATE_DOC_BYTES
            }
        );
    }

    /// The snapshot's base64 is charged once, not twice: a blob just under
    /// the codec's own cap writes, though its encoded text alone is past
    /// half the document's bound. The double charge this replaces refused
    /// the write under `yengine.state-doc-bytes` at any blob past roughly
    /// six million bytes, though the LIMITS row places the document's bound
    /// above the codec's cap and the text it encodes to.
    #[test]
    fn the_snapshot_base64_is_charged_once() {
        // The four strings sit under the codec's per-string cap and carry
        // distinct content, so the reference table writes each as its own
        // string; together they hold the blob just under `MIGRATE_BYTES`
        // with room for the slots and the header.
        let cap = MIGRATE_STRING as usize;
        let strings = Rc::new(ArrayData {
            code: "st",
            items: vec![
                Encode::Str(Rc::from("y".repeat(cap))),
                Encode::Str(Rc::from("z".repeat(cap))),
                Encode::Str(Rc::from("w".repeat(cap))),
                Encode::Str(Rc::from("v".repeat(cap - 97_152))),
            ],
        });
        let arrays: [Option<&Rc<ArrayData>>; 11] = [
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(&strings),
            None,
            None,
            None,
        ];
        let mut sizes = [0; 11];
        sizes[7] = 4;
        let state = XmlState {
            globals_sizes: sizes,
            globals_arrays: arrays,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();

        // The document carries the blob's own encoding, counted once.
        let blob = write_migrate_out_blob(None, false, 0, -1, arrays, -1).unwrap();
        let start = doc.find("<Snapshot>").unwrap() + "<Snapshot>".len();
        let end = doc.rfind("</Snapshot>").unwrap();
        let encoded = &doc[start..end];
        // The base64 length, `div_ceil` for the same `(n + 2) / 3` the
        // writer charges: four characters per group of three bytes, padding
        // included.
        assert_eq!(encoded.len(), blob.len().div_ceil(3) * 4);
        assert_eq!(encoded, STANDARD.encode(&blob).as_str());
        // The encoded text alone is past half the bound — the point the
        // double charge refused — and the whole document still fits under it.
        assert!(encoded.len() > (STATE_DOC_BYTES / 2) as usize);
        assert!((doc.len() as u64) < STATE_DOC_BYTES);
    }

    // ── The round trips ─────────────────────────────────────────────────────

    /// Every value the writer carries, written as one plugin and read back
    /// through the reader's allow-list: each `type` attribute resolves to its
    /// own [`ParamValue`], none falls to null and none fails the document.
    #[test]
    fn every_type_name_the_writer_emits_resolves_through_the_reader() {
        let variants = [
            StateValue::Bool(true),
            StateValue::Int(-5),
            StateValue::Long(i64::MIN),
            StateValue::Float(0.1),
            StateValue::Double(1.5),
            StateValue::Text("a<b>&c\"d".to_owned()),
            StateValue::LslInt(3),
            StateValue::LslFloat(1.5),
            StateValue::LslText("s".to_owned()),
            StateValue::Vector([12.5, 45.0, 23.0]),
            StateValue::Rotation([0.0, 0.0, 0.5, 0.5]),
            StateValue::Uuid(Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap()),
            StateValue::List(vec![StateValue::Bool(true)]),
        ];
        let state = XmlState {
            plugins: &variants,
            ..minimal()
        };
        let doc = write_xml_state(&state).unwrap();
        let parsed = parse(doc.as_bytes()).unwrap();
        let want = [
            ParamValue::Bool(true),
            ParamValue::Integer(-5),
            ParamValue::Long(i64::MIN),
            ParamValue::Single(0.1),
            ParamValue::Float(1.5),
            ParamValue::Text("a<b>&c\"d".to_owned()),
            ParamValue::Integer(3),
            ParamValue::Float(1.5),
            ParamValue::Text("s".to_owned()),
            ParamValue::Vector([12.5, 45.0, 23.0]),
            ParamValue::Rotation([0.0, 0.0, 0.5, 0.5]),
            ParamValue::Uuid(Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap()),
            ParamValue::List(vec![ParamValue::Bool(true)]),
        ];
        assert_eq!(parsed.plugins, want);
    }

    /// A rich document round-trips through the reader: every field the
    /// writer took goes back out, the marker's code and the arrays with it.
    #[test]
    fn a_rich_document_round_trips_through_the_reader() {
        let item = Uuid::parse_str("00000000-0000-0000-0000-000000002791").unwrap();
        let asset = Uuid::parse_str("00000000-0000-0000-0000-000000002792").unwrap();
        let granter = Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap();
        let experience = Uuid::parse_str("00000000-0000-0000-0000-00000000e5e5").unwrap();
        let key = Uuid::parse_str("00000000-0000-0000-0000-00000000c3c3").unwrap();
        let globals = [Global {
            name: "gRate".to_owned(),
            type_name: "iarFloats".to_owned(),
            index: 0,
        }];
        let floats = Rc::new(ArrayData {
            code: "do",
            items: vec![Encode::Double(2.5)],
        });
        let mut globals_arrays: [Option<&Rc<ArrayData>>; 11] = [None; 11];
        globals_arrays[2] = Some(&floats);
        let mut record = captured_detect();
        record.key = key;
        record.name = "rec".to_owned();
        record.link_num = 2;
        record.position = [1.5, 2.5, 3.5];
        record.rotation = [0.0, 0.0, 0.5, 0.5];
        let params = [
            StateValue::Int(1),
            StateValue::LslFloat(1.5),
            StateValue::Text("a<b".to_owned()),
            StateValue::Vector([12.5, 45.0, 23.0]),
            StateValue::Uuid(key),
            StateValue::List(vec![StateValue::Bool(true)]),
        ];
        let plugins = [
            StateValue::Text("listener".to_owned()),
            StateValue::Int(7),
            StateValue::Bool(true),
            StateValue::Uuid(Uuid::nil()),
        ];
        let event = WriteEvent {
            name: "touch_start",
            params: &params,
            detect: &[record.clone()],
        };
        let state = XmlState {
            item,
            asset,
            source_hash: "ABC123DEF456",
            globals_sizes: [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
            globals: &globals,
            globals_arrays,
            eh_args: None,
            running: false,
            do_gbl_init: true,
            state_code: 3,
            event_code: 21,
            new_state_code: 5,
            script_time: 12.5,
            min_event_delay: -0.25,
            permissions: StatePermissions { granter, mask: 7 },
            detect: Some(&[record.clone()]),
            queue: &[event],
            plugins: &plugins,
            experience_key: experience,
            local_heap_use: 1024,
        };
        let doc = write_xml_state(&state).unwrap();
        let parsed = parse(doc.as_bytes()).unwrap();
        assert_eq!(parsed.asset, asset.to_string());
        assert_eq!(parsed.source_hash, "ABC123DEF456");
        assert_eq!(parsed.state_schema_version, "1");
        assert_eq!(parsed.migration_version, "12");
        assert_eq!(
            parsed.globals_signature,
            "sz=0,0,1,0,0,0,0,0,0,0,0;iarFloats:0=gRate"
        );
        assert_eq!(parsed.api_fingerprint, "LS,LSL,MOD,OSSL");
        assert!(!parsed.running);
        assert!(parsed.do_gbl_init);
        assert_eq!(parsed.scrp_time, Some(12.5));
        assert_eq!(parsed.min_event_delay, Some(-0.25));
        assert_eq!(parsed.permissions, StatePermissions { granter, mask: 7 });
        assert_eq!(parsed.detect.len(), 1);
        assert_eq!(parsed.detect[0], record);
        assert_eq!(parsed.detect_skipped, 0);
        assert_eq!(parsed.queue.len(), 1);
        assert_eq!(parsed.queue[0].name, "touch_start");
        assert_eq!(
            parsed.queue[0].params,
            [
                ParamValue::Integer(1),
                ParamValue::Float(1.5),
                ParamValue::Text("a<b".to_owned()),
                ParamValue::Vector([12.5, 45.0, 23.0]),
                ParamValue::Uuid(key),
                ParamValue::List(vec![ParamValue::Bool(true)]),
            ]
        );
        assert_eq!(parsed.queue[0].detect, [record.clone()]);
        assert_eq!(parsed.queue[0].detect_skipped, 0);
        assert_eq!(
            parsed.plugins,
            [
                ParamValue::Text("listener".to_owned()),
                ParamValue::Integer(7),
                ParamValue::Bool(true),
                ParamValue::Uuid(Uuid::nil()),
            ]
        );
        assert_eq!(parsed.experience_key, Some(experience));
        assert_eq!(parsed.local_heap_use, Some(1024));
        // The blob: the marker's code, the flag, the codes and the array.
        let handler = decode(&parsed.snapshot).unwrap();
        assert_eq!(handler.migration_version, 12);
        assert!(handler.do_gbl_init);
        assert_eq!(handler.state_code, 3);
        assert_eq!(handler.event_code, 21);
        assert_eq!(handler.new_state_code, Some(5));
        assert!(matches!(handler.eh_args(), CodecValue::Null));
        assert_eq!(
            handler.arrays().get(GlobalArray::Floats, 0),
            Some(CodecValue::F64(2.5f64.to_bits()))
        );
        assert!(handler.arrays().get(GlobalArray::Arrays, 0).is_none());
    }
}
