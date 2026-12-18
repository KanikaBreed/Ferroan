// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The rules of `llCastRay`'s Phlox body (Q471, P4.G8.8): the option walk,
//! the filter the engine is asked with and the answer list the hits shape,
//! read the way the pin reads them — `LSLSystemAPI.cs` 17580-17741 at Pin10
//! `7dbaf74dd6`, over `SlConst.cs` 339-352's `RC_*` values,
//! `LSLList.cs` 414-435's `GetLSLIntegerItem` and `LslConvert.cs` 22-27's
//! `FloatToInteger`. The frame's `scene_cast_ray` handler owns the scene side
//! — the owner, the host's group facts and the cast on the physics worker —
//! and this module is the body's own logic, pure over the values it is given.
//!
//! The body's rules, in its own order:
//!
//! - `dir = end - start`, `dist = dir.Length()`, and a ray whose `dist * dist`
//!   is under `1e-6` has no usable direction (a zero length gives NaN when it
//!   is normalized), so `[0]` answers before the engine is asked, as YEngine
//!   does (17586-17593);
//! - the options are read in pairs, the value of an index past the end being 0
//!   (`GetLSLIntegerItem`'s own bound): `RC_MAX_HITS` (3) the count,
//!   `RC_DETECT_PHANTOM` (1) the phantom ask, `RC_DATA_FLAGS` (2) the answer's
//!   extra elements and `RC_REJECT_TYPES` (0) the rejects; every other option
//!   is skipped (17603-17610);
//! - a count above `CastRayMaxHits` (256, 17578) is clamped to it, and a count
//!   at or below zero shouts "You must request at least one result from
//!   llCastRay." on DEBUG_CHANNEL through `ScriptShoutError` (269-273) — which
//!   the scene bridge has no counterpart for, as docs/found/Q471.md records —
//!   and answers the empty list (17612-17619);
//! - the four reject bits drop their filter flag, and `RC_DETECT_PHANTOM` adds
//!   `LSLPhantom`; a filter with nothing but `BackFaceCull` asks for no type at
//!   all and answers `[0]` without asking the engine (17627-17645);
//! - Jolt answers `SupportsRaycastWorldFiltered` true (`JoltScene.cs` 2380 at
//!   Pin9 41f18f983b), so the body always takes the filtered path: the count
//!   the engine is asked with is `min(256, count + ownPrims)`, the script's own
//!   linkset taking one more place per prim because the answer leaves it out
//!   (17647-17651);
//! - the hits come back sorted by depth (17662), the script's own part and
//!   linkset are skipped (17666-17677), and each hit that survives answers its
//!   key — the part's own, or its root's under `RC_GET_ROOT_KEY` (2) — as a key
//!   element, the type the pin's `llGetListEntryType` answers for the id's text
//!   (16126-16129, the text 17718 adds), its link number under
//!   `RC_GET_LINK_NUM` (4), its position and its normal under
//!   `RC_GET_NORMAL` (1). An id that is no live part answers the zero key, as
//!   the pin's gone part and gone presence do (17679-17708); the count stops
//!   the loop at `count` hits and the list ends with it (17729-17733);
//! - an exception anywhere inside the cast answers `[RCERR_CAST_TIME_EXCEEDED]`
//!   (-3, `SlConst.cs` 352) and one throttled log line per script per 60 s
//!   (`CountRefusedCastRay`, 17743-17764) — Ferroan's frame handler maps the
//!   worker's refusal and the null host onto the same answer, and throttles its
//!   log the same way: `Scene::log_cast_refused` writes one line per script per
//!   60 s over a map `script.cast-refused-logs` bounds, which
//!   docs/found/Q471.md and docs/limits/script.cast-refused-logs.md record.
//!
//! The filtered path's post-loop type filtering — the `!engineFilters` branches
//! at 17681-17690 and 17700 — has no Ferroan counterpart: every engine Ferroan
//! casts through is Jolt, which answers the filter true, so those branches are
//! the pin's fallback for an engine that cannot filter and never run here.
//!
//! Two readings the pin's list getters carry are reproduced exactly: an option
//! element that is a float goes through `FloatToInteger` — NaN and out of range
//! answering -2147483648 — and one that is text goes through
//! `Util.Encoding.CastToInt`, the port `crate::particles::cast_to_int` already
//! carries (its own recorded quirk aside, docs/found/Q506.md); an element of
//! any other kind answers 0, as the pin's type tests do. An index past the
//! list's end answers 0, so an odd-length options list reads its last pair's
//! value as 0.

