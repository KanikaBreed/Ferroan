// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q507 (P4.G12.10) the link and unlink calls on the frame: `llCreateLink`,
//! `llBreakLink` and `llBreakAllLinks` against the pin
//! (`LSLSystemAPI.cs` 6797-6999 at Pin10 `7dbaf74dd6`), replayed through the
//! region-start path — the entry the production region start runs and the
//! entry the bridge's part owner serves (D39: the frame owns the scene state,
//! and the script thread blocks for the answer while this frame thread
//! answers its own request loop).
//!
//! `fixtures/script-oracle/link-unlink.txt` carries the pin's eleven sections
//! in four layouts: the caller's solo with a solo child (the create family),
//! the caller's solo with a solo foreign-owned part (the owner-and-modify
//! refusal), a two-prim linkset (the child break and both no-permission and
//! granter refusals) and a three-prim linkset (the root break's delink-then-
//! re-link and the break-all's per-child fires). Every section replays the
//! same way: the stored parts under the recording's uuids and owners, the
//! caller's item under the recording's grant, the region's edit permissions
//! at `NoModule` — the answer the harness's module-less scene gives the
//! pin's `CanEditObject` — and the aux scripts started and settled before
//! the caller, whose own start carries the operation inside `state_entry`.
//! The thread's clock is frozen at [`LU_T0`] and the settle loop steps it
//! forward, which is what wakes the sections' sleeps: the pin's
//! `ScriptSleep(1000)` on the create and the child break, and the chat
//! throttle's 15 ms on the break-all refusal (docs/found/Q507.md).
//!
//! The compare is byte-exact and per script: every script's channel-0 stream
//! against the recording's `say` lines for that role (the handler says its
//! identity and the mask it was handed, so the stream carries the pin's
//! post order per script), the caller's debug-channel shouts against the
//! `error` lines, the settled run state and queue against the `run` lines,
//! and the after-run structure — each part's link number and its group's
//! root, read back through the frame — against the `link` lines. The parse
//! checks the recording against itself first: the digest, the pin, the
//! engine, the three script hashes against the fixture's own sources, the
//! part uuids and owners, the grant, the call text, every role's fires
//! against its says, and the section count.
//!
//! `link-unlink.sha256` covers the recording; the eight `.lsl` inputs are
//! the scripts the recording is of, and `tests/script_oracle_digests.rs`
//! covers the digest without an edit.

use super::*;
use ferroan_scripting::{DEBUG_CHANNEL, RegionNote};
use std::time::{Duration, Instant};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const LU_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The frozen clock's base, nonzero as the timer and notecard replays' are,
/// so every wake is an offset from it and proves itself.
const LU_T0: u64 = 5_000;

/// How long a settle loop waits for the run: the pin's own cap is its
/// virtual clock's, and this waits on a loaded host's wall clock.
const LU_WAIT: Duration = Duration::from_secs(60);

/// The quiesce window after the settle: nothing more reaches a sink, the
/// notecard replay's reading of a rested session.
const LU_QUIET: Duration = Duration::from_millis(300);

/// The pacing of the settle loops: a pump every two milliseconds.
const LU_TICK: Duration = Duration::from_millis(2);

/// The settle loop's clock step: 100 ms of virtual time per pass, so the
/// sections' sleeps wake inside a handful of passes.
const LU_STEP: u64 = 100;

/// The recording's section count.
const LU_SECTIONS: usize = 11;

/// `SlConst.PERMISSION_CHANGE_LINKS` (`SlConst.cs` 212), the bit the grant
/// lines name.
const LU_CHANGE_LINKS: i32 = 128;

/// The recording's fixed ids: the four parts and the foreign agent, in the
/// Q507 numbering the set's own sources name (the item ids are the replay's
/// own — the pin's rez posts random ones and the recording carries none).
const LU_CALLER_PART: &str = "00000000-0000-0000-0000-000050700001";
const LU_CHILD_PART: &str = "00000000-0000-0000-0000-000050700002";
const LU_SECOND_PART: &str = "00000000-0000-0000-0000-000050700003";
const LU_FOREIGN_PART: &str = "00000000-0000-0000-0000-000050700004";
const LU_OTHER_AGENT: &str = "00000000-0000-0000-0000-000050700005";
const LU_OWNER_AGENT: &str = "00000000-0000-0000-0000-000000002222";

/// The replay's own script item ids, per role.
const LU_ITEM_CALLER: u128 = 0x507_0101;
const LU_ITEM_AUX: u128 = 0x507_0102;
const LU_ITEM_AUX2: u128 = 0x507_0103;

/// The eight script sources the recording is of, as the fixture holds them.
const LU_SRC_CREATE: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-create.lsl");
const LU_SRC_CREATE_ZERO: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-create-zero.lsl");
const LU_SRC_CREATE_FOREIGN: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-create-foreign.lsl");
const LU_SRC_BREAK_CHILD: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-break-child.lsl");
const LU_SRC_BREAK_ROOT: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-break-root.lsl");
const LU_SRC_BREAK_ALL: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-caller-break-all.lsl");
const LU_SRC_AUX: &str = include_str!("../../../../../fixtures/script-oracle/link-unlink-aux.lsl");
const LU_SRC_AUX2: &str =
    include_str!("../../../../../fixtures/script-oracle/link-unlink-aux2.lsl");

