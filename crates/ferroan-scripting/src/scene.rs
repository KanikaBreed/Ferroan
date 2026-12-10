// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The scene-call path of a script (Q432c): the values that cross the
//! boundary, the bounded list codec both ends share, the charging the two
//! bounds report through, the thread-local host context a drive installs and
//! the bridge trait the region frame answers through.
//!
//! A scene binding is a script function whose answer is scene state or whose
//! change is scene state: the shim's trampoline marshals the arguments into
//! the `FerroanSceneArgs` block (executor.cpp), `ferroan_scene_call` decodes
//! it and hands the call to the [`SceneBridge`] the region frame installed on
//! this thread (executor.rs), and the frame reads or writes the part that
//! owns the script and answers on the script thread's own wait (D39: the
//! frame owns scene state, and the writes it applies run in frame order
//! because the frame applies them). This module holds everything on both
//! sides of that hop except the foreign-pointer work itself, which stays in
//! the executor module: the flat element views ([`RawElement`] in,
//! [`EncodedElement`] out), the codec that walks them, and the charging.
//!
//! The pin's own bodies are cited where the values get their meaning:
//! `llGetScale` is `m_host?.Scale ?? Vector3.One` and `llSetScale` the
//! clamp-and-resize of `LSLSystemAPI.cs` 2033 and 2039-2049 at the pin in
//! `REFERENCES.md`, and the frame's handlers cite them there.

use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use ferroan_diag::{Kind, SCRIPT_SCENE_LIST_BYTES, SCRIPT_SCENE_LIST_DEPTH, refuse};
use uuid::Uuid;

/// The bytes one scene-call list carries (docs/LIMITS.md,
/// `script.scene-list-bytes`): every element is charged its
/// [`SCENE_ELEMENT_BYTES`] block and every text element its bytes, and the
/// charges accumulate across the list's nesting. The charge is the same
/// shape the JSON list marshalling runs (`script.json-bytes`), and the same
/// reasoning holds below it: the engine's script memory budget usually
/// refuses a script-built list first, but the boundary does not rely on that.
pub(crate) const SCENE_LIST_BYTES: u64 = 1_048_576;

/// The nesting depth one scene-call list may carry (docs/LIMITS.md,
/// `script.scene-list-depth`): the argument list itself is depth 0, and a
/// list nested in it is depth 1, and so on. The pin caps no list; the depth
/// bounds the recursion the walk and the push run on both sides.
pub(crate) const SCENE_LIST_DEPTH: u64 = 16;

/// The bytes one scene-call key argument may carry (docs/LIMITS.md,
/// `script.scene-key-bytes`). The pin's keys are UUID text (36 bytes, or the
/// engine's compressed form rendered shorter); 64 is the same cap the host
/// keys ride under (`script.perms-key`), and a key element inside a list is
/// bounded by [`SCENE_LIST_BYTES`] instead, as every text in that list is.
pub(crate) const SCENE_KEY_BYTES: u64 = 64;

/// The block one element charges: the element's own wire width — one
/// `FerroanSceneElement` is 64 bytes on the wire (28 bytes of fields, 4 of
/// padding to the pointer, the four 8-byte fields after it), and the flat
/// block the boundary copies is that width per element. Sixty-four keeps the
/// count past [`SCENE_LIST_BYTES`] at 16,384 elements, far above any list the
/// engine's own memory budget lets a script build, so a numeric list cannot
/// ride the byte charge past it.
pub(crate) const SCENE_ELEMENT_BYTES: u64 = 64;

/// The charge both ends run before they copy: the shim's list walk reports
/// through the entry that calls this before it resizes, and the answer
/// encoder runs it while it builds the block. `false` means a refusal was
/// reported on the limit that tripped.
pub(crate) fn charge_ok(entries: u64, text: u64, depth: u64) -> bool {
    if depth > SCENE_LIST_DEPTH {
        refuse(
            SCRIPT_SCENE_LIST_DEPTH,
            Kind::Hard,
            SCENE_LIST_DEPTH,
            depth,
            "script.scene",
        );
        return false;
    }
    let charged = entries
        .saturating_mul(SCENE_ELEMENT_BYTES)
        .saturating_add(text);
    if charged > SCENE_LIST_BYTES {
        refuse(
            SCRIPT_SCENE_LIST_BYTES,
            Kind::Hard,
            SCENE_LIST_BYTES,
            charged,
            "script.scene",
        );
        return false;
    }
    true
}

