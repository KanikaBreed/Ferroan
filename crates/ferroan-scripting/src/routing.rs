// Copyright (c) Contributors, http://opensimulator.org/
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
// The routing decision is ported from Scene.Inventory.cs. Cite its lines
// 108-202. The text is licenses/OpenSimulator-BSD-3-Clause.txt.

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//   (ResolveScriptEngine, lines 108-202)
//   and
//   Source/OpenSim.Framework/ScriptCompileTarget.cs
//   (ScriptEngineChoices, lines 187-262)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a.
// The routing decision remains available under BSD-3-Clause. The engine-choice
// flag decode remains available under MPL-2.0. Both form part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0 AND BSD-3-Clause

//! Engine routing and the refusal of a script only YEngine can compile
//! (P4.29, Q294, [D125](../../../docs/DECISIONS.md)).
//!
//! [`resolve_engine`] is `Scene.ResolveScriptEngine`
//! (`Scene.Inventory.cs` 108-202) over the two engines this routing considers,
//! YEngine and Phlox: the engine a script reaches from its saved choice, its
//! first-line header, saved state and the region's default. [`EngineLayout`]
//! carries the region's engine layout — its default engine, its loaded
//! engines and their registration order — and the item's saved state, and
//! `flags` is the script item's flags.
//!
//! The pin reads the header from the asset the way the rez path decodes it:
//! `Utils.BytesToString` (`SceneObjectPartInventory.cs` 553) turns the asset
//! into a string with replacement, and `ResolveScriptEngine` parses that
//! string, so [`header_engine`] decodes the first line with replacement too
//! and an invalid byte after a valid header still names its engine. A source
//! over the `script.chunk-bytes` bound
//! ([LIMITS.md](../../../docs/LIMITS.md)) is not scanned: the executor
//! refuses it before it reaches routing, and routing copies none of its text.
//!
//! A script is YEngine-only when [`resolve_engine`] gives YEngine and `slua`'s
//! compile refuses it. [`refuse_yengine_only_if`] ties the two together: when
//! the script would route to YEngine and the compile refused, it reports the
//! refusal under [`YENGINE_ONLY_ROUTE`] naming the object, the item and the
//! reason, and the caller does not start the script. The operator keeps that
//! object on a C# region until it is ported. Any other compile failure is an
//! ordinary error and this leaves it alone.
//!
//! The route is not a catalog id: [`ferroan_diag::refuse`] and
//! [`ferroan_diag::drop_bound`] take counts, and a catalog id needs a
//! [LIMITS.md](../../../docs/LIMITS.md) entry. The report goes through
//! [`ferroan_diag::log_boundary`]. The reason bound is a bound on external
//! text, so it carries its own row: a reason longer than
//! [`REFUSAL_REASON_BYTES`] is cut at a character boundary and reported as a
//! [`SCRIPT_REFUSAL_REASON_BYTES`] truncate.

use std::fmt;

use ferroan_diag::{Action, Hit, Kind, SCRIPT_REFUSAL_REASON_BYTES, hit, log_boundary};
use uuid::Uuid;

use crate::executor::CHUNK_BYTES;

/// The mask of the engine number a script item saves (`ScriptEngineChoices.Mask`).
const CHOICE_MASK: u32 = 0x0E00_0000;
/// The position of the lowest bit of [`CHOICE_MASK`] (`ScriptEngineChoices.Shift`).
const CHOICE_SHIFT: u32 = 25;
/// `ScriptEngineChoices.YEngine`.
const CHOICE_YENGINE: u32 = 1;
/// `ScriptEngineChoices.Phlox`.
const CHOICE_PHLOX: u32 = 2;
/// The one header alias a loaded Phlox answers to
/// (`PhloxEngineHeader.PhloxAlias`). YEngine implements no alias: it does not
/// implement `IScriptEngineSelection`.
const PHLOX_HEADER_ALIAS: &str = "Phlox";

/// A script engine `ResolveScriptEngine` chooses between at the pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// `XMREngine.ScriptEngineName`.
    YEngine,
    /// `PhloxEngine.ScriptEngineName`.
    Phlox,
}

impl Engine {
    /// The engine's `ScriptEngineName`, the name a header, a saved choice or
    /// the default engine config compares against.
    pub fn name(self) -> &'static str {
        match self {
            Engine::YEngine => "YEngine",
            Engine::Phlox => "InWorldz.Phlox",
        }
    }
}

/// The engine a script item's flags save, decoded from bits 25 to 27
/// (`ScriptEngineChoices.FromFlags`). `None` for no choice and for a number the
/// fixed table does not know.
pub fn choice_from_flags(flags: u32) -> Option<Engine> {
    let code = (flags & CHOICE_MASK) >> CHOICE_SHIFT;
    match code {
        CHOICE_YENGINE => Some(Engine::YEngine),
        CHOICE_PHLOX => Some(Engine::Phlox),
        _ => None,
    }
}