/// A section's layout: which parts the recording's setup holds and how they
/// start — two solos, a solo with a foreign-owned part, a two-prim linkset
/// and a three-prim linkset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    TwoSolo,
    ForeignSolo,
    LinkedTwo,
    LinkedThree,
}

/// The section's layout, as the recording set's own table holds it.
fn lu_layout(name: &str) -> Layout {
    match name {
        "create-link"
        | "create-link-parent-zero"
        | "create-link-no-permission"
        | "create-link-granter-foreign" => Layout::TwoSolo,
        "create-link-foreign-owner" => Layout::ForeignSolo,
        "break-child"
        | "break-link-no-permission"
        | "break-all-no-permission"
        | "break-all-granter-foreign" => Layout::LinkedTwo,
        "break-root" | "break-all" => Layout::LinkedThree,
        other => panic!("unknown section {other}"),
    }
}

/// The section's caller source, from the fixture's own inputs.
fn lu_source(name: &str) -> &'static str {
    match name {
        "create-link" | "create-link-no-permission" | "create-link-granter-foreign" => {
            LU_SRC_CREATE
        }
        "create-link-parent-zero" => LU_SRC_CREATE_ZERO,
        "create-link-foreign-owner" => LU_SRC_CREATE_FOREIGN,
        "break-child" | "break-link-no-permission" => LU_SRC_BREAK_CHILD,
        "break-root" => LU_SRC_BREAK_ROOT,
        "break-all" | "break-all-no-permission" | "break-all-granter-foreign" => LU_SRC_BREAK_ALL,
        other => panic!("unknown section {other}"),
    }
}

/// The section's parts in the recording's fixed order, with their owners:
/// the caller's, the aux child's, the second child's and the foreign part's.
fn lu_parts(name: &str) -> &'static [(&'static str, &'static str)] {
    match lu_layout(name) {
        Layout::TwoSolo | Layout::LinkedTwo => &[
            (LU_CALLER_PART, LU_OWNER_AGENT),
            (LU_CHILD_PART, LU_OWNER_AGENT),
        ],
        Layout::ForeignSolo => &[
            (LU_CALLER_PART, LU_OWNER_AGENT),
            (LU_FOREIGN_PART, LU_OTHER_AGENT),
        ],
        Layout::LinkedThree => &[
            (LU_CALLER_PART, LU_OWNER_AGENT),
            (LU_CHILD_PART, LU_OWNER_AGENT),
            (LU_SECOND_PART, LU_OWNER_AGENT),
        ],
    }
}

/// The grant the section's caller item carries: the owner's grant on the
/// sections that run their operation, the foreign agent's on the two
/// granter refusals, and none — the fresh item — on the three no-permission
/// sections.
fn lu_grant(name: &str) -> Option<(&'static str, i32)> {
    match name {
        "create-link"
        | "create-link-parent-zero"
        | "create-link-foreign-owner"
        | "break-child"
        | "break-root"
        | "break-all" => Some((LU_OWNER_AGENT, LU_CHANGE_LINKS)),
        "create-link-granter-foreign" | "break-all-granter-foreign" => {
            Some((LU_OTHER_AGENT, LU_CHANGE_LINKS))
        }
        "create-link-no-permission" | "break-link-no-permission" | "break-all-no-permission" => {
            None
        }
        other => panic!("unknown section {other}"),
    }
}

/// The call the section's script makes, as the recording's `call` line names
/// it.
fn lu_call(name: &str) -> String {
    match name {
        "create-link" | "create-link-no-permission" | "create-link-granter-foreign" => {
            format!("llCreateLink(\"{LU_CHILD_PART}\", 1)")
        }
        "create-link-parent-zero" => format!("llCreateLink(\"{LU_CHILD_PART}\", 0)"),
        "create-link-foreign-owner" => format!("llCreateLink(\"{LU_FOREIGN_PART}\", 1)"),
        "break-child" | "break-link-no-permission" => "llBreakLink(2)".to_owned(),
        "break-root" => "llBreakLink(1)".to_owned(),
        "break-all" | "break-all-no-permission" | "break-all-granter-foreign" => {
            "llBreakAllLinks()".to_owned()
        }
        other => panic!("unknown section {other}"),
    }
}

/// The section's roles in the recording's order.
fn lu_roles(name: &str) -> &'static [&'static str] {
    match lu_layout(name) {
        Layout::ForeignSolo => &["caller"],
        Layout::TwoSolo | Layout::LinkedTwo => &["caller", "aux"],
        Layout::LinkedThree => &["caller", "aux", "aux2"],
    }
}

/// The section's aux roles, in the order the recording rezzes them.
fn lu_aux_roles(name: &str) -> &'static [&'static str] {
    match lu_layout(name) {
        Layout::ForeignSolo => &[],
        Layout::TwoSolo | Layout::LinkedTwo => &["aux"],
        Layout::LinkedThree => &["aux", "aux2"],
    }
}

/// A role's identity, as its script's own source spells it.
fn lu_identity(role: &str) -> &'static str {
    match role {
        "caller" => "CALLER",
        "aux" => "AUX",
        "aux2" => "AUX2",
        other => panic!("unknown role {other}"),
    }
}