use ferroan_physics::{
    FILTER_AGENT, FILTER_BACK_FACE_CULL, FILTER_LAND, FILTER_LSL_PHANTOM, FILTER_NONPHYSICAL,
    FILTER_PHYSICAL, WorldHit,
};
use ferroan_scripting::ListValue;
use uuid::Uuid;

/// `RC_REJECT_TYPES` (0, `SlConst.cs` 349): the option whose value carries the
/// four reject bits.
const RC_REJECT_TYPES: i32 = 0;
/// `RC_DETECT_PHANTOM` (1, 340): the option that asks for phantom and
/// volume-detect prims.
const RC_DETECT_PHANTOM: i32 = 1;
/// `RC_DATA_FLAGS` (2, 339): the option whose value carries the answer's extra
/// element bits.
const RC_DATA_FLAGS: i32 = 2;
/// `RC_MAX_HITS` (3, 344): the option whose value is the hit count.
const RC_MAX_HITS: i32 = 3;

/// `RC_GET_NORMAL` (1, 342): the data-flag bit that adds each hit's normal.
const RC_GET_NORMAL: i32 = 1;
/// `RC_GET_ROOT_KEY` (2, 343): the data-flag bit that answers the hit part's
/// root key instead of its own.
const RC_GET_ROOT_KEY: i32 = 2;
/// `RC_GET_LINK_NUM` (4, 341): the data-flag bit that adds each hit part's
/// link number.
const RC_GET_LINK_NUM: i32 = 4;

/// `RC_REJECT_AGENTS` (1, 345), `RC_REJECT_PHYSICAL` (2, 347),
/// `RC_REJECT_NONPHYSICAL` (4, 348) and `RC_REJECT_LAND` (8, 346): the four
/// reject bits of the `RC_REJECT_TYPES` value.
const RC_REJECT_AGENTS: i32 = 1;
const RC_REJECT_PHYSICAL: i32 = 2;
const RC_REJECT_NONPHYSICAL: i32 = 4;
const RC_REJECT_LAND: i32 = 8;

/// `CastRayMaxHits` (17578): the SL wiki's maximum for `RC_MAX_HITS`
/// (https://wiki.secondlife.com/wiki/LlCastRay), the count the body clamps to.
pub(crate) const CAST_RAY_MAX_HITS: i32 = 256;

/// `RCERR_CAST_TIME_EXCEEDED` (`SlConst.cs` 352): the answer the body's catch
/// gives any exception inside the cast — Second Life's "the raycast failed
/// because the parcel or agent has exceeded the maximum time allowed for
/// raycasting", and the generic error the pin's comment names it.
pub(crate) const RCERR_CAST_TIME_EXCEEDED: i32 = -3;

/// `LSLList.GetLSLIntegerItem` (`LSLList.cs` 414-435): an integer as it is, a
/// float through [`float_to_integer`], text through
/// `crate::particles::cast_to_int` — whose own recorded quirk (docs/found/
/// Q506.md) this path inherits — and a zero integer past the end or of any
/// other kind. Text that is not UTF-8 answers 0: the engine holds no such
/// string element for the pin's string test to read.
fn integer_item(list: &[ListValue], index: usize) -> i32 {
    match list.get(index) {
        Some(ListValue::Int(value)) => *value,
        Some(ListValue::Float(value)) => float_to_integer(*value),
        Some(ListValue::Text(text)) => match std::str::from_utf8(text) {
            Ok(text) => crate::particles::cast_to_int(text),
            Err(_) => 0,
        },
        _ => 0,
    }
}