/// The engine a script's first line names, the parse `ResolveScriptEngine`
/// shares with YEngine (`Scene.Inventory.cs` 146-165). It is the text before
/// the colon, trimmed at the end, or `None` when the source does not carry a
/// first-line header: a source that starts `//` with a newline past index 5 and
/// a colon at index 3 or later in the trimmed slice up to the newline.
///
/// The pin parses the string `Utils.BytesToString` gives it
/// (`SceneObjectPartInventory.cs` 553), which decodes the asset with
/// replacement: an invalid byte becomes U+FFFD and the rest of the line still
/// parses, so a `//YEngine:` header followed by an invalid byte names
/// YEngine here as it does there. The pin's `String.Trim`/`TrimEnd` and the
/// trim here agree on whitespace over the whole codepoint range — the sets
/// are the Unicode White_Space property, NEL (U+0085) included — and the
/// fixture's `raw_bytes_nel_*` cases record the pin routing a NEL-adjacent
/// header to its engine. A source over the `script.chunk-bytes`
/// bound ([LIMITS.md](../../../docs/LIMITS.md)) is not scanned at all: the
/// executor refuses such a source before it reaches routing
/// (`admit_source_len`), and routing copies none of its text.
pub fn header_engine(source: &[u8]) -> Option<String> {
    // The existing script input bound: a source the executor would refuse is
    // not scanned and not copied here.
    if source.len() > CHUNK_BYTES as usize {
        return None;
    }
    // `scriptSource.StartsWith("//")`.
    if source.get(..2) != Some(&b"//"[..]) {
        return None;
    }
    let line_end = source.iter().position(|byte| *byte == b'\n')?;
    if line_end <= 5 {
        return None;
    }
    // `scriptSource[2..lineEnd].Trim()` over the decoded string. A newline
    // byte is never part of a multi-byte UTF-8 sequence, so the first `\n`
    // byte ends the same line the decoded string ends, and decoding the bytes
    // up to it with replacement gives the same characters the pin parses.
    let firstline = String::from_utf8_lossy(source.get(2..line_end)?)
        .trim()
        .to_owned();
    // `firstline.IndexOf(':')` counts characters, not bytes: past a
    // multi-byte character a byte index alone would let a colon the pin
    // places before index 3 reach this check.
    let mut colon = None;
    for (position, (byte, character)) in firstline.char_indices().enumerate() {
        if character == ':' {
            colon = Some((byte, position));
            break;
        }
    }
    let (byte, position) = colon?;
    if position < 3 {
        return None;
    }
    Some(firstline[..byte].trim_end().to_owned())
}

/// The region's engine layout and the item's saved state: the inputs
/// `ResolveScriptEngine` reads beyond the source and the item's flags.
#[derive(Clone, Debug)]
pub struct EngineLayout {
    /// `[Startup] DefaultScriptEngine` (`Scene.cs` 1077): the code default is
    /// `YEngine` when the key is absent, and the shipped ini sets
    /// `InWorldz.Phlox`. The name the region passes as `defaultEngine`.
    pub default_engine: String,
    /// `[YEngine] Enabled`: whether `XMREngine` is loaded.
    pub yengine_loaded: bool,
    /// `[InWorldz.Phlox] Enabled`: whether `PhloxEngine` is loaded.
    pub phlox_loaded: bool,
    /// The loaded engines in registration order, the order
    /// `RequestModuleInterfaces<IScriptModule>()` (`Scene.Inventory.cs` 109)
    /// returns. The saved-state step (177-188) iterates it: when the default
    /// is unavailable and two engines both hold the state, the engine
    /// registered first takes the script, not one at a fixed position. It
    /// lists exactly the loaded engines.
    pub module_order: Vec<Engine>,
    /// YEngine `HasSavedScriptState(item, asset)`; read only when YEngine is loaded.
    pub yengine_state: bool,
    /// Phlox `HasSavedScriptState(item, asset)`; read only when Phlox is loaded.
    pub phlox_state: bool,
}

impl EngineLayout {
    /// A layout with the given default engine and both engines loaded, no saved
    /// state, YEngine registered before Phlox as the pinned selection tests
    /// (`ScriptEngineChoiceSelectionTests.cs`) stack them. Used by the tests
    /// and by a region that keeps no saved state; a region carries its own
    /// registration order.
    pub fn new(default_engine: &str) -> Self {
        EngineLayout {
            default_engine: default_engine.to_owned(),
            yengine_loaded: true,
            phlox_loaded: true,
            module_order: vec![Engine::YEngine, Engine::Phlox],
            yengine_state: false,
            phlox_state: false,
        }
    }

    /// The layout a Ferroan region reads from its ini: `[Startup]
    /// DefaultScriptEngine` (the pin's code default is `YEngine`, `Scene.cs`
    /// 1077), and whether `[YEngine] Enabled` (`XMREngine.cs` 196-204) and
    /// `[InWorldz.Phlox] Enabled` (`PhloxEngine.cs` 251-258) load each
    /// engine; a missing section or key leaves that engine unloaded, as both
    /// engines read it.
    ///
    /// A Ferroan region keeps no saved state for either engine: the state
    /// files are the C# engines' own (`ScriptEngines/`), which a Ferroan
    /// region does not read, so both state flags are false and the saved-state
    /// step (`Scene.Inventory.cs` 176-188) never selects. The registration
    /// order is then never read; it lists the loaded engines, YEngine first.
    pub fn from_region(default_engine: &str, yengine_loaded: bool, phlox_loaded: bool) -> Self {
        let mut module_order = Vec::with_capacity(2);
        if yengine_loaded {
            module_order.push(Engine::YEngine);
        }
        if phlox_loaded {
            module_order.push(Engine::Phlox);
        }
        EngineLayout {
            default_engine: default_engine.to_owned(),
            yengine_loaded,
            phlox_loaded,
            module_order,
            yengine_state: false,
            phlox_state: false,
        }
    }
}