/// A role's base line: the entry say the handler writes before any change.
fn lu_base(role: &str) -> String {
    match role {
        "caller" => "CALLER done".to_owned(),
        "aux" => "AUX ready".to_owned(),
        "aux2" => "AUX2 ready".to_owned(),
        other => panic!("unknown role {other}"),
    }
}

/// One recorded role: its run lines, its posted masks and its attributed
/// says.
struct LuRoleRecord {
    name: String,
    state: String,
    queue: usize,
    fires: Option<Vec<i32>>,
    says: Vec<Vec<u8>>,
}

/// One recorded structure line: a part's uuid, its link number and its
/// group's root, read after the run.
struct LuPartRecord {
    uuid: Uuid,
    num: i32,
    root: Uuid,
}

/// One recorded section, every line of it.
struct LuSectionRecord {
    name: String,
    engine: Option<String>,
    caller_hash: Option<String>,
    aux_hash: Option<String>,
    aux2_hash: Option<String>,
    parts: Vec<(Uuid, Uuid)>,
    grant: Option<(Uuid, i32)>,
    call: Option<String>,
    roles: Vec<LuRoleRecord>,
    errors: Vec<Vec<u8>>,
    structure: Vec<LuPartRecord>,
    /// The section's parse phase: 0 the head, 1 the role blocks, 2 the error
    /// lines, 3 the structure lines. The recording's line order never runs
    /// backwards through it.
    phase: u8,
}

impl LuSectionRecord {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            engine: None,
            caller_hash: None,
            aux_hash: None,
            aux2_hash: None,
            parts: Vec::new(),
            grant: None,
            call: None,
            roles: Vec::new(),
            errors: Vec::new(),
            structure: Vec::new(),
            phase: 0,
        }
    }
}