/// The part a script belongs to, as the scene call names it. A region-start
/// session knows its part by UUID (`StartRouting.object`); a rezzed script
/// knows it by the part's local id (`RezRouting.object`, the `LocalId` the
/// pin's `TriggerRezScript` posts). Both resolve on the frame, which owns
/// the scene state (D39).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneOwner {
    /// A region-start session's part, by UUID.
    Part(Uuid),
    /// A rezzed script's part, by local id.
    Local(u64),
}

/// One element of a script's LSL list, as the flat array carries it: the
/// engine's own type numbers (`LSLIType`, llsl.h) say the kind, and a nested
/// list's children are the slots that follow its element, `child_span` of
/// them in preorder. The executor module reads the C array into this view;
/// [`decode_list`] walks it.
pub(crate) enum RawElement<'a> {
    /// A null element (LSL lists hold none; the kind exists for the
    /// round trip's honesty).
    Null,
    Int(i32),
    Float(f32),
    Text(&'a [u8]),
    Key(&'a [u8]),
    Vector([f32; 3]),
    Rotation([f32; 4]),
    List {
        /// The list's own top-level child count.
        child_count: usize,
        /// The slots the children's subtrees occupy after this element.
        child_span: usize,
    },
}

/// One element of a scene-call answer's list, as the flat block carries it:
/// the same preorder shape [`RawElement`] reads, with the text as an offset
/// into the block's strings. The executor module materializes the C block
/// from it, and the C block's own counts are `size_t`, the widths these
/// already are.
#[derive(Debug)]
pub(crate) enum EncodedElement {
    Null,
    Int(i32),
    Float(f32),
    Text {
        /// The text's offset into the block's strings.
        offset: usize,
        len: usize,
    },
    Key {
        offset: usize,
        len: usize,
    },
    Vector([f32; 3]),
    Rotation([f32; 4]),
    List {
        child_count: usize,
        child_span: usize,
    },
}

/// A scene-call answer's list: the flat preorder elements, the strings they
/// point into and the top-level child count. Built by [`encode_list`] under
/// the charging, and bounded by it.
#[derive(Debug, Default)]
pub(crate) struct EncodedList {
    pub elements: Vec<EncodedElement>,
    pub strings: Vec<u8>,
    pub top_count: usize,
}

/// One value of a script's LSL list, as the codec carries it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListValue {
    Null,
    Int(i32),
    Float(f32),
    Text(Vec<u8>),
    Key(Vec<u8>),
    Vector([f32; 3]),
    Rotation([f32; 4]),
    List(Vec<ListValue>),
}

/// What one scene call answered.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneValue {
    /// A call the pin's body answers with nothing (`llSetScale`).
    Void,
    Int(i32),
    Float(f32),
    Vector([f32; 3]),
    Rotation([f32; 4]),
    Text(Vec<u8>),
    Key(Vec<u8>),
    List(Vec<ListValue>),
}

/// The answer kind a scene marker's `result` names, and the only kind the
/// generated arm admits from the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneExpect {
    Void,
    Int,
    Float,
    Vector,
    Rotation,
    Text,
    Key,
    List,
}

impl SceneValue {
    /// The kind this value is. The generated arm compares it against the
    /// marker's: a frame that answers another kind than its binding names is
    /// an internal mismatch, refused as an internal error rather than pushed
    /// as the wrong LSL type.
    pub fn expect(&self) -> SceneExpect {
        match self {
            Self::Void => SceneExpect::Void,
            Self::Int(_) => SceneExpect::Int,
            Self::Float(_) => SceneExpect::Float,
            Self::Vector(_) => SceneExpect::Vector,
            Self::Rotation(_) => SceneExpect::Rotation,
            Self::Text(_) => SceneExpect::Text,
            Self::Key(_) => SceneExpect::Key,
            Self::List(_) => SceneExpect::List,
        }
    }
}

/// The decoded arguments of one scene call, in the marker's `args` order
/// within each kind: the text arguments (a `s` and a `k` share the slots),
/// the integers, floats, vectors, rotations and lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneArgs {
    pub texts: Vec<Vec<u8>>,
    pub ints: Vec<i32>,
    pub floats: Vec<f32>,
    pub vectors: Vec<[f32; 3]>,
    pub rotations: Vec<[f32; 4]>,
    pub lists: Vec<Vec<ListValue>>,
}

/// One scene call: the id, the part that owns the calling script and its
/// arguments. The bridge carries it to the frame, which resolves the owner
/// against the scene state it owns.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneCall {
    /// The scene function id, a `crate::scene_ids::SCENE_*` constant.
    pub func: i32,
    /// The part the calling script belongs to.
    pub owner: SceneOwner,
    /// The decoded arguments.
    pub args: SceneArgs,
}