/// `Util.LslConvert.FloatToInteger` (`LslConvert.cs` 22-27): NaN and out of
/// range give -2147483648, and the rest truncate toward zero.
fn float_to_integer(value: f32) -> i32 {
    if value.is_nan() || !(-2147483648.0..2147483648.0).contains(&value) {
        return i32::MIN;
    }
    value as i32
}

/// What the body's option walk and clamp leave (17600-17619): the count, the
/// data flags, the reject types and the phantom ask, and whether the count
/// tripped the `count <= 0` refusal — the pin's shout-and-empty-list answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Options {
    pub count: i32,
    pub data_flags: i32,
    pub reject_types: i32,
    pub detect_phantom: bool,
    pub invalid_count: bool,
}

/// The options walk (17603-17610) and the clamp (17612-17619), in the pin's
/// order: every pair is read — `i += 2` whether or not the option is one of
/// the four — and a count above [`CAST_RAY_MAX_HITS`] is clamped to it while a
/// count at or below zero is the refusal. The clamp before the refusal is the
/// pin's own `if`/`else if` shape: a count above 256 is never the refusal.
pub(crate) fn parse_options(list: &[ListValue]) -> Options {
    let mut count = 1;
    let mut data_flags = 0;
    let mut reject_types = 0;
    let mut detect_phantom = false;
    let mut index = 0;
    while index < list.len() {
        let opt = integer_item(list, index);
        if opt == RC_MAX_HITS {
            count = integer_item(list, index + 1);
        } else if opt == RC_DETECT_PHANTOM {
            detect_phantom = integer_item(list, index + 1) != 0;
        } else if opt == RC_DATA_FLAGS {
            data_flags = integer_item(list, index + 1);
        } else if opt == RC_REJECT_TYPES {
            reject_types = integer_item(list, index + 1);
        }
        index += 2;
    }
    let mut invalid_count = false;
    if count > CAST_RAY_MAX_HITS {
        count = CAST_RAY_MAX_HITS;
    } else if count <= 0 {
        invalid_count = true;
    }
    Options {
        count,
        data_flags,
        reject_types,
        detect_phantom,
        invalid_count,
    }
}

/// The engine filter the body builds (17627-17637): `BackFaceCull` always,
/// one flag per reject type the cast does not reject, and `LSLPhantom` when
/// the cast asks for phantom and volume-detect prims. `None` is the pin's
/// "nothing to hit" answer — a filter with no type flag at all, which returns
/// `[0]` without asking the engine (17639-17645).
pub(crate) fn filter_flags(reject_types: i32, detect_phantom: bool) -> Option<u32> {
    let reject_terrain = reject_types & RC_REJECT_LAND != 0;
    let reject_agents = reject_types & RC_REJECT_AGENTS != 0;
    let reject_nonphysical = reject_types & RC_REJECT_NONPHYSICAL != 0;
    let reject_physical = reject_types & RC_REJECT_PHYSICAL != 0;
    let mut filter = FILTER_BACK_FACE_CULL;
    if !reject_terrain {
        filter |= FILTER_LAND;
    }
    if !reject_agents {
        filter |= FILTER_AGENT;
    }
    if !reject_physical {
        filter |= FILTER_PHYSICAL;
    }
    if !reject_nonphysical {
        filter |= FILTER_NONPHYSICAL;
    }
    if detect_phantom {
        filter |= FILTER_LSL_PHANTOM;
    }
    if filter & !FILTER_BACK_FACE_CULL == 0 {
        return None;
    }
    Some(filter)
}