/// The recording, parsed and checked against itself: the digest over it, the
/// pin, and every section's lines against the tables above — the script
/// hashes against the fixture's own sources, the part uuids and owners, the
/// grant, the call, every role's says against its fires, and the shape of
/// the run lines.
fn lu_recording() -> Vec<LuSectionRecord> {
    let text = include_str!("../../../../../fixtures/script-oracle/link-unlink.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/link-unlink.sha256");
    assert_eq!(
        lu_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let mut sections: Vec<LuSectionRecord> = Vec::new();
    let mut current: Option<LuSectionRecord> = None;
    let mut pins = 0;
    for (index, line) in text.lines().enumerate() {
        let at = format!("line {}: {line:?}", index + 1);
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert!(
                    current.is_none(),
                    "a pin line after a section begins ({at})"
                );
                let sha = words
                    .next()
                    .unwrap_or_else(|| panic!("a pin line has no sha ({at})"));
                assert_eq!(
                    sha, LU_PIN,
                    "link-unlink.txt is not the recording at the pin ({at})"
                );
                assert!(words.next().is_none(), "a pin line has extra words ({at})");
                pins += 1;
            }
            Some("section") => {
                if let Some(done) = current.take() {
                    sections.push(lu_finish(done));
                }
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name ({at})"));
                lu_layout(name);
                current = Some(LuSectionRecord::new(name));
            }
            Some("engine") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(
                    acc.phase, 0,
                    "an engine line follows the role blocks ({at})"
                );
                acc.engine = Some(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("an engine line has no name ({at})"))
                        .to_owned(),
                );
                assert!(
                    words.next().is_none(),
                    "an engine line has extra words ({at})"
                );
            }
            Some("script") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 0, "a script line follows the role blocks ({at})");
                let role = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no role ({at})"));
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash ({at})"))
                    .to_owned();
                assert!(
                    words.next().is_none(),
                    "a script line has extra words ({at})"
                );
                match role {
                    "caller" => assert!(
                        acc.caller_hash.replace(hash).is_none(),
                        "the section's caller script line comes twice ({at})"
                    ),
                    "aux" => assert!(
                        acc.aux_hash.replace(hash).is_none(),
                        "the section's aux script line comes twice ({at})"
                    ),
                    "aux2" => assert!(
                        acc.aux2_hash.replace(hash).is_none(),
                        "the section's aux2 script line comes twice ({at})"
                    ),
                    other => panic!("a script line for the role {other} ({at})"),
                }
            }
            Some("part") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 0, "a part line follows the role blocks ({at})");
                let uuid = lu_uuid(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a part line has no uuid ({at})")),
                    &at,
                );
                assert_eq!(
                    words.next(),
                    Some("owner"),
                    "a part line has no owner ({at})"
                );
                let owner = lu_uuid(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a part line has no owner ({at})")),
                    &at,
                );
                assert!(words.next().is_none(), "a part line has extra words ({at})");
                acc.parts.push((uuid, owner));
            }
            Some("grant") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 0, "a grant line follows the role blocks ({at})");
                let granter = lu_uuid(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a grant line has no granter ({at})")),
                    &at,
                );
                let mask: i32 = words
                    .next()
                    .unwrap_or_else(|| panic!("a grant line has no mask ({at})"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the grant mask is not a number: {error} ({at})")
                    });
                assert!(
                    words.next().is_none(),
                    "a grant line has extra words ({at})"
                );
                assert!(
                    acc.grant.replace((granter, mask)).is_none(),
                    "the section's grant line comes twice ({at})"
                );
            }
            Some("call") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 0, "a call line follows the role blocks ({at})");
                let rest: Vec<&str> = words.by_ref().collect();
                assert!(!rest.is_empty(), "a call line has no call ({at})");
                assert!(
                    acc.call.replace(rest.join(" ")).is_none(),
                    "the section's call line comes twice ({at})"
                );
            }
            Some("run") => {
                let acc = lu_open(&mut current, &at);
                let role = words
                    .next()
                    .unwrap_or_else(|| panic!("a run line has no role ({at})"));
                let expected = lu_roles(&acc.name).get(acc.roles.len()).unwrap_or_else(|| {
                    panic!(
                        "a run line for a role the {} layout has no ({at})",
                        acc.name
                    )
                });
                assert_eq!(
                    role, *expected,
                    "a run line for the wrong role in {} ({at})",
                    acc.name
                );
                assert_eq!(
                    words.next(),
                    Some("state"),
                    "a run line has no state ({at})"
                );
                let state = words
                    .next()
                    .unwrap_or_else(|| panic!("a run line has no state ({at})"))
                    .to_owned();
                assert_eq!(
                    words.next(),
                    Some("queue"),
                    "a run line has no queue ({at})"
                );
                let queue: usize = words
                    .next()
                    .unwrap_or_else(|| panic!("a run line has no queue count ({at})"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number: {error} ({at})")
                    });
                assert!(words.next().is_none(), "a run line has extra words ({at})");
                acc.roles.push(LuRoleRecord {
                    name: role.to_owned(),
                    state,
                    queue,
                    fires: None,
                    says: Vec::new(),
                });
                acc.phase = 1;
            }
            Some("fires") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 1, "a fires line outside the role blocks ({at})");
                let role = words
                    .next()
                    .unwrap_or_else(|| panic!("a fires line has no role ({at})"));
                let last = acc
                    .roles
                    .last_mut()
                    .unwrap_or_else(|| panic!("a fires line before any run line ({at})"));
                assert_eq!(role, last.name, "a fires line for the wrong role ({at})");
                let value = words
                    .next()
                    .unwrap_or_else(|| panic!("a fires line has no value ({at})"));
                let fires = if value == "none" {
                    Vec::new()
                } else {
                    value
                        .split(',')
                        .map(|mask| {
                            mask.parse::<i32>().unwrap_or_else(|error| {
                                panic!("a fires mask is not a number: {error} ({at})")
                            })
                        })
                        .collect()
                };
                assert!(
                    words.next().is_none(),
                    "a fires line has extra words ({at})"
                );
                assert!(
                    last.fires.replace(fires).is_none(),
                    "a role's fires line comes twice ({at})"
                );
            }
            Some("say") => {
                let acc = lu_open(&mut current, &at);
                assert_eq!(acc.phase, 1, "a say line outside the role blocks ({at})");
                let role = words
                    .next()
                    .unwrap_or_else(|| panic!("a say line has no role ({at})"));
                let last = acc
                    .roles
                    .last()
                    .unwrap_or_else(|| panic!("a say line before any run line ({at})"));
                assert_eq!(role, last.name, "a say line for the wrong role ({at})");
                let channel: i32 = words
                    .next()
                    .unwrap_or_else(|| panic!("a say line has no channel ({at})"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the say channel is not a number: {error} ({at})")
                    });
                assert_eq!(channel, 0, "a say line carries channel {channel} ({at})");
                let bytes = lu_hex(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a say line has no hex ({at})")),
                    "say hex",
                );
                assert!(words.next().is_none(), "a say line has extra words ({at})");
                acc.roles
                    .last_mut()
                    .expect("a say line keeps its role")
                    .says
                    .push(bytes);
            }
            Some("error") => {
                let acc = lu_open(&mut current, &at);
                assert!(acc.phase >= 1, "an error line before any role block ({at})");
                assert_eq!(
                    acc.roles.len(),
                    lu_roles(&acc.name).len(),
                    "an error line before every role block is written ({at})"
                );
                acc.phase = 2;
                let bytes = lu_hex(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("an error line has no hex ({at})")),
                    "error hex",
                );
                assert!(
                    words.next().is_none(),
                    "an error line has extra words ({at})"
                );
                acc.errors.push(bytes);
            }
            Some("link") => {
                let acc = lu_open(&mut current, &at);
                assert!(acc.phase >= 1, "a link line before any role block ({at})");
                assert_eq!(
                    acc.roles.len(),
                    lu_roles(&acc.name).len(),
                    "a link line before every role block is written ({at})"
                );
                acc.phase = 3;
                assert_eq!(words.next(), Some("part"), "a link line has no part ({at})");
                let uuid = lu_uuid(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a link line has no uuid ({at})")),
                    &at,
                );
                assert_eq!(
                    words.next(),
                    Some("num"),
                    "a link line has no number ({at})"
                );
                let num: i32 = words
                    .next()
                    .unwrap_or_else(|| panic!("a link line has no number ({at})"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the link number is not a number: {error} ({at})")
                    });
                assert_eq!(words.next(), Some("root"), "a link line has no root ({at})");
                let root = lu_uuid(
                    words
                        .next()
                        .unwrap_or_else(|| panic!("a link line has no root ({at})")),
                    &at,
                );
                assert!(words.next().is_none(), "a link line has extra words ({at})");
                acc.structure.push(LuPartRecord { uuid, num, root });
            }
            Some(other) => panic!("unknown line {other:?} ({at})"),
            None => panic!("an empty line ({at})"),
        }
    }
    assert_eq!(pins, 1, "link-unlink.txt holds {pins} pin lines, not one");
    let done = current
        .take()
        .expect("link-unlink.txt ends without a section");
    sections.push(lu_finish(done));
    assert_eq!(
        sections.len(),
        LU_SECTIONS,
        "link-unlink.txt holds {} sections, not {}",
        sections.len(),
        LU_SECTIONS
    );
    sections
}