/// The routing inputs one default-script rez carries beyond the source and
/// the script item's id: the object the refusal names, the item's flags the
/// decision reads, and the region's engine layout.
///
/// The pin's rez path resolves the engine once and hands it to the engine
/// (`SceneObjectPartInventory.cs` 553-558); Ferroan's script thread makes the
/// same decision when the compile refuses, and the refusal names the object
/// and the item beside the reason.
#[derive(Clone, Debug)]
pub struct RezRouting {
    /// The object that owns the script item: the part
    /// `TriggerRezScript` (`SceneObjectPartInventory.cs` 557-558) names
    /// beside the item id. The refusal reports it.
    pub object: u64,
    /// The script item's flags (`TaskInventoryItem.Flags`): the bits
    /// `ResolveScriptEngine` reads for the saved engine choice (135-142) and
    /// the compile target (115-128).
    pub flags: u32,
    /// The region's engine layout: its default engine, its loaded engines and
    /// their registration order, and the saved state the item's asset holds.
    pub layout: EngineLayout,
}

/// The routing inputs one loaded prim's LSL item carries at the fresh region
/// start: the part that stores the item, the item's flags, and the region's
/// engine layout.
///
/// The pin's region start resolves the engine for every item it starts
/// (`SceneObjectPartInventory.CreateScriptInstance`, 551-553: `script =
/// Utils.BytesToString(asset.Data)`, then `scene.ResolveScriptEngine(engine,
/// script, item)` with `engine` the region's `DefaultScriptEngine`).
/// Ferroan's script thread makes the same decision when the compile refuses,
/// and the refusal names the part and the item beside the reason.
#[derive(Clone, Debug)]
pub struct StartRouting {
    /// The part `uuid` that stores the item. The refusal reports it.
    pub object: Uuid,
    /// The stored item's flags (`TaskInventoryItem.Flags`), the bits
    /// `ResolveScriptEngine` reads for the saved engine choice.
    pub flags: u32,
    /// The region's engine layout.
    pub layout: EngineLayout,
}

/// The engine `ResolveScriptEngine` (`Scene.Inventory.cs` 108-202) gives a
/// script, or `None` when no loaded engine takes it.
///
/// Step 1, the viewer compile target (115-128), selects nothing: YEngine does
/// not implement `IScriptEngineSelection` and Phlox leaves `AcceptsCompileTarget`
/// at its false default, so no loaded engine accepts a Luau target. Step 5,
/// `ClaimsScript` (193-200), selects nothing: Phlox returns false and YEngine
/// does not implement the interface. The four routes that reach YEngine are the
/// saved choice (step 2), the `//YEngine:` header (step 3), saved YEngine state
/// (step 4) and a YEngine default engine (step 6). A choice or a header for an
/// engine that is not loaded falls through to the steps below.
pub fn resolve_engine(source: &[u8], flags: u32, layout: &EngineLayout) -> Option<Engine> {
    // Step 2: the engine saved with the item, when that engine is loaded. A
    // choice for an engine that is not loaded falls through.
    if let Some(chosen) = choice_from_flags(flags).filter(|chosen| is_loaded(*chosen, layout)) {
        return Some(chosen);
    }
    // Step 3: the first line `//Name:`, when it names a loaded engine.
    if let Some(engine) = header_engine(source).and_then(|named| engine_for_header(&named, layout))
    {
        return Some(engine);
    }
    // The default module: the loaded engine whose name is the configured one.
    let default_module = default_module(layout);
    // Step 4: saved state, the default engine first, then the other loaded
    // engines in registration order (`Scene.Inventory.cs` 176-188 iterates
    // `RequestModuleInterfaces`, not a fixed engine order): when the default
    // is unavailable and two engines both hold the state, the engine the
    // region registered first takes the script.
    if let Some(module) = default_module.filter(|module| holds_state(*module, layout)) {
        return Some(module);
    }
    for engine in layout.module_order.iter().copied() {
        if Some(engine) == default_module {
            continue;
        }
        if holds_state(engine, layout) {
            return Some(engine);
        }
    }
    // Step 6: the default engine, which may be no loaded engine at all.
    default_module
}

/// Whether a script would route to YEngine, the first half of the YEngine-only
/// rule. The other half is `slua`'s compile refusing it.
pub fn yengine_only(source: &[u8], flags: u32, layout: &EngineLayout) -> bool {
    resolve_engine(source, flags, layout) == Some(Engine::YEngine)
}

/// The route a YEngine-only refusal is reported under. It is not a catalog id.
pub const YENGINE_ONLY_ROUTE: &str = "script.yengine-only";