/// The ray's shape as the body computes it (17584-17593): `dir = end - start`,
/// `dist = dir.Length()` on the scalar path — `MathF.Sqrt` of the left-to-right
/// squared sum, the reading `crate::obb::unit_direction` carries for
/// `GetNewRezLocation` — and the short-ray test `dist * dist < 1e-6f`. A short
/// ray answers `[0]` before the engine is asked; `unit` is only meaningful when
/// `short` is false, and it is `dir * (1.0f / dist)`, the direction the pin
/// hands the engine (17650-17651).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Geometry {
    pub short: bool,
    pub unit: [f32; 3],
    pub dist: f32,
}

pub(crate) fn geometry(start: [f32; 3], end: [f32; 3]) -> Geometry {
    let dir = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
    let dist = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
    if dist * dist < 1e-6f32 {
        return Geometry {
            short: true,
            unit: [0.0; 3],
            dist,
        };
    }
    let inv = 1.0 / dist;
    Geometry {
        short: false,
        unit: [dir[0] * inv, dir[1] * inv, dir[2] * inv],
        dist,
    }
}

/// The count the engine is asked with (17651): `min(256, count + ownPrims)`.
/// The script's own linkset takes one more place per prim, because the answer
/// leaves the linkset out and its hits must not use up the script's count.
pub(crate) fn engine_count(count: i32, prim_count: i32) -> u32 {
    let sum = count.saturating_add(prim_count).min(CAST_RAY_MAX_HITS);
    u32::try_from(sum).unwrap_or(1)
}

/// The host part's group facts the loop reads: its own local id (the self
/// skip), its root's local id (the linkset skip — the group's identity is its
/// root's local id, as `part.ParentGroup == m_host.ParentGroup` is in the pin)
/// and `PrimCount` (`SceneObjectGroup.cs` 620-624, the group's part count,
/// which the engine's asked count adds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Host {
    pub local_id: u32,
    pub root_local: u32,
    pub prim_count: i32,
}

/// One hit part's facts the loop reads (17679-17694): the part's own uuid,
/// its group's root uuid (`part.ParentGroup.UUID`, `SceneObjectGroup.cs`
/// 2033-2035 — the root part's own), the group's root local id for the
/// linkset skip, and the part's `LinkNum`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HitPart {
    pub uuid: Uuid,
    pub root_uuid: Uuid,
    pub root_local: u32,
    pub link_num: i32,
}