/// The section being filled, panicking on a head line before any section.
fn lu_open<'a>(current: &'a mut Option<LuSectionRecord>, at: &str) -> &'a mut LuSectionRecord {
    current
        .as_mut()
        .unwrap_or_else(|| panic!("a line before any section begins ({at})"))
}

/// One section, checked whole: the engine, the three script hashes against
/// the fixture's own sources, the parts against the layout's table, the
/// grant, the call, every role's says against its own fires, and the
/// structure's coverage of the parts.
fn lu_finish(acc: LuSectionRecord) -> LuSectionRecord {
    let name = acc.name.clone();
    let layout = lu_layout(&name);
    assert_eq!(acc.phase, 3, "the {name} section holds no structure lines");
    assert_eq!(
        acc.engine.as_deref(),
        Some("InWorldz.Phlox"),
        "the {name} section was not recorded on the pinned Phlox engine"
    );
    let source = lu_source(&name);
    assert_eq!(
        acc.caller_hash.as_deref(),
        Some(lu_sha256(source.as_bytes()).as_str()),
        "the {name} section is not the recording of its caller script"
    );
    let aux_hash = lu_sha256(LU_SRC_AUX.as_bytes());
    let aux2_hash = lu_sha256(LU_SRC_AUX2.as_bytes());
    match layout {
        Layout::ForeignSolo => assert!(
            acc.aux_hash.is_none() && acc.aux2_hash.is_none(),
            "the {name} section carries an aux script its layout has no"
        ),
        Layout::TwoSolo | Layout::LinkedTwo => {
            assert_eq!(
                acc.aux_hash.as_deref(),
                Some(aux_hash.as_str()),
                "the {name} section is not the recording of the aux script"
            );
            assert!(
                acc.aux2_hash.is_none(),
                "the {name} section carries an aux2 script its layout has no"
            );
        }
        Layout::LinkedThree => {
            assert_eq!(
                acc.aux_hash.as_deref(),
                Some(aux_hash.as_str()),
                "the {name} section is not the recording of the aux script"
            );
            assert_eq!(
                acc.aux2_hash.as_deref(),
                Some(aux2_hash.as_str()),
                "the {name} section is not the recording of the aux2 script"
            );
        }
    }
    let want = lu_parts(&name);
    assert_eq!(
        acc.parts.len(),
        want.len(),
        "the {name} section holds {} parts, its layout has {}",
        acc.parts.len(),
        want.len()
    );
    for ((uuid, owner), (want_uuid, want_owner)) in acc.parts.iter().zip(want) {
        assert_eq!(
            uuid,
            &lu_uuid(want_uuid, &name),
            "the {name} section's part order"
        );
        assert_eq!(
            owner,
            &lu_uuid(want_owner, &name),
            "the {name} section's part owner"
        );
    }
    let want_grant = lu_grant(&name).map(|(granter, mask)| (lu_uuid(granter, &name), mask));
    assert_eq!(acc.grant, want_grant, "the {name} section's grant");
    assert_eq!(
        acc.call.as_deref(),
        Some(lu_call(&name).as_str()),
        "the {name} section's call line"
    );
    let want_roles = lu_roles(&name);
    let got_roles: Vec<&str> = acc.roles.iter().map(|role| role.name.as_str()).collect();
    assert_eq!(got_roles, want_roles, "the {name} section's roles");
    for role in &acc.roles {
        let ident = lu_identity(&role.name);
        let mut want_says = vec![lu_base(&role.name)];
        want_says.extend(
            role.fires
                .as_ref()
                .unwrap_or_else(|| panic!("the {} role has no fires line", role.name))
                .iter()
                .map(|mask| format!("{ident} changed {mask}")),
        );
        let got_says: Vec<String> = role
            .says
            .iter()
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .collect();
        assert_eq!(
            got_says, want_says,
            "the {name} section's {} role says do not follow its fires",
            role.name
        );
        assert_eq!(
            role.state, "Waiting",
            "the pin did not settle the {name} section's {} role",
            role.name
        );
    }
    for error in &acc.errors {
        let text = String::from_utf8(error.clone())
            .unwrap_or_else(|err| panic!("an error line is not UTF-8: {err}"));
        assert!(
            text.starts_with("Script error: "),
            "the {name} section's error is not a script error shout: {text}"
        );
    }
    assert_eq!(
        acc.structure.len(),
        acc.parts.len(),
        "the {name} section's structure lines do not cover its parts"
    );
    for (record, (uuid, _)) in acc.structure.iter().zip(&acc.parts) {
        assert_eq!(&record.uuid, uuid, "the {name} section's structure order");
    }
    acc
}