/// The bound on the compiler diagnostic a refusal carries. The executor shim
/// writes its diagnostic into an `err` buffer of `ERR_BYTES` in `executor.rs`
/// (512 bytes, the trailing NUL included), and this constant ties to that
/// number, so the refusal bound and the buffer it restates cannot drift. A
/// reason from a compile refusal is already inside the buffer and is never
/// cut. A caller handing this module a longer reason has it cut at a
/// character boundary before the message is formatted, and the cut reports
/// [`SCRIPT_REFUSAL_REASON_BYTES`] as a truncate, so neither the report nor
/// the returned refusal retains unbounded text.
pub const REFUSAL_REASON_BYTES: usize = crate::executor::ERR_BYTES;

/// A refused script only YEngine can compile: it is not started, and the report
/// named the object, the item and the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// The route the report is logged under, [`YENGINE_ONLY_ROUTE`].
    pub route: &'static str,
    /// The message `log_boundary` received.
    pub message: String,
}

/// Refuse a script only YEngine can compile: report it under
/// [`YENGINE_ONLY_ROUTE`] naming the object, the item and the reason, and
/// return the refusal so the caller does not start the script.
///
/// The report goes through `ferroan_diag::log_boundary`; that it reaches the
/// diagnostic ring is proved in `tests/yengine_report.rs`, a binary whose one
/// test is the report: the ring keeps a route's first line per minute
/// process-wide, so only a sole reporter can claim its line.
///
/// The reason is the compiler diagnostic, which the shim bounds at
/// [`REFUSAL_REASON_BYTES`]; a longer reason is cut at a character boundary,
/// reported as a [`SCRIPT_REFUSAL_REASON_BYTES`] truncate, before it is
/// formatted, so neither the report nor the returned refusal retains
/// unbounded text. After the cut, every control character in the reason
/// becomes a space, so the report stays on one line.
pub fn refuse_yengine_only(
    object: impl fmt::Display,
    item: impl fmt::Display,
    reason: &str,
) -> Refusal {
    let mut reason = reason;
    if reason.len() > REFUSAL_REASON_BYTES {
        let mut end = REFUSAL_REASON_BYTES;
        while !reason.is_char_boundary(end) {
            end -= 1;
        }
        hit(&Hit {
            id: SCRIPT_REFUSAL_REASON_BYTES,
            kind: Kind::Hard,
            configured: u64::try_from(REFUSAL_REASON_BYTES).unwrap_or(u64::MAX),
            observed: u64::try_from(reason.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: YENGINE_ONLY_ROUTE,
            agent_id: None,
        });
        reason = &reason[..end];
    }
    // The compiler's diagnostic spans lines (`": Parse Errors:"`, then one
    // `"Line N:"` per error). The report is one line, so every control
    // character in the cut reason becomes a space.
    let reason: String = reason
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let message = format!(
        "object={object} item={item} reason={reason}: only YEngine can compile this script and Ferroan does not port YEngine; keep the object on a C# region until it is ported"
    );
    log_boundary(YENGINE_ONLY_ROUTE, &message);
    Refusal {
        route: YENGINE_ONLY_ROUTE,
        message,
    }
}

/// Refuse a script only YEngine can compile, or pass the compile result through.
///
/// `refused` is the reason `slua`'s compile gave, or `None` when it did not
/// refuse. When the script would route to YEngine and the compile refused, this
/// reports [`refuse_yengine_only`] and returns `Some(refusal)`; the caller does
/// not start the script. Otherwise it returns `None` and the caller handles the
/// compile result as an ordinary error.
pub fn refuse_yengine_only_if(
    source: &[u8],
    flags: u32,
    layout: &EngineLayout,
    object: impl fmt::Display,
    item: impl fmt::Display,
    refused: Option<&str>,
) -> Option<Refusal> {
    let reason = refused?;
    if resolve_engine(source, flags, layout) == Some(Engine::YEngine) {
        Some(refuse_yengine_only(object, item, reason))
    } else {
        None
    }
}

fn is_loaded(engine: Engine, layout: &EngineLayout) -> bool {
    match engine {
        Engine::YEngine => layout.yengine_loaded,
        Engine::Phlox => layout.phlox_loaded,
    }
}

fn holds_state(engine: Engine, layout: &EngineLayout) -> bool {
    match engine {
        Engine::YEngine => layout.yengine_loaded && layout.yengine_state,
        Engine::Phlox => layout.phlox_loaded && layout.phlox_state,
    }
}

fn default_module(layout: &EngineLayout) -> Option<Engine> {
    if layout.default_engine == Engine::YEngine.name() && layout.yengine_loaded {
        Some(Engine::YEngine)
    } else if layout.default_engine == Engine::Phlox.name() && layout.phlox_loaded {
        Some(Engine::Phlox)
    } else {
        None
    }
}

fn engine_for_header(named: &str, layout: &EngineLayout) -> Option<Engine> {
    // An engine is selected when its name equals the header, or a loaded engine
    // that implements IScriptEngineSelection lists the header as an alias.
    // YEngine implements no interface and so has no alias.
    if named == Engine::YEngine.name() && layout.yengine_loaded {
        return Some(Engine::YEngine);
    }
    if (named == Engine::Phlox.name() || named == PHLOX_HEADER_ALIAS) && layout.phlox_loaded {
        return Some(Engine::Phlox);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The routing cases `cargo xtask script-engine generate` wrote from the
    /// pin: the real `ScriptEngineChoices` flag decode and the
    /// `ResolveScriptEngine` steps, checked against the pinned selection tests.
    const FIXTURE_CASES: &str = include_str!("../../../fixtures/script-engine/cases.json");
    const FIXTURE_DIGEST: &str = include_str!("../../../fixtures/script-engine/digest.json");

    fn layout(default: &str) -> EngineLayout {
        EngineLayout::new(default)
    }

    fn choice(code: u32) -> u32 {
        code << CHOICE_SHIFT
    }

    /// The fixture's raw asset bytes, from the lowercase hex the oracle
    /// wrote. The fixture is this crate's own file, but the length stays
    /// inside the source bound like any other input.
    fn hex_bytes(hex: &str) -> Vec<u8> {
        assert!(hex.len().is_multiple_of(2), "odd hex length");
        assert!(
            hex.len() <= 2 * CHUNK_BYTES as usize,
            "hex longer than the source bound"
        );
        (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex digit"))
            .collect()
    }

    #[test]
    fn the_choice_is_bits_25_to_27_and_only_the_table_engines() {
        assert_eq!(choice_from_flags(0), None);
        assert_eq!(choice_from_flags(choice(1)), Some(Engine::YEngine));
        assert_eq!(choice_from_flags(choice(2)), Some(Engine::Phlox));
        // A number the table does not know is no choice.
        assert_eq!(choice_from_flags(choice(0)), None);
        assert_eq!(choice_from_flags(choice(3)), None);
        assert_eq!(choice_from_flags(choice(7)), None);
        // The choice bits do not touch the other flag bits.
        assert_eq!(
            choice_from_flags(0x4000_0100 | choice(1)),
            Some(Engine::YEngine)
        );
        assert_eq!(
            choice_from_flags(0x0100_0000 | choice(2)),
            Some(Engine::Phlox)
        );
    }

    #[test]
    fn the_header_is_the_first_line_name_past_a_colon() {
        assert_eq!(header_engine(b"//YEngine:\nx").as_deref(), Some("YEngine"));
        assert_eq!(header_engine(b"//Phlox:\nx").as_deref(), Some("Phlox"));
        assert_eq!(
            header_engine(b"//InWorldz.Phlox:\nx").as_deref(),
            Some("InWorldz.Phlox")
        );
        // Trailing space before the colon is trimmed off the name.
        assert_eq!(header_engine(b"//YEngine :\nx").as_deref(), Some("YEngine"));
        // NEL (U+0085, the UTF-8 bytes C2 85) trims as whitespace on both
        // sides, as the pinned `String.Trim`/`TrimEnd` do: the fixture's
        // `raw_bytes_nel_*` cases record the pin routing both to YEngine.
        assert_eq!(
            header_engine(b"//YEngine\xC2\x85:\nx").as_deref(),
            Some("YEngine")
        );
        assert_eq!(
            header_engine(b"//\xC2\x85YEngine:\nx").as_deref(),
            Some("YEngine")
        );
        // No header: no "//", no newline past index 5, or no colon at index 3
        // or later in the trimmed first line.
        assert_eq!(header_engine(b"x"), None);
        assert_eq!(header_engine(b"//\nshort"), None);
        assert_eq!(header_engine(b"//Y\nEngine:\nx"), None);
        // The first line "ab:xxxxxxx" puts its colon at index 2, before the
        // index a colon must reach.
        assert_eq!(header_engine(b"//ab:xxxxxxx\n"), None);
        // The name is what precedes the first colon.
        assert_eq!(header_engine(b"//Nobody:\nx").as_deref(), Some("Nobody"));
    }

    #[test]
    fn a_saved_choice_reaches_yengine_and_beats_the_header_and_default() {
        // A saved YEngine choice reaches YEngine over a Phlox header and a
        // Phlox default.
        assert_eq!(
            resolve_engine(b"//Phlox:\nx", choice(1), &layout("InWorldz.Phlox")),
            Some(Engine::YEngine)
        );
        assert_eq!(
            resolve_engine(b"x", choice(1), &layout("InWorldz.Phlox")),
            Some(Engine::YEngine)
        );
        // A saved Phlox choice reaches Phlox over a YEngine header.
        assert_eq!(
            resolve_engine(b"//YEngine:\nx", choice(2), &layout("YEngine")),
            Some(Engine::Phlox)
        );
    }

    #[test]
    fn a_header_reaches_yengine_when_no_choice_is_saved() {
        assert_eq!(
            resolve_engine(b"//YEngine:\nx", 0, &layout("InWorldz.Phlox")),
            Some(Engine::YEngine)
        );
        assert_eq!(
            resolve_engine(b"//Phlox:\nx", 0, &layout("YEngine")),
            Some(Engine::Phlox)
        );
    }

    #[test]
    fn saved_yengine_state_reaches_yengine() {
        let mut with_state = layout("InWorldz.Phlox");
        with_state.yengine_state = true;
        // Phlox default, Phlox holds no state: YEngine's saved state places it.
        assert_eq!(resolve_engine(b"x", 0, &with_state), Some(Engine::YEngine));
        // A YEngine default with saved state places it at the default-first step.
        let y_default = EngineLayout {
            yengine_state: true,
            ..layout("YEngine")
        };
        assert_eq!(resolve_engine(b"x", 0, &y_default), Some(Engine::YEngine));
    }

    #[test]
    fn a_yengine_default_engine_reaches_yengine() {
        assert_eq!(
            resolve_engine(b"x", 0, &layout("YEngine")),
            Some(Engine::YEngine)
        );
    }

    #[test]
    fn a_choice_or_header_for_an_engine_that_is_not_loaded_falls_through() {
        // Only YEngine is loaded. A saved Phlox choice falls through to the
        // YEngine default.
        let only_y = EngineLayout {
            default_engine: "YEngine".to_owned(),
            yengine_loaded: true,
            phlox_loaded: false,
            module_order: vec![Engine::YEngine],
            yengine_state: false,
            phlox_state: false,
        };
        assert_eq!(
            resolve_engine(b"x", choice(2), &only_y),
            Some(Engine::YEngine)
        );
        // A YEngine header still reaches YEngine when only YEngine is loaded.
        assert_eq!(
            resolve_engine(b"//YEngine:\nx", choice(2), &only_y),
            Some(Engine::YEngine)
        );

        // Only Phlox is loaded. A YEngine header falls through to the Phlox
        // default.
        let only_p = EngineLayout {
            default_engine: "InWorldz.Phlox".to_owned(),
            yengine_loaded: false,
            phlox_loaded: true,
            module_order: vec![Engine::Phlox],
            yengine_state: false,
            phlox_state: false,
        };
        assert_eq!(
            resolve_engine(b"//YEngine:\nx", 0, &only_p),
            Some(Engine::Phlox)
        );
    }

    #[test]
    fn a_yoption_body_is_not_a_routing_signal() {
        // On a Phlox-default region a yoption body with no header, no saved
        // choice and no saved YEngine state reaches Phlox at step 6.
        let body = b"yoption arrays\ninteger x;\n";
        assert_eq!(
            resolve_engine(body, 0, &layout("InWorldz.Phlox")),
            Some(Engine::Phlox)
        );
        // The same body with a saved YEngine choice reaches YEngine, because the
        // choice routes it, not the body.
        assert_eq!(
            resolve_engine(body, choice(1), &layout("InWorldz.Phlox")),
            Some(Engine::YEngine)
        );
    }

    #[test]
    fn no_loaded_engine_takes_a_script_whose_default_is_not_loaded() {
        // The default names YEngine, which is not loaded, and Phlox holds no
        // state and is not the default: ResolveScriptEngine returns null.
        let neither = EngineLayout {
            default_engine: "YEngine".to_owned(),
            yengine_loaded: false,
            phlox_loaded: true,
            module_order: vec![Engine::Phlox],
            yengine_state: false,
            phlox_state: false,
        };
        assert_eq!(resolve_engine(b"x", 0, &neither), None);
    }

    #[test]
    fn a_header_survives_the_replacement_decoding_the_pin_applies() {
        // `Utils.BytesToString` (SceneObjectPartInventory.cs 553) decodes the
        // asset with replacement, and ResolveScriptEngine parses that string:
        // a `//YEngine:` header followed by one invalid byte names YEngine in
        // the pinned method, so it must here too, on a Phlox-default region.
        // The fixture carries the raw-byte cases: the oracle decodes them
        // through the pinned `Utils.BytesToString` itself, and
        // `the_routing_matches_the_pin_fixture` compares these expectations
        // against that capture.
        assert_eq!(
            header_engine(b"//YEngine:\xFF\nx").as_deref(),
            Some("YEngine")
        );
        assert_eq!(
            resolve_engine(b"//YEngine:\xFF\nx", 0, &layout("InWorldz.Phlox")),
            Some(Engine::YEngine)
        );
        // The replacement character is part of the name when it precedes the
        // colon, and no loaded engine answers to it. On a region whose default
        // names no loaded engine the script then reaches no engine at all,
        // which it would not do had the header named YEngine.
        assert_eq!(
            header_engine(b"//\xFFYEngine:\nx").as_deref(),
            Some("\u{FFFD}YEngine")
        );
        let no_default = EngineLayout {
            default_engine: "NoEngine".to_owned(),
            ..layout("NoEngine")
        };
        assert_eq!(resolve_engine(b"//\xFFYEngine:\nx", 0, &no_default), None);
    }

    #[test]
    fn the_colon_index_the_header_check_uses_counts_characters() {
        // `firstline.IndexOf(':')` counts characters (Scene.Inventory.cs 152).
        // Two two-byte characters before the colon (é é, UTF-8 C3 A9) put it
        // at byte index 4 but character index 2, and the pin does not read a
        // header there.
        assert_eq!(header_engine(b"//\xC3\xA9\xC3\xA9:x\n"), None);
        // Past character index 3 the header reads, name included.
        assert_eq!(
            header_engine(b"//ab\xC3\xA9:x\n").as_deref(),
            Some("ab\u{e9}")
        );
    }

    #[test]
    fn a_source_past_the_script_bound_is_not_scanned() {
        // script.chunk-bytes (docs/LIMITS.md): the executor refuses a longer
        // source before it reaches routing, and routing does not scan or copy
        // a longer source's text either.
        let mut long = b"//YEngine:\nx\n".to_vec();
        long.resize(CHUNK_BYTES as usize + 1, b' ');
        assert_eq!(header_engine(&long), None);
        // A source at the bound is still scanned.
        let mut at_bound = b"//YEngine:\nx\n".to_vec();
        at_bound.resize(CHUNK_BYTES as usize, b' ');
        assert_eq!(header_engine(&at_bound).as_deref(), Some("YEngine"));
    }

    #[test]
    fn a_saved_state_tie_goes_to_the_engine_registered_first() {
        // The default names an engine that is not loaded, both loaded engines
        // hold the state: the pinned method iterates the loaded modules in
        // registration order (Scene.Inventory.cs 176-188), so the tie goes to
        // the first registered, not to a fixed engine.
        let phlox_first = EngineLayout {
            module_order: vec![Engine::Phlox, Engine::YEngine],
            yengine_state: true,
            phlox_state: true,
            ..layout("NoEngine")
        };
        assert_eq!(resolve_engine(b"x", 0, &phlox_first), Some(Engine::Phlox));
        let yengine_first = EngineLayout {
            module_order: vec![Engine::YEngine, Engine::Phlox],
            yengine_state: true,
            phlox_state: true,
            ..layout("NoEngine")
        };
        assert_eq!(
            resolve_engine(b"x", 0, &yengine_first),
            Some(Engine::YEngine)
        );
    }

    #[test]
    fn a_refusal_carries_the_compiler_bound_and_no_more() {
        // The reason is the compiler diagnostic, bounded by the shim's err
        // buffer; a longer reason is cut at a character boundary.
        let long = "x".repeat(REFUSAL_REASON_BYTES * 2);
        let refusal = refuse_yengine_only(1, 2, &long);
        let reason_at = refusal
            .message
            .find("reason=")
            .expect("reason in the message");
        let kept = &refusal.message[reason_at + "reason=".len()..];
        let kept = kept.strip_suffix(": only YEngine can compile this script and Ferroan does not port YEngine; keep the object on a C# region until it is ported").expect("suffix");
        assert_eq!(kept.len(), REFUSAL_REASON_BYTES);
        // The cut reports the bound as a truncate.
        assert!(ferroan_diag::metrics().contains(SCRIPT_REFUSAL_REASON_BYTES));
        // The cut lands on a character boundary: a reason of three-byte
        // characters keeps whole characters only.
        let wide = "世".repeat(REFUSAL_REASON_BYTES);
        let refusal = refuse_yengine_only(1, 2, &wide);
        assert!(
            refusal
                .message
                .contains(&"世".repeat(REFUSAL_REASON_BYTES / 3))
        );
        assert!(
            !refusal
                .message
                .contains(&"世".repeat(REFUSAL_REASON_BYTES / 3 + 1))
        );
    }

    #[test]
    fn a_refusal_names_the_object_the_item_and_the_reason() {
        let refusal = refuse_yengine_only(7, 42, "compile failed");
        assert_eq!(refusal.route, YENGINE_ONLY_ROUTE);
        assert!(refusal.message.contains("object=7"));
        assert!(refusal.message.contains("item=42"));
        assert!(refusal.message.contains("reason=compile failed"));
    }

    // The report's ring assertion is not here: the diagnostic ring is
    // process-wide and keeps a route's first line per minute, and these
    // tests report under the same route in parallel, so a bare route
    // membership cannot prove this call reported. tests/yengine_report.rs is
    // its own binary with this as the only report, and proves the call there.

    #[test]
    fn a_yengine_routed_refusal_is_refused_and_an_ordinary_error_is_not() {
        // YEngine-routed and refused: the refusal, not an ordinary error.
        let refusal = refuse_yengine_only_if(
            b"//YEngine:\nx",
            0,
            &layout("InWorldz.Phlox"),
            3,
            9,
            Some("compile failed"),
        );
        assert!(refusal.is_some());
        // Phlox-routed and refused: an ordinary error, no refusal.
        let ordinary = refuse_yengine_only_if(
            b"yoption arrays\n",
            0,
            &layout("InWorldz.Phlox"),
            3,
            9,
            Some("compile failed"),
        );
        assert!(ordinary.is_none());
        // YEngine-routed and not refused: nothing to refuse.
        let ran =
            refuse_yengine_only_if(b"//YEngine:\nx", 0, &layout("InWorldz.Phlox"), 3, 9, None);
        assert!(ran.is_none());
    }

    #[test]
    fn the_routing_matches_the_pin_fixture() {
        use sha2::{Digest, Sha256};

        // The digest covers cases.json exactly as the oracle wrote it, so a
        // stale or edited fixture fails here before any case is compared.
        let digest: serde_json::Value = serde_json::from_str(FIXTURE_DIGEST).expect("digest json");
        assert_eq!(
            digest["revision"].as_str().expect("revision"),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a",
            "the fixture is not generated at the Pin10 revision"
        );
        let want = digest["sha256"].as_str().expect("sha256");
        let got = format!("{:x}", Sha256::digest(FIXTURE_CASES.as_bytes()));
        assert_eq!(want, got, "cases.json does not match its digest");

        let cases: serde_json::Value = serde_json::from_str(FIXTURE_CASES).expect("cases json");
        let mut checked = 0;
        for case in cases["cases"].as_array().expect("cases array") {
            let name = case["name"].as_str().expect("name");
            let source = case["source"].as_str().expect("source");
            let flags = case["flags"].as_u64().expect("flags") as u32;
            let yengine_loaded = case["yengine_loaded"].as_bool().expect("yengine_loaded");
            let phlox_loaded = case["phlox_loaded"].as_bool().expect("phlox_loaded");
            // The registration order the oracle stacked the loaded engines in,
            // read from the fixture so the saved-state tie follows the pin.
            let module_order: Vec<Engine> = case["module_order"]
                .as_array()
                .expect("module_order array")
                .iter()
                .map(|engine| match engine.as_str().expect("engine name") {
                    "YEngine" => Engine::YEngine,
                    "InWorldz.Phlox" => Engine::Phlox,
                    other => {
                        panic!("{name}: the fixture names an engine this does not know, {other:?}")
                    }
                })
                .collect();
            let case_layout = EngineLayout {
                default_engine: case["default_engine"].as_str().expect("default").to_owned(),
                yengine_loaded,
                phlox_loaded,
                module_order,
                yengine_state: case["yengine_state"].as_bool().expect("yengine_state"),
                phlox_state: case["phlox_state"].as_bool().expect("phlox_state"),
            };
            // A raw-byte case carries the asset the way the rez path has it:
            // `source_hex` the bytes, `source` the string the pinned
            // `Utils.BytesToString` decoded them to (the oracle decodes
            // through the pinned dependency at the pin's package version).
            // The pinned decode strips one trailing NUL before it decodes
            // (UtilsConversions.cs 1894-1902), so the comparison and the
            // routing run on the bytes the pin's resolver parsed: the NUL
            // stripped, then decoded with replacement here.
            let got = match case.get("source_hex").and_then(|hex| hex.as_str()) {
                Some(hex) => {
                    let mut bytes = hex_bytes(hex);
                    if bytes.last() == Some(&0) {
                        bytes.pop();
                    }
                    assert_eq!(
                        String::from_utf8_lossy(&bytes),
                        case["source"].as_str().expect("source"),
                        "{name}: the Rust decode differs from the captured pin decode"
                    );
                    resolve_engine(&bytes, flags, &case_layout)
                }
                None => resolve_engine(source.as_bytes(), flags, &case_layout),
            };
            // `engine` is present for every case: a name, or null when no
            // loaded engine takes the script.
            let want = case.get("engine").and_then(|engine| engine.as_str());
            match want {
                Some("YEngine") => assert_eq!(got, Some(Engine::YEngine), "{name}"),
                Some("InWorldz.Phlox") => assert_eq!(got, Some(Engine::Phlox), "{name}"),
                None => assert_eq!(got, None, "{name}"),
                other => {
                    panic!("{name}: the fixture names an engine this does not know, {other:?}")
                }
            }
            checked += 1;
        }
        assert!(checked >= 30, "the fixture only carried {checked} cases");
    }

    #[test]
    fn a_yengine_routed_script_that_slua_refuses_is_refused() {
        // The header routes the script to YEngine. The yoption body is what
        // only YEngine can compile, so slua's LSL compiler refuses it, and the
        // pair is the refusal rather than an ordinary error.
        let source = b"//YEngine:\nyoption arrays\ninteger x = 1;\n";
        let case = layout("InWorldz.Phlox");
        assert_eq!(resolve_engine(source, 0, &case), Some(Engine::YEngine));

        // The refusal is the compile phase: the shim tells a compile refusal
        // from a run failure, and this is a compile refusal.
        let reason = match crate::executor::run_script(source, true, crate::RegionClock::default())
        {
            Err(crate::ExecError::Compile(reason)) => reason,
            other => panic!("expected slua to refuse the yoption source at compile, got {other:?}"),
        };
        let refusal =
            refuse_yengine_only_if(source, 0, &case, 7, 42, Some(&reason)).expect("refused");
        assert_eq!(refusal.route, YENGINE_ONLY_ROUTE);
        assert!(refusal.message.contains("object=7"));
        assert!(refusal.message.contains("item=42"));
    }

    #[test]
    fn a_refused_non_lsl_source_is_a_compile_refusal_on_its_own_route_too() {
        // The non-LSL branch: the yoption body is not Luau, so the Luau
        // compiler refuses it, and the shim reports that compile refusal with
        // code 3 there as on the LSL branch. A YEngine-routed refusal fires
        // on this branch as well: the answer is the refusal, not an ordinary
        // error. If the shim reported this branch's refusal as a run failure
        // (code 1), the match below would panic and the refusal would never
        // fire on this route.
        let source = b"//YEngine:\nyoption arrays\ninteger x = 1;\n";
        let case = layout("InWorldz.Phlox");
        assert_eq!(resolve_engine(source, 0, &case), Some(Engine::YEngine));
        let reason = match crate::executor::run_script(source, false, crate::RegionClock::default())
        {
            Err(crate::ExecError::Compile(reason)) => reason,
            other => panic!("expected the Luau compile to refuse the source, got {other:?}"),
        };
        let refusal =
            refuse_yengine_only_if(source, 0, &case, 7, 42, Some(&reason)).expect("refused");
        assert_eq!(refusal.route, YENGINE_ONLY_ROUTE);
        assert!(refusal.message.contains("object=7"));
        assert!(refusal.message.contains("item=42"));
        assert!(refusal.message.contains("reason="));
    }
}