/// The pin's answer loop (17657-17733) over the engine's hits: sorted by
/// depth, the script's own part and linkset skipped, every surviving hit
/// answering its key — the pin's `itemID.ToString()` text, C#'s dashed lower
/// case, which Rust's `Uuid::to_string` spells the same, carried as a
/// [`ListValue::Key`] element because the pin's `llGetListEntryType` answers
/// TYPE_KEY for it (16126-16129; the text is what 17718 adds) — its link
/// number and normal under their data flags, and the loop stopping at the
/// count. The list ends with the hit count the loop kept.
///
/// `part_of` resolves a hit's consumer id against the scene the frame owns;
/// `None` is the pin's gone part and gone presence at once — Ferroan casts no
/// avatar body, so an id that is no live part answers the zero key here as the
/// pin's unresolved id answers it there (17706-17708).
///
/// The sort is the pin's `Sort((a, b) => a.Depth.CompareTo(b.Depth))` (17662).
/// .NET's list sort is unstable and Rust's is stable, so hits at one depth may
/// keep their engine order here where the pin's may not; every recorded case
/// casts at distinct depths, and docs/found/Q471.md records the pair.
pub(crate) fn collect(
    hits: &[WorldHit],
    host: &Host,
    options: &Options,
    part_of: impl Fn(u32) -> Option<HitPart>,
) -> Vec<ListValue> {
    let mut sorted: Vec<&WorldHit> = hits.iter().collect();
    sorted.sort_by(|a, b| a.depth.total_cmp(&b.depth));
    let mut out: Vec<ListValue> = Vec::new();
    let mut values = 0i32;
    for hit in sorted {
        // Skip self (17666-17668).
        if hit.id == host.local_id {
            continue;
        }
        let mut item_id = Uuid::nil();
        let mut link_num = 0i32;
        if hit.id != 0
            && let Some(part) = part_of(hit.id)
        {
            // Skip if part of the same linkset (17683-17685), the group's
            // identity being its root's local id.
            if part.root_local == host.root_local {
                continue;
            }
            item_id = if options.data_flags & RC_GET_ROOT_KEY != 0 {
                part.root_uuid
            } else {
                part.uuid
            };
            link_num = part.link_num;
        }
        // The element carries the key type the pin answers for it: the body
        // adds the item id's text (17718, `results.Add(itemID.ToString())`),
        // and the pin's `llGetListEntryType` answers TYPE_KEY for a string
        // its UUID parse accepts (16126-16129) — so the bridge pushes it as
        // its key kind, the engine holds it as its own key (answering 4
        // without a sniff), and `if (k)` and key comparisons read it, as the
        // URL row's keys do (ferroan-scripting's tests/url_bounds.rs). The
        // recording pins the number: a string element answers 3 and writes a
        // different line (docs/found/Q471.md).
        out.push(ListValue::Key(item_id.to_string().into_bytes()));
        if options.data_flags & RC_GET_LINK_NUM != 0 {
            out.push(ListValue::Int(link_num));
        }
        out.push(ListValue::Vector(hit.position));
        if options.data_flags & RC_GET_NORMAL != 0 {
            out.push(ListValue::Vector(hit.normal));
        }
        values += 1;
        if values >= options.count {
            break;
        }
    }
    out.push(ListValue::Int(values));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_options_are_one_hit_and_no_flags() {
        let options = parse_options(&[]);
        assert_eq!(
            options,
            Options {
                count: 1,
                data_flags: 0,
                reject_types: 0,
                detect_phantom: false,
                invalid_count: false,
            }
        );
    }

    #[test]
    fn the_options_walk_reads_pairs_and_skips_unknowns() {
        // [3, 2, 1, 7, 99, 5, 2, 1|4, 0, 8] — RC_MAX_HITS 2, RC_DETECT_PHANTOM
        // 7 (nonzero), an unknown option whose pair is skipped with it,
        // RC_DATA_FLAGS 5, RC_REJECT_TYPES 8.
        let list = vec![
            ListValue::Int(RC_MAX_HITS),
            ListValue::Int(2),
            ListValue::Int(RC_DETECT_PHANTOM),
            ListValue::Int(7),
            ListValue::Int(99),
            ListValue::Int(5),
            ListValue::Int(RC_DATA_FLAGS),
            ListValue::Int(1 | RC_GET_LINK_NUM),
            ListValue::Int(RC_REJECT_TYPES),
            ListValue::Int(RC_REJECT_LAND),
        ];
        let options = parse_options(&list);
        assert_eq!(options.count, 2);
        assert!(options.detect_phantom);
        assert_eq!(options.data_flags, 1 | RC_GET_LINK_NUM);
        assert_eq!(options.reject_types, RC_REJECT_LAND);
        assert!(!options.invalid_count);
    }

    #[test]
    fn an_odd_list_reads_its_last_value_as_zero() {
        // The pin's `i + 1` past the end answers 0 (GetLSLIntegerItem's bound),
        // so a lone RC_MAX_HITS resets the count to 0 — the refusal.
        let options = parse_options(&[ListValue::Int(RC_MAX_HITS)]);
        assert!(options.invalid_count);
        assert_eq!(options.count, 0);
    }

    #[test]
    fn a_count_above_the_cap_clamps_and_a_count_at_or_below_zero_refuses() {
        let over = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Int(300)]);
        assert_eq!(over.count, CAST_RAY_MAX_HITS);
        assert!(!over.invalid_count);
        let at = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Int(256)]);
        assert_eq!(at.count, 256);
        assert!(!at.invalid_count);
        let zero = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Int(0)]);
        assert!(zero.invalid_count);
        let negative = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Int(-4)]);
        assert!(negative.invalid_count);
        // The clamp precedes the refusal in the pin's if/else if: 300 is never
        // the refusal even though it is above the cap.
        let min_int = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Int(i32::MIN)]);
        assert!(min_int.invalid_count);
    }

    #[test]
    fn float_and_text_options_go_through_the_pins_conversions() {
        // A float count truncates, and NaN answers i32::MIN (the refusal).
        let whole = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Float(2.9)]);
        assert_eq!(whole.count, 2);
        let nan = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Float(f32::NAN)]);
        assert!(nan.invalid_count);
        // A text count goes through CastToInt: decimal and 0x hex alike.
        let text = parse_options(&[ListValue::Int(RC_MAX_HITS), ListValue::Text(b"7".to_vec())]);
        assert_eq!(text.count, 7);
        let hex = parse_options(&[
            ListValue::Int(RC_MAX_HITS),
            ListValue::Text(b"0x3".to_vec()),
        ]);
        assert_eq!(hex.count, 3);
        // A vector element is no integer: 0, and an empty options list's pair
        // reads 0 too.
        let vector = parse_options(&[
            ListValue::Int(RC_MAX_HITS),
            ListValue::Vector([1.0, 2.0, 3.0]),
        ]);
        assert!(vector.invalid_count);
    }

    #[test]
    fn the_filter_carries_one_flag_per_unrejected_type() {
        // The pin's own filter test (CastRayHitsTests.cs
        // TheCastIsAskedOfTheEngineByTypeNotFilteredAfterwards): rejecting land
        // and physical leaves agent | nonphysical | BackFaceCull.
        assert_eq!(
            filter_flags(RC_REJECT_LAND | RC_REJECT_PHYSICAL, false),
            Some(FILTER_AGENT | FILTER_NONPHYSICAL | FILTER_BACK_FACE_CULL)
        );
        // No rejects and no phantom ask: every type flag, no LSLPhantom.
        assert_eq!(
            filter_flags(0, false),
            Some(
                FILTER_BACK_FACE_CULL
                    | FILTER_LAND
                    | FILTER_AGENT
                    | FILTER_PHYSICAL
                    | FILTER_NONPHYSICAL
            )
        );
        // The phantom ask adds LSLPhantom for any nonzero value (ThePhantom
        // OptionAcceptsAnyNonZeroValue).
        assert_eq!(
            filter_flags(0, true),
            Some(
                FILTER_BACK_FACE_CULL
                    | FILTER_LAND
                    | FILTER_AGENT
                    | FILTER_PHYSICAL
                    | FILTER_NONPHYSICAL
                    | FILTER_LSL_PHANTOM
            )
        );
        // Every type rejected and no phantom ask: nothing to hit.
        assert_eq!(
            filter_flags(
                RC_REJECT_LAND | RC_REJECT_AGENTS | RC_REJECT_PHYSICAL | RC_REJECT_NONPHYSICAL,
                false
            ),
            None
        );
        // The phantom ask alone keeps the cast askable.
        assert!(
            filter_flags(
                RC_REJECT_LAND | RC_REJECT_AGENTS | RC_REJECT_PHYSICAL | RC_REJECT_NONPHYSICAL,
                true
            )
            .is_some()
        );
    }

    #[test]
    fn the_short_ray_test_is_the_pins_squared_metre() {
        // 0.001 m squared is 1e-6: the pin's `dist * dist < 1e-6f`. A ray of
        // 0.0005 m is short, one of 0.001 m is not (its square is the bound,
        // and the test is strict), and a zero ray is short.
        assert!(geometry([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]).short);
        assert!(geometry([0.0, 0.0, 1.0], [0.0, 0.0, 1.0005]).short);
        assert!(!geometry([0.0, 0.0, 0.0], [0.0, 0.0, 0.001]).short);
        // The unit direction and the length a 32 m downward cast carries.
        let geo = geometry([128.0, 128.0, 52.0], [128.0, 128.0, 20.0]);
        assert!(!geo.short);
        assert_eq!(geo.dist, 32.0);
        assert_eq!(geo.unit, [0.0, 0.0, -1.0]);
    }

    #[test]
    fn the_engine_count_adds_the_hosts_own_prims() {
        assert_eq!(engine_count(1, 1), 2);
        assert_eq!(engine_count(300, 1), 256);
        assert_eq!(engine_count(256, 10), 256);
        assert_eq!(engine_count(20, 1), 21);
    }

    fn hit(id: u32, depth: f32) -> WorldHit {
        WorldHit {
            id,
            position: [10.0, 20.0, 30.0 - depth],
            normal: [0.0, 0.0, 1.0],
            depth,
        }
    }

    fn host() -> Host {
        Host {
            local_id: 5,
            root_local: 5,
            prim_count: 1,
        }
    }

    #[test]
    fn the_loop_skips_self_and_own_linkset_and_counts() {
        let host = host();
        let options = Options {
            count: 1,
            data_flags: 0,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        // The host's own prim first, then a linkset member of its own group,
        // then the terrain: the one hit asked for is the terrain, whose key is
        // the zero UUID (the pin's ARayThatHitsOnlyTheScriptsOwnPrim test).
        let hits = [hit(5, 1.0), hit(6, 2.0), hit(0, 3.0)];
        let part_of = |id: u32| match id {
            6 => Some(HitPart {
                uuid: Uuid::from_u128(0xcc6),
                root_uuid: Uuid::from_u128(0xaa5),
                root_local: 5,
                link_num: 1,
            }),
            _ => None,
        };
        let out = collect(&hits, &host, &options, part_of);
        assert_eq!(
            out,
            vec![
                ListValue::Key(b"00000000-0000-0000-0000-000000000000".to_vec()),
                ListValue::Vector([10.0, 20.0, 27.0]),
                ListValue::Int(1),
            ]
        );
    }

    #[test]
    fn the_loop_orders_by_depth_and_carries_the_data_flags() {
        let host = host();
        let options = Options {
            count: 2,
            data_flags: RC_GET_NORMAL | RC_GET_LINK_NUM,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        // The far hit first in engine order: the sort puts the near one up,
        // and each surviving hit answers its link number and normal.
        let hits = [hit(9, 8.0), hit(7, 4.0)];
        let part_of = |id: u32| match id {
            7 => Some(HitPart {
                uuid: Uuid::from_u128(0xcc7),
                root_uuid: Uuid::from_u128(0xbb7),
                root_local: 7,
                link_num: 3,
            }),
            9 => Some(HitPart {
                uuid: Uuid::from_u128(0xcc9),
                root_uuid: Uuid::from_u128(0xbb9),
                root_local: 9,
                link_num: 0,
            }),
            _ => None,
        };
        let out = collect(&hits, &host, &options, part_of);
        assert_eq!(
            out.len(),
            9,
            "two hits of key, link, position and normal, then the count"
        );
        assert_eq!(
            out[0],
            ListValue::Key(Uuid::from_u128(0xcc7).to_string().into_bytes()),
            "the near hit answers first, as a key element"
        );
        assert_eq!(out[1], ListValue::Int(3));
        assert_eq!(out[2], ListValue::Vector([10.0, 20.0, 26.0]));
        assert_eq!(out[3], ListValue::Vector([0.0, 0.0, 1.0]));
        assert_eq!(
            out[4],
            ListValue::Key(Uuid::from_u128(0xcc9).to_string().into_bytes()),
            "the far hit answers second"
        );
        assert_eq!(out[8], ListValue::Int(2));
    }

    #[test]
    fn the_root_key_replaces_the_part_key() {
        let host = host();
        let options = Options {
            count: 1,
            data_flags: RC_GET_ROOT_KEY,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        let hits = [hit(7, 4.0)];
        let part_of = |_id: u32| {
            Some(HitPart {
                uuid: Uuid::from_u128(0xcc7),
                root_uuid: Uuid::from_u128(0xbb7),
                root_local: 7,
                link_num: 3,
            })
        };
        let out = collect(&hits, &host, &options, part_of);
        assert_eq!(
            out[0],
            ListValue::Key(Uuid::from_u128(0xbb7).to_string().into_bytes()),
            "the root key answers, not the part's own"
        );
    }

    #[test]
    fn an_unresolved_id_answers_the_zero_key() {
        let host = host();
        let options = Options {
            count: 1,
            data_flags: 0,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        let hits = [hit(42, 4.0)];
        let out = collect(&hits, &host, &options, |_id| None);
        assert_eq!(
            out[0],
            ListValue::Key(b"00000000-0000-0000-0000-000000000000".to_vec()),
            "the gone part and gone presence answer the zero key"
        );
        assert_eq!(out[2], ListValue::Int(1));
    }

    #[test]
    fn float_to_integer_matches_the_pins_bound() {
        assert_eq!(float_to_integer(f32::NAN), i32::MIN);
        assert_eq!(float_to_integer(1.0e30), i32::MIN);
        assert_eq!(float_to_integer(-1.0e30), i32::MIN);
        assert_eq!(float_to_integer(2147483648.0), i32::MIN);
        assert_eq!(float_to_integer(-2147483648.0), -2147483648);
        assert_eq!(float_to_integer(2.7), 2);
        assert_eq!(float_to_integer(-2.7), -2);
    }

    #[test]
    fn an_empty_hit_list_answers_the_zero_count() {
        // The recording's refused section and the boxes section's miss ray
        // reach the loop the same way: a list with no hits in it. The refused
        // cast's cleared list (the worker's status discarded, ray-budgets'
        // recording pinning the refusal to zero hits kept) and the miss's
        // empty one both answer the pin's [0] — the count zero and nothing
        // else — which is why the recording's refused section needs no
        // Ferroan frame of its own (docs/found/Q471.md).
        let host = host();
        let options = Options {
            count: 1,
            data_flags: 0,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        let out = collect(&[], &host, &options, |_id| None);
        assert_eq!(out, vec![ListValue::Int(0)]);
    }

    #[test]
    fn the_count_excludes_hits_beyond_it() {
        // The recording cannot show the loop's stop: every asked count there
        // carries the own-prims buffer exactly, so the hits the loop sees are
        // never more than the count (docs/found/Q471.md). Three resolvable
        // hits under a count of two kill a stop that admits one too many —
        // the third's key and position stay out of the list, and the count
        // says two.
        let host = host();
        let options = Options {
            count: 2,
            data_flags: 0,
            reject_types: 0,
            detect_phantom: false,
            invalid_count: false,
        };
        let hits = [hit(7, 4.0), hit(8, 6.0), hit(9, 8.0)];
        let part_of = |id: u32| {
            Some(HitPart {
                uuid: Uuid::from_u128(0xcc0 + id as u128),
                root_uuid: Uuid::from_u128(0xbb0 + id as u128),
                root_local: id,
                link_num: 0,
            })
        };
        let out = collect(&hits, &host, &options, part_of);
        assert_eq!(
            out,
            vec![
                ListValue::Key(Uuid::from_u128(0xcc7).to_string().into_bytes()),
                ListValue::Vector([10.0, 20.0, 26.0]),
                ListValue::Key(Uuid::from_u128(0xcc8).to_string().into_bytes()),
                ListValue::Vector([10.0, 20.0, 24.0]),
                ListValue::Int(2),
            ],
            "the third hit is excluded and the count says two"
        );
    }
}