/// The recording's role by name.
fn lu_role<'a>(section: &'a LuSectionRecord, name: &str) -> &'a LuRoleRecord {
    section
        .roles
        .iter()
        .find(|role| role.name == name)
        .unwrap_or_else(|| panic!("the recording holds no {name} role"))
}

/// One recorded part's uuid and owner, parsed.
fn lu_uuid(text: &str, at: &str) -> Uuid {
    Uuid::parse_str(text).unwrap_or_else(|error| panic!("{text} is not a uuid: {error} ({at})"))
}

/// Lowercase hex, the tool's own `Hex`, decoded.
fn lu_hex(text: &str, what: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the {what} has a half byte: {text}"
    );
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[2 * i..2 * i + 2], 16)
                .unwrap_or_else(|error| panic!("the {what} is not hex: {text}: {error}"))
        })
        .collect()
}

fn lu_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One stored part of the replay: a blank part at the recording's uuid and
/// owner, the pin's part default owner mask, the layout's link number, and
/// the role's script item — under the section's grant when it carries one.
fn lu_part(
    uuid: Uuid,
    owner: Uuid,
    link_num: i32,
    item: Option<u128>,
    grant: Option<(Uuid, i32)>,
) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.owner_id = owner;
    // The pin's part default: `PermissionMask.All | PermissionMask.Export`
    // (`SceneObjectPart.cs` 556), which carries the modify bit the create's
    // owner-and-modify gate reads.
    part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
    part.link_num = link_num;
    if let Some(item_id) = item {
        let mut row = crate::xml::blank_item(1);
        row.item_id = Uuid::from_u128(item_id);
        row.inv_type = INV_TYPE_LSL;
        row.asset_type = ASSET_TYPE_LSL_TEXT;
        row.running = true;
        if let Some((granter, mask)) = grant {
            row.perms_granter = granter;
            row.perms_mask = mask;
        }
        part.items.push(row);
    }
    part
}

/// One stored group, the root first as the recorder's layouts hold them.
fn lu_group(parts: Vec<ObjectPart>) -> ObjectGroup {
    ObjectGroup {
        from_item_id: Uuid::nil(),
        rez_parameter: None,
        parts,
    }
}

/// One running session: the sink's end and what it has said and faulted on.
struct LuSession {
    name: &'static str,
    item: u128,
    notes: Receiver<RegionNote>,
    says: Vec<(i32, Vec<u8>)>,
    faults: Vec<String>,
}

impl LuSession {
    /// The session's channel-0 lines, in order.
    fn ch0(&self) -> Vec<&[u8]> {
        self.says
            .iter()
            .filter(|(channel, _)| *channel == 0)
            .map(|(_, message)| message.as_slice())
            .collect()
    }

    /// The session's debug-channel shouts, in order.
    fn shouts(&self) -> Vec<&[u8]> {
        self.says
            .iter()
            .filter(|(channel, _)| *channel == DEBUG_CHANNEL)
            .map(|(_, message)| message.as_slice())
            .collect()
    }

    /// Every note the sink has already handed over.
    fn drain(&mut self) {
        while let Ok(note) = self.notes.try_recv() {
            match note {
                RegionNote::Says(batch) => self
                    .says
                    .extend(batch.into_iter().map(|say| (say.channel, say.message))),
                RegionNote::Ran(_) => {}
                RegionNote::Fault(text) => self.faults.push(text),
                RegionNote::Killed { message } => self.faults.push(message),
            }
        }
    }

    /// The session's says as text, for a failure message.
    fn text(&self) -> Vec<String> {
        self.says
            .iter()
            .map(|(_, message)| String::from_utf8_lossy(message).into_owned())
            .collect()
    }
}

/// The region start of one session through the frame, the production path's.
fn lu_start(
    frame: &TerrainFrame,
    name: &'static str,
    part: Uuid,
    item: u128,
    source: &str,
) -> LuSession {
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let script_item = RegionScriptItem {
        item_id: Uuid::from_u128(item),
        part_id: part,
        asset_id: Uuid::nil(),
    };
    let outcome = frame
        .start_region_script(script_item, source.as_bytes(), true, sink, shipped_layout())
        .unwrap()
        .blocking_wait()
        .unwrap();
    assert!(
        matches!(outcome, RegionScriptOutcome::Started { .. }),
        "the {name} script did not start: {outcome:?}"
    );
    LuSession {
        name,
        item,
        notes: rx,
        says: Vec::new(),
        faults: Vec::new(),
    }
}

/// One pump at the frozen clock's current reading: the drive the thread runs
/// for its sessions.
fn lu_pump(thread: &Arc<ScriptThread>, now: &mut u64) {
    let report = thread.set_region_clock(Some(*now)).expect("the pump runs");
    assert!(
        !report.capped,
        "the drain hit a cap after {} passes and {} drives",
        report.passes, report.drives
    );
}