/// What the bridge answered: a value, or a refusal whose text stops the
/// script the way the pin's kill stops it.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneAnswer {
    /// The frame's answer.
    Value(SceneValue),
    /// The frame refused the call.
    Failed(Cow<'static, str>),
}

/// The scene-call answerer. The region frame installs one on the script
/// thread at startup ([`crate::ScriptThread::set_scene_bridge`]); the shim's
/// entries hand every call the thread's context carries to it, and the
/// script thread blocks for the answer. One call is in flight per thread:
/// the script thread is one, and the frame's own bridge refuses a second
/// concurrent caller rather than queue it (the `object_say` one-say rule's
/// shape).
pub trait SceneBridge: Send + Sync {
    /// Answers one scene call. Runs on the script thread, inside the drive
    /// the call was made in; the implementation may block as long as the
    /// thread it answers from does.
    fn call(&self, call: SceneCall) -> SceneAnswer;
}

/// Decodes one list argument's flat array into the value tree. `tops` is the
/// argument's own top-level child count; every nested list's extent is the
/// `child_span` its element carries, and a subtree that does not fit the
/// array, a depth past [`SCENE_LIST_DEPTH`] or a tree that does not end where
/// the slots run out is the malformed shape the shim's charged walk cannot
/// produce: the decoder refuses it rather than read past the array.
pub(crate) fn decode_list(
    elements: &[RawElement<'_>],
    tops: usize,
) -> Result<Vec<ListValue>, String> {
    let mut pos = 0usize;
    let values = decode_children(elements, &mut pos, tops, 0)?;
    if pos != elements.len() {
        return Err("scene list argument does not end where its slots run out".to_string());
    }
    Ok(values)
}

/// The walk [`decode_list`] runs: `count` children from `pos`, each
/// consuming its slot plus, for a list, its children's `child_span` slots.
fn decode_children(
    elements: &[RawElement<'_>],
    pos: &mut usize,
    count: usize,
    depth: usize,
) -> Result<Vec<ListValue>, String> {
    if depth as u64 > SCENE_LIST_DEPTH {
        return Err(format!(
            "scene list argument is nested past the depth of {SCENE_LIST_DEPTH}"
        ));
    }
    let mut out = Vec::new();
    for _ in 0..count {
        let Some(element) = elements.get(*pos) else {
            return Err("scene list argument is truncated".to_string());
        };
        *pos += 1;
        out.push(match element {
            RawElement::Null => ListValue::Null,
            RawElement::Int(value) => ListValue::Int(*value),
            RawElement::Float(value) => ListValue::Float(*value),
            RawElement::Text(text) => ListValue::Text(text.to_vec()),
            RawElement::Key(text) => ListValue::Key(text.to_vec()),
            RawElement::Vector(components) => ListValue::Vector(*components),
            RawElement::Rotation(components) => ListValue::Rotation(*components),
            RawElement::List {
                child_count,
                child_span,
            } => {
                let end = pos
                    .checked_add(*child_span)
                    .ok_or_else(|| "scene list argument is malformed".to_string())?;
                if end > elements.len() {
                    return Err("scene list argument is malformed".to_string());
                }
                let children = decode_children(elements, pos, *child_count, depth + 1)?;
                *pos = end;
                ListValue::List(children)
            }
        });
    }
    Ok(out)
}

/// Encodes one answer's list into the flat preorder the C block carries,
/// under the charging: every element its [`SCENE_ELEMENT_BYTES`] block,
/// every text its bytes, every nesting level its depth. A list past either
/// bound is refused on the id that tripped and answered with the refusal's
/// text.
pub(crate) fn encode_list(items: &[ListValue]) -> Result<EncodedList, String> {
    let mut out = EncodedList {
        top_count: items.len(),
        ..Default::default()
    };
    let mut entries = 0u64;
    let mut text = 0u64;
    encode_items(items, &mut out, &mut entries, &mut text, 0)?;
    Ok(out)
}

/// The walk [`encode_list`] runs: the items in preorder, each its slot, a
/// nested list's children the slots after it, and the span the whole call
/// consumed. The placeholders a nested list's element carries are written
/// once its children's span is known — the flat array is index-addressed, so
/// the growth the recursion causes cannot move an element under it.
fn encode_items(
    items: &[ListValue],
    out: &mut EncodedList,
    entries: &mut u64,
    text: &mut u64,
    depth: usize,
) -> Result<usize, String> {
    if depth as u64 > SCENE_LIST_DEPTH {
        refuse(
            SCRIPT_SCENE_LIST_DEPTH,
            Kind::Hard,
            SCENE_LIST_DEPTH,
            depth as u64,
            "script.scene",
        );
        return Err(format!(
            "scene list answer is nested past the depth of {SCENE_LIST_DEPTH}"
        ));
    }
    let mut span = 0usize;
    for item in items {
        *entries += 1;
        if !charge_ok(*entries, *text, depth as u64) {
            return Err("scene list answer is past its budget".to_string());
        }
        span += match item {
            ListValue::List(children) => {
                let at = out.elements.len();
                out.elements.push(EncodedElement::List {
                    child_count: 0,
                    child_span: 0,
                });
                let child_span = encode_items(children, out, entries, text, depth + 1)?;
                out.elements[at] = EncodedElement::List {
                    child_count: children.len(),
                    child_span,
                };
                1 + child_span
            }
            ListValue::Null => {
                out.elements.push(EncodedElement::Null);
                1
            }
            ListValue::Int(value) => {
                out.elements.push(EncodedElement::Int(*value));
                1
            }
            ListValue::Float(value) => {
                out.elements.push(EncodedElement::Float(*value));
                1
            }
            ListValue::Text(bytes) | ListValue::Key(bytes) => {
                *text += u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                if !charge_ok(*entries, *text, depth as u64) {
                    return Err("scene list answer is past its budget".to_string());
                }
                let offset = out.strings.len();
                out.strings.extend_from_slice(bytes);
                out.elements.push(match item {
                    ListValue::Text(_) => EncodedElement::Text {
                        offset,
                        len: bytes.len(),
                    },
                    _ => EncodedElement::Key {
                        offset,
                        len: bytes.len(),
                    },
                });
                1
            }
            ListValue::Vector(components) => {
                out.elements.push(EncodedElement::Vector(*components));
                1
            }
            ListValue::Rotation(components) => {
                out.elements.push(EncodedElement::Rotation(*components));
                1
            }
        };
    }
    Ok(span)
}

// ── The thread's host context ─────────────────────────────────────────────

/// The bridge and the owner a drive runs under.
#[derive(Clone)]
struct SceneContext {
    bridge: Arc<dyn SceneBridge>,
    owner: SceneOwner,
}

thread_local! {
    static CONTEXT: RefCell<Option<SceneContext>> = const { RefCell::new(None) };
}

/// Installs the host context for one drive: the bridge the thread was given
/// and the part the driven session belongs to. `None` when either is
/// absent — a thread with no bridge installed, or a session with no owner
/// (a restored script until P4.27c wires its routing) — and no context is
/// installed: a scene call there is refused by the entry with its own text,
/// as a call from a script the region did not start on a part is.
///
/// The guard restores whatever context the thread ran under before, so the
/// drives nest and a drive that ends leaves the thread as it found it.
pub(crate) fn drive_context(
    bridge: Option<&Arc<dyn SceneBridge>>,
    owner: Option<SceneOwner>,
) -> Option<SceneDriveGuard> {
    let (bridge, owner) = (bridge?, owner?);
    let context = SceneContext {
        bridge: Arc::clone(bridge),
        owner,
    };
    let previous = CONTEXT.with(|cell| cell.replace(Some(context)));
    Some(SceneDriveGuard { previous })
}

/// The drive's context for as long as it lives.
pub(crate) struct SceneDriveGuard {
    previous: Option<SceneContext>,
}

impl Drop for SceneDriveGuard {
    fn drop(&mut self) {
        CONTEXT.with(|cell| {
            *cell.borrow_mut() = self.previous.take();
        });
    }
}

/// Runs `f` under the thread's installed context, or answers `None` when
/// the thread runs no drive: the entries call this to reach the bridge
/// without holding the thread-local's borrow across the call itself.
pub(crate) fn with_scene_context<T>(
    f: impl FnOnce(SceneOwner, Arc<dyn SceneBridge>) -> T,
) -> Option<T> {
    let context = CONTEXT.with(|cell| cell.borrow().clone());
    let context = context?;
    Some(f(context.owner, context.bridge))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The codec's round trip: a nested tree comes back the way it went,
    /// through the flat preorder both sides share.
    #[test]
    fn a_list_round_trips_through_the_flat_preorder() {
        let tree = vec![
            ListValue::Int(-3),
            ListValue::Float(2.5),
            ListValue::Text(b"channel".to_vec()),
            ListValue::Key(b"00000000-0000-0000-0000-000000000001".to_vec()),
            ListValue::Vector([1.0, 2.0, 3.0]),
            ListValue::Rotation([0.0, 0.0, 0.0, 1.0]),
            ListValue::Null,
            ListValue::List(vec![
                ListValue::Int(7),
                ListValue::List(vec![ListValue::Text(b"deep".to_vec())]),
                ListValue::List(vec![]),
            ]),
            ListValue::List(vec![]),
        ];
        let encoded = encode_list(&tree).expect("the tree is inside the budget");
        let raw: Vec<RawElement<'_>> = encoded
            .elements
            .iter()
            .map(|element| match element {
                EncodedElement::Null => RawElement::Null,
                EncodedElement::Int(value) => RawElement::Int(*value),
                EncodedElement::Float(value) => RawElement::Float(*value),
                EncodedElement::Text { offset, len } => {
                    RawElement::Text(&encoded.strings[*offset..*offset + *len])
                }
                EncodedElement::Key { offset, len } => {
                    RawElement::Key(&encoded.strings[*offset..*offset + *len])
                }
                EncodedElement::Vector(components) => RawElement::Vector(*components),
                EncodedElement::Rotation(components) => RawElement::Rotation(*components),
                EncodedElement::List {
                    child_count,
                    child_span,
                } => RawElement::List {
                    child_count: *child_count,
                    child_span: *child_span,
                },
            })
            .collect();
        let decoded = decode_list(&raw, encoded.top_count).expect("the flat array is well formed");
        assert_eq!(decoded, tree);
    }

    /// The depth bound: a list nested past it is refused, on the id the
    /// readout names, and the encoder answers the refusal's text.
    #[test]
    fn a_list_nested_past_the_depth_is_refused() {
        let mut tree = vec![ListValue::Int(1)];
        for _ in 0..=SCENE_LIST_DEPTH {
            tree = vec![ListValue::List(tree)];
        }
        let error = encode_list(&tree).expect_err("the nesting is past the depth");
        assert!(error.contains("depth"), "{error}");
        // Inside the bound the same tree answers.
        let mut inside = vec![ListValue::Int(1)];
        for _ in 0..SCENE_LIST_DEPTH {
            inside = vec![ListValue::List(inside)];
        }
        assert!(encode_list(&inside).is_ok());
    }

    /// The byte bound: a text past the budget is refused on the list-bytes
    /// id, before the block grows past it.
    #[test]
    fn a_list_text_past_the_budget_is_refused() {
        let tree = vec![ListValue::Text(vec![b'x'; SCENE_LIST_BYTES as usize])];
        let error = encode_list(&tree).expect_err("the text is past the budget");
        assert!(error.contains("budget"), "{error}");
    }

    /// The decoder's bounds: a subtree that does not fit the array, a tree
    /// that overshoots it and a truncated array are all refused rather than
    /// read past the end.
    #[test]
    fn a_malformed_flat_array_is_refused() {
        let truncated = vec![RawElement::List {
            child_count: 1,
            child_span: 4,
        }];
        assert!(decode_list(&truncated, 1).is_err());

        let overshoot = vec![RawElement::List {
            child_count: 1,
            child_span: 0,
        }];
        // One child was named but the array holds only the list element.
        assert!(decode_list(&overshoot, 1).is_err());

        let trailing = vec![RawElement::Int(1), RawElement::Int(2)];
        // Two children were named but only one slot is under them... the
        // walk reads both, and the tree ends where the slots do: this one
        // is well formed and answers both.
        assert_eq!(
            decode_list(&trailing, 2).expect("two children over two slots"),
            vec![ListValue::Int(1), ListValue::Int(2)]
        );

        let short = vec![RawElement::Int(1)];
        // One slot but two children named: truncated.
        assert!(decode_list(&short, 2).is_err());
    }

    /// The charging's arithmetic: the block charge plus the text charge,
    /// and the depth checked ahead of the bytes.
    #[test]
    fn the_charge_adds_the_block_and_the_text() {
        // Inside: 64 per element plus the text, and 16,384 elements alone
        // exactly fill the budget.
        assert!(charge_ok(100, 1000, 0));
        assert!(charge_ok(16_384, 0, 0));
        // Past the bytes: one element more is past 1 MiB.
        assert!(!charge_ok(16_385, 0, 0));
        // The depth is checked ahead of the bytes and refuses on its own id.
        assert!(!charge_ok(0, 0, SCENE_LIST_DEPTH + 1));
        assert!(charge_ok(0, 0, SCENE_LIST_DEPTH));
    }
}