/// The aux scripts settled on their own before the caller runs: each one's
/// channel-0 stream opens with its ready line and the arrival change's, the
/// pair the pin's own settle requires. The clock steps as it waits, though
/// nothing here sleeps.
fn lu_settle_aux(
    thread: &Arc<ScriptThread>,
    sessions: &mut [LuSession],
    now: &mut u64,
    name: &str,
) {
    if sessions.is_empty() {
        return;
    }
    let deadline = Instant::now() + LU_WAIT;
    loop {
        for session in sessions.iter_mut() {
            session.drain();
        }
        let settled = sessions.iter().all(|session| {
            let ident = lu_identity(session.name);
            let want = [format!("{ident} ready"), format!("{ident} changed 1024")];
            let text: Vec<String> = session
                .ch0()
                .iter()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                .collect();
            text.starts_with(&want[..])
        });
        if settled {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the {name} section's aux scripts did not settle: {}",
            lu_diagnostic(sessions)
        );
        *now += LU_STEP;
        lu_pump(thread, now);
        std::thread::sleep(LU_TICK);
    }
}

/// What every session holds, for a settle timeout's message.
fn lu_diagnostic(sessions: &[LuSession]) -> String {
    sessions
        .iter()
        .map(|session| {
            format!(
                "{}: {} channel-0 line(s) {:?}, {} fault(s)",
                session.name,
                session.ch0().len(),
                session.text(),
                session.faults.len()
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// One section's whole replay: the stored layout under the recording's ids,
/// the aux scripts settled first, the caller's operation inside its start,
/// the settle on the stepped frozen clock, the quiesce, and the four
/// compares — the runs, every role's says, the section's error shouts and
/// the structure the run left.
fn lu_run_section(name: &str) {
    let sections = lu_recording();
    let section = sections
        .iter()
        .find(|found| found.name == name)
        .unwrap_or_else(|| panic!("the recording holds no {name} section"));
    let layout = lu_layout(name);

    // The stored parts: the recording's uuids and owners, the layout's link
    // numbers — a solo's root numbers 0 (`SetRootPart`), a linked set's root
    // 1 and its children 2 up — and the role's item, the caller's under the
    // recording's grant and the aux items fresh.
    let nums: [i32; 3] = match layout {
        Layout::TwoSolo | Layout::ForeignSolo => [0, 0, 0],
        Layout::LinkedTwo => [1, 2, 0],
        Layout::LinkedThree => [1, 2, 3],
    };
    let parts: Vec<ObjectPart> = section
        .parts
        .iter()
        .enumerate()
        .map(|(index, (uuid, owner))| {
            let (item, grant) = match (index, layout) {
                (0, _) => (Some(LU_ITEM_CALLER), section.grant),
                (1, Layout::ForeignSolo) => (None, None),
                (1, _) => (Some(LU_ITEM_AUX), None),
                (2, _) => (Some(LU_ITEM_AUX2), None),
                _ => (None, None),
            };
            lu_part(*uuid, *owner, nums[index], item, grant)
        })
        .collect();
    let mut groups: Vec<ObjectGroup> = Vec::new();
    match layout {
        Layout::TwoSolo | Layout::ForeignSolo => {
            groups.push(lu_group(vec![parts[0].clone()]));
            groups.push(lu_group(vec![parts[1].clone()]));
        }
        Layout::LinkedTwo => {
            groups.push(lu_group(vec![parts[0].clone(), parts[1].clone()]));
        }
        Layout::LinkedThree => {
            groups.push(lu_group(vec![
                parts[0].clone(),
                parts[1].clone(),
                parts[2].clone(),
            ]));
        }
    }
    let frame = TerrainFrame::with_objects(None, Arc::new(groups), None)
        .unwrap_or_else(|error| panic!("the {name} section's frame did not open: {error}"));
    // The module-less harness's edit answer: `NoModule` answers true before
    // any rule (docs/found/Q507.md), as the pin's `CanEditObject` does where
    // no permissions module is registered.
    frame
        .set_edit_permissions(PermissionMode::NoModule)
        .unwrap()
        .blocking_wait()
        .unwrap();

    let thread = frame
        .script_thread_handle()
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the frame started a script thread");
    let mut now = LU_T0;
    thread
        .set_region_clock(Some(now))
        .expect("the clock freezes");

    // The aux scripts first, settled on their own: the caller's operation
    // must not post over an arrival change still undelivered, as the pin's
    // section requires.
    let mut sessions: Vec<LuSession> = Vec::new();
    for role in lu_aux_roles(name) {
        let (part_uuid, item, source) = match *role {
            "aux" => (section.parts[1].0, LU_ITEM_AUX, LU_SRC_AUX),
            "aux2" => (section.parts[2].0, LU_ITEM_AUX2, LU_SRC_AUX2),
            other => panic!("unknown aux role {other}"),
        };
        sessions.push(lu_start(&frame, role, part_uuid, item, source));
    }
    lu_settle_aux(&thread, &mut sessions, &mut now, name);

    // The caller: its start carries the operation inside `state_entry`, the
    // scene call answering on this frame thread while the script thread
    // blocks (D39).
    sessions.push(lu_start(
        &frame,
        "caller",
        section.parts[0].0,
        LU_ITEM_CALLER,
        lu_source(name),
    ));

    // The settle: every session's channel-0 stream at its recorded length,
    // and the caller's shouts at the recorded count. The clock steps as the
    // loop waits, which is what wakes the sections' sleeps — the pin's
    // thousand milliseconds and the throttle's fifteen.
    let deadline = Instant::now() + LU_WAIT;
    loop {
        for session in sessions.iter_mut() {
            session.drain();
        }
        let settled = sessions.iter().all(|session| {
            let role = lu_role(section, session.name);
            session.ch0().len() >= role.says.len()
                && (session.name != "caller" || session.shouts().len() >= section.errors.len())
        });
        if settled {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the {name} section did not settle: {}",
            lu_diagnostic(&sessions)
        );
        now += LU_STEP;
        lu_pump(&thread, &mut now);
        std::thread::sleep(LU_TICK);
    }

    // The quiesce: a step past the last wake, a pump, and a short window in
    // which anything that still arrives lands in the compares below rather
    // than after them.
    now += LU_STEP * 5;
    lu_pump(&thread, &mut now);
    let quiet = Instant::now() + LU_QUIET;
    while Instant::now() < quiet {
        for session in sessions.iter_mut() {
            session.drain();
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // The runs: each session's state and queue against its recorded lines.
    for session in &sessions {
        assert!(
            session.faults.is_empty(),
            "the {} script faulted: {:?}",
            session.name,
            session.faults
        );
        let state = thread
            .session_state(Uuid::from_u128(session.item))
            .expect("the state reads")
            .expect("the session is held");
        let role = lu_role(section, session.name);
        assert_eq!(
            state.runstate.name(),
            role.state,
            "the {} script's run state",
            session.name
        );
        assert_eq!(
            state.queue.len(),
            role.queue,
            "the {} script's queue",
            session.name
        );
        assert_eq!(
            state.wake, None,
            "the resting {} script left a wake",
            session.name
        );
    }

    // The says: every channel-0 line of every role, byte for byte, by
    // position — the recording's own lines, which its fires tables already
    // vouch for.
    for session in &sessions {
        let role = lu_role(section, session.name);
        let got = session.ch0();
        assert_eq!(
            got.len(),
            role.says.len(),
            "the {} script said {} lines, the pin recorded {}",
            session.name,
            got.len(),
            role.says.len()
        );
        for (index, (got_line, want_line)) in got.into_iter().zip(&role.says).enumerate() {
            assert_eq!(
                got_line,
                want_line.as_slice(),
                "line {index} of the {} script: Ferroan says {:?}, the pin recorded {:?}",
                session.name,
                String::from_utf8_lossy(got_line),
                String::from_utf8_lossy(want_line)
            );
        }
    }

    // The errors: the caller's debug-channel shouts, byte for byte.
    let caller = sessions
        .iter()
        .find(|session| session.name == "caller")
        .expect("the section has a caller");
    let got = caller.shouts();
    assert_eq!(
        got.len(),
        section.errors.len(),
        "the section shouted {} lines, the pin recorded {}",
        got.len(),
        section.errors.len()
    );
    for (index, (got_line, want_line)) in got.into_iter().zip(&section.errors).enumerate() {
        assert_eq!(
            got_line,
            want_line.as_slice(),
            "error line {index}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(got_line),
            String::from_utf8_lossy(want_line)
        );
    }

    // The structure: each part's link number and its group's root, through
    // the frame, against the recording's after-run lines.
    for record in &section.structure {
        let local = frame
            .objects
            .local_id_of_uuid(record.uuid)
            .unwrap_or_else(|| panic!("no live part carries {}", record.uuid));
        let num = frame
            .objects
            .part_link_num(local)
            .unwrap_or_else(|| panic!("the part {} has no link number", record.uuid));
        assert_eq!(num, record.num, "the part {}'s link number", record.uuid);
        let root = frame
            .objects
            .root_local(local)
            .unwrap_or_else(|| panic!("the part {} has no root", record.uuid));
        let root_uuid = frame
            .objects
            .part_uuid(root)
            .unwrap_or_else(|| panic!("the root of {} has no uuid", record.uuid));
        assert_eq!(
            root_uuid, record.root,
            "the part {}'s group root",
            record.uuid
        );
    }
}

#[test]
fn the_create_link_section_matches_the_phlox_recording() {
    lu_run_section("create-link");
}

#[test]
fn the_create_link_parent_zero_section_matches_the_phlox_recording() {
    lu_run_section("create-link-parent-zero");
}

#[test]
fn the_create_link_no_permission_section_matches_the_phlox_recording() {
    lu_run_section("create-link-no-permission");
}

#[test]
fn the_create_link_granter_foreign_section_matches_the_phlox_recording() {
    lu_run_section("create-link-granter-foreign");
}

#[test]
fn the_create_link_foreign_owner_section_matches_the_phlox_recording() {
    lu_run_section("create-link-foreign-owner");
}

#[test]
fn the_break_child_section_matches_the_phlox_recording() {
    lu_run_section("break-child");
}

#[test]
fn the_break_root_section_matches_the_phlox_recording() {
    lu_run_section("break-root");
}

#[test]
fn the_break_link_no_permission_section_matches_the_phlox_recording() {
    lu_run_section("break-link-no-permission");
}

#[test]
fn the_break_all_section_matches_the_phlox_recording() {
    lu_run_section("break-all");
}

#[test]
fn the_break_all_no_permission_section_matches_the_phlox_recording() {
    lu_run_section("break-all-no-permission");
}

#[test]
fn the_break_all_granter_foreign_section_matches_the_phlox_recording() {
    lu_run_section("break-all-granter-foreign");
}
