// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q505's render-material and GLTF-override recording against the pin:
//! `fixtures/script-oracle/gltf.txt`, written by `tools/script-oracle` from
//! a real Phlox engine on the Tranquillity pin, replayed here on the Ferroan
//! frame through the region-start path — the entry the production region
//! start runs and the entry the bridge's part owner serves (D39) — with the
//! phlox section, whose script the pinned engine cannot compile, matched
//! case by case through the frame's own scene-call channel.
//!
//! The recording holds four sections: the solo prim's materials and
//! overrides through the five functions the pinned SLua engine declares, the
//! same script on a part whose owner mask is not full (the key read becomes
//! NULL_KEY, the state lines are the root section's), the linkset's two prims
//! through the link numbers, and the phlox script — the three functions
//! builtins.txt does not declare, the int answer Phlox's
//! llSetLinkGLTFOverrides gives where the engine declares void, the four error
//! paths whose ShoutError texts the recording carries as `error` lines and
//! nothing in Ferroan reproduces (docs/found/Q505.md).
//!
//! Every case's answer is the pin's own text — the script's llSay lines, hex
//! encoded — and every section's state lines carry the part's final
//! render-material entries and stored override data, so an override codec off
//! by one byte, a rounding taken half-up where the pin rounds to even, a
//! write that landed on the wrong part, a face filter that matched the wrong
//! face and a key shown where the pin hides it all fail the compare byte for
//! byte. The state lines also pin the `MatOvrd` column the writes leave: the
//! column the frame's sync re-serialized is compared against the pin writer's
//! bytes for the recorded state, so a write whose column sync is deleted or
//! skipped fails the compare. The phlox section's full-parameter write pins
//! the whole ToData key order, and its metallic factor (0.0625 at three
//! digits) is the exact round-to-even midpoint: half-up would answer 0.063,
//! the pin 0.062. The
//! root section's last cases pin the codec's two clearing rules — a material
//! write takes the face's overrides with it, and an override edit on a face
//! without a material stores nothing — and the unset base colour pins what
//! an unset leaves: the stored alpha, with the codec's own default colour
//! written over it, while a read that fails writes nothing at all.
//!
//! `gltf.lsl`, `gltf-linkset.lsl` and `gltf-phlox.lsl` are the three scripts,
//! the three `*-cases.txt` the name and expression of every case; the
//! recording's own `script` lines tie the two to the said lines, and
//! `gltf.sha256` covers the recording. The rules no recording can carry —
//! the gone part's null-host answers, in both owner shapes, and the viewer's
//! material word a write offers — are tested beside the replays, on the
//! frame's own request channel and feed.

use super::*;
use crate::entity_queue::{FULL_UPDATE, MATERIAL_OVR};
use crate::terse::ViewerUpdate;
use ferroan_scripting::{ListValue, RegionNote, SceneArgs};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const GLTF_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for a frame answer or the say note.
const GLTF_WAIT: Duration = Duration::from_secs(30);

/// The recorded part ids and material ids of the replay (Gltf.cs), distinct
/// from every other set's.
const GLTF_ROOT_UUID: u128 = 0x5050_0001;
const GLTF_CHILD_UUID: u128 = 0x5050_0002;
const GLTF_ITEM_ROOT: u128 = 0x5050_0011;

/// The agent the delivery test logs in: this set's own block, past the ids
/// the recording carries.
const GLTF_AGENT: u128 = 0x5050_0021;

/// The owner every recorded part carries (Program.cs `Owner`).
const GLTF_OWNER: u128 = 0x2222;
const GLTF_MAT_ASSET: u128 = 0x5050_00a1;
const GLTF_MAT_ITEM: u128 = 0x5050_00b1;

/// The material the prim's inventory names, as the recording's scripts set it.
const GLTF_MAT_NAME: &str = "Q505Mat";

/// `InventoryType.Material` — the item's inventory type. The resolution the
/// recording pins reads the asset type and the name alone.
const GLTF_INV_TYPE_MATERIAL: i32 = 26;

/// `AssetType.Material` — the item's asset type (libopenmetaverse
/// `Enums.cs` 109, "Render material"). Hardcoded here rather than imported
/// from `gltf::ASSET_TYPE_MATERIAL`: the resolver compares against the
/// production constant, so a replay that built the item from the same
/// constant would agree with a wrong value while real inventory rows never
/// resolve.
const GLTF_ASSET_TYPE_MATERIAL: i32 = 57;

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_section(sections: &mut [GltfSection]) -> &mut GltfSection {
    sections
        .last_mut()
        .expect("a gltf.txt line before any section")
}

/// One prim line: the role, the uuid, the owner and the owner mask the part
/// carried, as the recording's `mask` line says.
struct GltfPrim {
    role: String,
    uuid: Uuid,
    owner: Uuid,
    mask: u32,
}

/// One part's recorded state: the materials presence, the per-face entries
/// and the stored overrides in order, every datum hex-decoded. The seed
/// lines carry the same shape without entries.
#[derive(Debug, PartialEq)]
struct GltfPartState {
    materials: bool,
    entries: Vec<(i32, Uuid)>,
    overrides: Option<Vec<(u8, Vec<u8>)>>,
}

/// One recorded section.
struct GltfSection {
    name: String,
    engine: String,
    script: String,
    sides: i32,
    prims: Vec<GltfPrim>,
    seeds: Vec<(String, GltfPartState)>,
    says: Vec<Vec<u8>>,
    errors: Vec<Vec<u8>>,
    states: Vec<(String, GltfPartState)>,
    queue: usize,
}

impl GltfSection {
    /// The owner mask the named prim carried.
    fn mask(&self, role: &str) -> u32 {
        self.prims
            .iter()
            .find(|prim| prim.role == role)
            .unwrap_or_else(|| panic!("the {} section has no {role} prim", self.name))
            .mask
    }

    /// The named prim's final state.
    fn state(&self, role: &str) -> &GltfPartState {
        self.states
            .iter()
            .find(|(name, _)| name == role)
            .map(|(_, state)| state)
            .unwrap_or_else(|| panic!("the {} section records no {role} state", self.name))
    }

    /// The named prim's seed, for the phlox section.
    fn seed(&self, role: &str) -> &GltfPartState {
        self.seeds
            .iter()
            .find(|(name, _)| name == role)
            .map(|(_, state)| state)
            .unwrap_or_else(|| panic!("the {} section seeds no {role} state", self.name))
    }
}

/// The recording and its six input files, every tie checked: the digest over
/// the recording, the pin, the engine, each section's script hash against
/// the script file it is of, the shape — four sections in the order the
/// oracle runs them, one said line per case per section, an empty queue, a
/// positive sides line, the phlox section's two seeds, four error lines and
/// no error line in a replayed section.
struct GltfRecording {
    root_script: &'static str,
    root_cases: Vec<(String, String)>,
    linkset_script: &'static str,
    linkset_cases: Vec<(String, String)>,
    phlox_cases: Vec<(String, String)>,
    sections: Vec<GltfSection>,
}

impl GltfRecording {
    fn section(&self, name: &str) -> &GltfSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

/// One case list: every line the name and expression, tab separated.
fn parse_cases(text: &str) -> Vec<(String, String)> {
    let mut cases = Vec::new();
    for line in text.lines() {
        let (name, expr) = line
            .split_once('\t')
            .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
        assert!(!name.is_empty(), "a case line has no name");
        cases.push((name.to_owned(), expr.to_owned()));
    }
    assert!(!cases.is_empty(), "the case list is empty");
    cases
}

/// The state line's part prefix: `root-material 0 <uuid>` splits at the dash.
fn split_prefix(word: &str) -> (&str, &str) {
    word.split_once('-')
        .unwrap_or_else(|| panic!("a state line has no part prefix: {word}"))
}

/// The state of one part within the vec, created blank when the line is its
/// first.
fn part_state_mut<'a>(
    states: &'a mut Vec<(String, GltfPartState)>,
    role: &str,
) -> &'a mut GltfPartState {
    let index = match states.iter().position(|(name, _)| name == role) {
        Some(index) => index,
        None => {
            states.push((
                role.to_owned(),
                GltfPartState {
                    materials: false,
                    entries: Vec::new(),
                    overrides: None,
                },
            ));
            states.len() - 1
        }
    };
    &mut states[index].1
}

fn gltf_recording() -> GltfRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/gltf.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/gltf.sha256");
    assert_eq!(
        gltf_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let root_script = include_str!("../../../../../fixtures/script-oracle/gltf.lsl");
    let root_hash = gltf_sha256(root_script.as_bytes());
    let root_cases = parse_cases(include_str!(
        "../../../../../fixtures/script-oracle/gltf-cases.txt"
    ));
    let linkset_script = include_str!("../../../../../fixtures/script-oracle/gltf-linkset.lsl");
    let linkset_hash = gltf_sha256(linkset_script.as_bytes());
    let linkset_cases = parse_cases(include_str!(
        "../../../../../fixtures/script-oracle/gltf-linkset-cases.txt"
    ));
    let phlox_script = include_str!("../../../../../fixtures/script-oracle/gltf-phlox.lsl");
    let phlox_hash = gltf_sha256(phlox_script.as_bytes());
    let phlox_cases = parse_cases(include_str!(
        "../../../../../fixtures/script-oracle/gltf-phlox-cases.txt"
    ));

    let mut sections: Vec<GltfSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(GLTF_PIN),
                    "gltf.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(GltfSection {
                    name: name.to_owned(),
                    engine: String::new(),
                    script: String::new(),
                    sides: -1,
                    prims: Vec::new(),
                    seeds: Vec::new(),
                    says: Vec::new(),
                    errors: Vec::new(),
                    states: Vec::new(),
                    queue: usize::MAX,
                });
            }
            Some("engine") => {
                current_section(&mut sections).engine =
                    one_word(&mut words, "an engine").to_owned();
            }
            Some("script") => {
                current_section(&mut sections).script = one_word(&mut words, "a script").to_owned();
            }
            Some("sides") => {
                let sides: i32 = one_word(&mut words, "a sides")
                    .parse()
                    .expect("a sides line is a number");
                current_section(&mut sections).sides = sides;
            }
            Some("prim") => {
                let role = one_word(&mut words, "a prim").to_owned();
                let uuid: Uuid = one_word(&mut words, "a prim uuid")
                    .parse()
                    .unwrap_or_else(|error| panic!("a prim uuid does not parse: {error}"));
                assert_eq!(
                    one_word(&mut words, "a prim"),
                    "owner",
                    "a prim line has no owner word"
                );
                let owner: Uuid = one_word(&mut words, "a prim owner")
                    .parse()
                    .unwrap_or_else(|error| panic!("a prim owner does not parse: {error}"));
                assert_eq!(
                    one_word(&mut words, "a prim"),
                    "mask",
                    "a prim line has no mask word"
                );
                let mask = u32::from_str_radix(one_word(&mut words, "a prim mask"), 16)
                    .unwrap_or_else(|error| panic!("a prim mask does not parse: {error}"));
                assert!(words.next().is_none(), "a prim line has extra words");
                current_section(&mut sections).prims.push(GltfPrim {
                    role,
                    uuid,
                    owner,
                    mask,
                });
            }
            Some("seed") => {
                let role = words
                    .next()
                    .unwrap_or_else(|| panic!("a seed line has no role"));
                let (role, kind) = split_prefix(role);
                let states = &mut current_section(&mut sections).seeds;
                match kind {
                    "materials" => {
                        let value = one_word(&mut words, "a seed materials line");
                        let state = part_state_mut(states, role);
                        match value {
                            "present" => state.materials = true,
                            "none" => state.materials = false,
                            _ => panic!("unknown seed materials line in gltf.txt: {line}"),
                        }
                    }
                    "override" => {
                        let te: u8 = one_word(&mut words, "a seed override face")
                            .parse()
                            .unwrap_or_else(|error| {
                                panic!("a seed override face does not parse: {error}")
                            });
                        let data = hex_decode(one_word(&mut words, "a seed override"));
                        let state = part_state_mut(states, role);
                        state
                            .overrides
                            .get_or_insert_with(Vec::new)
                            .push((te, data));
                    }
                    _ => panic!("unknown seed line in gltf.txt: {line}"),
                }
                assert!(words.next().is_none(), "a seed line has extra words");
            }
            Some("said") => {
                let channel: i32 = words
                    .next()
                    .expect("a said line has no channel")
                    .parse()
                    .expect("the said channel is a number");
                let bytes = hex_decode(words.next().expect("a said line has no hex"));
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(channel, 0, "the recording holds a say on channel {channel}");
                current_section(&mut sections).says.push(bytes);
            }
            Some("error") => {
                let bytes = hex_decode(words.next().expect("an error line has no hex"));
                assert!(words.next().is_none(), "an error line has extra words");
                current_section(&mut sections).errors.push(bytes);
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                current_section(&mut sections).queue = count;
            }
            Some(word) => {
                let (role, kind) = split_prefix(word);
                match kind {
                    "materials" => {
                        let value = one_word(&mut words, "a materials line");
                        let state =
                            part_state_mut(&mut current_section(&mut sections).states, role);
                        match value {
                            "present" => state.materials = true,
                            "none" => state.materials = false,
                            _ => panic!("unknown materials line in gltf.txt: {line}"),
                        }
                    }
                    "material" => {
                        let face: i32 = one_word(&mut words, "a material face")
                            .parse()
                            .expect("a material face is a number");
                        let id: Uuid = one_word(&mut words, "a material uuid")
                            .parse()
                            .unwrap_or_else(|error| {
                                panic!("a material uuid does not parse: {error}")
                            });
                        let state =
                            part_state_mut(&mut current_section(&mut sections).states, role);
                        state.entries.push((face, id));
                    }
                    "override" => {
                        let te: u8 = one_word(&mut words, "an override face")
                            .parse()
                            .expect("an override face is a number");
                        let data = hex_decode(words.next().expect("an override line has no hex"));
                        let state =
                            part_state_mut(&mut current_section(&mut sections).states, role);
                        state
                            .overrides
                            .get_or_insert_with(Vec::new)
                            .push((te, data));
                    }
                    "overrides" => {
                        assert_eq!(
                            one_word(&mut words, "an overrides line"),
                            "none",
                            "an overrides line says more than none"
                        );
                        let state =
                            part_state_mut(&mut current_section(&mut sections).states, role);
                        assert!(
                            state.overrides.is_none()
                                || state.overrides.as_ref().is_some_and(Vec::is_empty),
                            "an overrides none line follows stored overrides"
                        );
                        state.overrides = None;
                    }
                    _ => panic!("unknown seed or state line in gltf.txt: {line}"),
                }
                // The seed block's override lines carry the `seed` word and
                // are parsed above; a bare state override line has no more
                // words.
                assert!(
                    words.next().is_none(),
                    "a seed or state line has extra words: {line}"
                );
            }
            None => panic!("an empty line in gltf.txt"),
        }
    }

    assert_eq!(
        sections.len(),
        4,
        "the recording holds {} sections",
        sections.len()
    );
    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["root", "privacy", "linkset", "phlox"],
        "the recording's sections are not the four states"
    );
    let case_counts = [
        root_cases.len(),
        root_cases.len(),
        linkset_cases.len(),
        phlox_cases.len(),
    ];
    let script_hashes = [&root_hash, &root_hash, &linkset_hash, &phlox_hash];
    for (index, section) in sections.iter().enumerate() {
        assert_eq!(
            section.engine, "InWorldz.Phlox",
            "{} was not recorded on the pinned Phlox engine",
            section.name
        );
        assert_eq!(
            section.script.as_str(),
            script_hashes[index].as_str(),
            "a {} section is not the recording of its script",
            section.name
        );
        assert!(
            section.sides > 0,
            "the {} section records no sides",
            section.name
        );
        assert_eq!(
            section.says.len(),
            case_counts[index],
            "the {} section recorded {} says for {} cases",
            section.name,
            section.says.len(),
            case_counts[index]
        );
        assert_eq!(
            section.queue, 0,
            "the {} section left events in the queue",
            section.name
        );
        let want_prims = if index >= 2 { 2 } else { 1 };
        assert_eq!(
            section.prims.len(),
            want_prims,
            "the {} section holds {} prims",
            section.name,
            section.prims.len()
        );
        for prim in &section.prims {
            assert_eq!(
                prim.owner,
                Uuid::from_u128(GLTF_OWNER),
                "a {} prim's owner is not the recorded one",
                section.name
            );
        }
        let want_states = if index >= 2 { 2 } else { 1 };
        assert_eq!(
            section.states.len(),
            want_states,
            "the {} section holds {} part states",
            section.name,
            section.states.len()
        );
        let want_errors = if index == 3 { 4 } else { 0 };
        assert_eq!(
            section.errors.len(),
            want_errors,
            "the {} section recorded {} shouts, not {want_errors}",
            section.name,
            section.errors.len()
        );
    }
    let phlox = &sections[3];
    assert_eq!(phlox.seeds.len(), 2, "the phlox section seeds two parts");
    for (role, seed) in &phlox.seeds {
        assert!(seed.materials, "the phlox {role} seed carries no materials");
        assert!(
            seed.overrides
                .as_ref()
                .is_some_and(|overrides| !overrides.is_empty()),
            "the phlox {role} seed carries no override"
        );
    }
    GltfRecording {
        root_script,
        root_cases,
        linkset_script,
        linkset_cases,
        phlox_cases,
        sections,
    }
}

/// One word of a line, with the line's context in the panic.
fn one_word<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> &'a str {
    words.next().unwrap_or_else(|| panic!("{what} has no word"))
}

/// One stored part for the replay: a blank part with the given uuid, link
/// number, owner mask, items and seeded materials.
fn gltf_part(
    uuid: Uuid,
    link_num: i32,
    owner_mask: u32,
    items: Vec<crate::objects::InventoryItem>,
    materials: Option<crate::payloads::RenderMaterials>,
) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.link_num = link_num;
    part.owner_mask = owner_mask;
    part.items = items;
    part.shape.materials = materials.clone();
    // The raw column stays in sync with the shape the way persist writes it.
    part.raw.mat_ovrd = crate::xml::materials_mat_ovrd(&materials);
    part
}

/// The running LSL item of one replay.
fn gltf_lsl_item(item: u128) -> crate::objects::InventoryItem {
    let mut row = crate::xml::blank_item(1);
    row.item_id = Uuid::from_u128(item);
    row.inv_type = INV_TYPE_LSL;
    row.running = true;
    row
}

/// The material item every section's root carries: the name the by-name
/// cases set, at the pinned asset and item ids.
fn gltf_material_item() -> crate::objects::InventoryItem {
    let mut row = crate::xml::blank_item(1);
    row.item_id = Uuid::from_u128(GLTF_MAT_ITEM);
    row.inv_type = GLTF_INV_TYPE_MATERIAL;
    row.asset_type = GLTF_ASSET_TYPE_MATERIAL;
    row.name = GLTF_MAT_NAME.to_owned();
    row.asset_id = Uuid::from_u128(GLTF_MAT_ASSET);
    row
}

/// A frame holding one group with the given parts.
fn gltf_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
    TerrainFrame::with_objects(
        None,
        Arc::new(vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        }]),
        None,
    )
    .expect("the frame builds")
}

/// The region start of one stored item through the frame: the answer's says
/// and the sink's notes (the scale replay's own shape — the production path
/// the bridge's part owner serves).
fn start_gltf_script(
    frame: &TerrainFrame,
    part: Uuid,
    item: u128,
    source: &str,
) -> (Vec<HostSay>, Vec<HostSay>) {
    let item = RegionScriptItem {
        item_id: Uuid::from_u128(item),
        part_id: part,
        asset_id: Uuid::nil(),
    };
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let outcome = frame
        .start_region_script(item, source.as_bytes(), true, sink, shipped_layout())
        .expect("the frame is running")
        .blocking_wait()
        .expect("the region start answered");
    let says = match outcome {
        RegionScriptOutcome::Started {
            says,
            ran_state_entry,
            finished,
            ..
        } => {
            assert!(ran_state_entry, "state_entry did not run");
            assert!(finished, "the region start did not finish");
            says
        }
        other => panic!("the section did not start: {other:?}"),
    };
    let notes = match rx.recv_timeout(GLTF_WAIT) {
        Ok(RegionNote::Says(says)) => says,
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    };
    (says, notes)
}

/// One scene call on the frame's request channel — the bridge's own shape —
/// and the answer the frame's loop gave (the scale replay's own helper).
fn call(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(GLTF_WAIT)
        .expect("the frame did not answer")
}

/// The replay's read of one part's render materials, through the frame: the
/// stored scene's own read, on the frame thread, after the run's writes
/// landed.
fn read_materials(frame: &TerrainFrame, uuid: Uuid) -> PartMaterialsState {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .part_materials(local)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the read answered")
        .unwrap_or_else(|| panic!("the part {uuid} is not live"))
}

/// Every said line against the recording, byte for byte, each one named by
/// its case (the scale replay's own compare).
fn assert_says(what: &str, cases: &[(String, String)], got: &[HostSay], recorded: &[Vec<u8>]) {
    assert_eq!(
        got.len(),
        recorded.len(),
        "the {what} section said {} lines, the pin recorded {}",
        got.len(),
        recorded.len()
    );
    assert_eq!(
        got.len(),
        cases.len(),
        "the {what} section's says do not line up with the case list"
    );
    for (((name, _expr), say), want) in cases.iter().zip(got).zip(recorded) {
        assert_eq!(say.channel, 0, "the case {name} did not say on channel 0");
        assert_eq!(
            &say.message,
            want,
            "case {name}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
}

/// The `MatOvrd` column bytes the pin's writer produces for the recorded
/// state: `RenderMaterialsOvrToRawBin` (PrimitiveBaseShape.cs 1494–1535 at
/// Pin10) — null for a part whose materials object was never created, `[0]`
/// for one with no non-empty override ("store so outdated viewer caches can
/// be updated"), else the count byte and each non-empty entry's face, its
/// data's UTF-16 length low byte then high, and the data's UTF-8 bytes. The
/// entries are the recording's own state lines, hex-decoded, and the format
/// is the pin writer's — Ferroan's `materials_bin` is its port — so the
/// column a write leaves must equal the pin writer's bytes for the state the
/// pin recorded.
fn expected_mat_ovrd(state: &GltfPartState) -> Option<Vec<u8>> {
    if !state.materials {
        return None;
    }
    let kept: Vec<&(u8, Vec<u8>)> = state
        .overrides
        .as_ref()
        .into_iter()
        .flatten()
        .filter(|(_, data)| !data.is_empty())
        .collect();
    if kept.is_empty() {
        return Some(vec![0]);
    }
    let mut out = vec![kept.len() as u8];
    for (te, data) in kept {
        let text = String::from_utf8(data.clone()).expect("the recording's override data is UTF-8");
        let len = text.encode_utf16().count();
        out.push(*te);
        out.push(len as u8);
        out.push((len >> 8) as u8);
        out.extend_from_slice(data);
    }
    Some(out)
}

/// One part's state against the recording: the materials presence, every
/// face's entry, the entry count (an entry past the last face fails), the
/// stored overrides in order and the `MatOvrd` column the write left, every
/// datum byte for byte.
fn assert_materials(what: &str, sides: i32, want: &GltfPartState, got: &PartMaterialsState) {
    assert_eq!(
        got.materials, want.materials,
        "the {what} materials presence differs"
    );
    assert!(
        got.entries.iter().all(|(te, _)| i32::from(*te) < sides),
        "the {what} carries an entry past its last face"
    );
    for (face, want_id) in &want.entries {
        let got_id = got
            .entries
            .iter()
            .find(|(te, _)| i32::from(*te) == *face)
            .map(|(_, id)| *id)
            .unwrap_or(Uuid::nil());
        assert_eq!(got_id, *want_id, "the {what} face {face} material differs");
    }
    let recorded_nonzero = want.entries.iter().filter(|(_, id)| !id.is_nil()).count();
    assert_eq!(
        got.entries.len(),
        recorded_nonzero,
        "the {what} entry count differs"
    );
    match (&want.overrides, &got.overrides) {
        (None, None) => {}
        (Some(want_overrides), Some(got_overrides)) => {
            assert_eq!(
                got_overrides.len(),
                want_overrides.len(),
                "the {what} override count differs"
            );
            for ((want_te, want_data), (got_te, got_data)) in
                want_overrides.iter().zip(got_overrides.iter())
            {
                assert_eq!(got_te, want_te, "the {what} override face differs");
                assert_eq!(
                    got_data.as_bytes(),
                    want_data.as_slice(),
                    "the {what} override {got_te} data differs: Ferroan {:?}, the pin recorded {:?}",
                    got_data,
                    String::from_utf8_lossy(want_data)
                );
            }
        }
        _ => panic!("the {what} overrides presence differs"),
    }
    // The `MatOvrd` column the write left, against the recording's state:
    // the sync inside `apply_render_materials` re-serializes the column from
    // the override list the edit left, and this is the only read of the
    // column in the tree — without it the sync line could be deleted and
    // every test in the workspace still pass, the runtime shape standing
    // correct while the stored column every later save binds stayed stale.
    let want_ovrd = expected_mat_ovrd(want);
    assert_eq!(
        got.mat_ovrd.as_deref(),
        want_ovrd.as_deref(),
        "the {what} MatOvrd column differs: Ferroan {:?}, the pin's writer {:?}",
        got.mat_ovrd,
        want_ovrd
    );
}

/// A text answer's bytes as text.
fn text_of(answer: &SceneAnswer) -> String {
    match answer {
        SceneAnswer::Value(SceneValue::Text(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("the call answered {other:?}, not text"),
    }
}

/// A list answer as the script's `llDumpList2String(list, "|")` would dump
/// it: every element a string, joined by the pipe.
fn joined(answer: &SceneAnswer) -> String {
    match answer {
        SceneAnswer::Value(SceneValue::List(items)) => items
            .iter()
            .map(|item| match item {
                ListValue::Text(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                other => panic!("the list carries {other:?}, not text"),
            })
            .collect::<Vec<_>>()
            .join("|"),
        other => panic!("the call answered {other:?}, not a list"),
    }
}

/// The root section: the prim's own materials and overrides, the by-name and
/// by-key sets, the ALL_SIDES spread, the face-specific clear and the three
/// override writes. Every state line is the pin's stored bytes.
#[test]
fn the_root_section_matches_the_phlox_recording() {
    let recording = gltf_recording();
    let section = recording.section("root");
    let uuid = Uuid::from_u128(GLTF_ROOT_UUID);
    assert_eq!(
        section.prims[0].uuid, uuid,
        "the root prim is not the recorded one"
    );
    let frame = gltf_frame(vec![gltf_part(
        uuid,
        1,
        section.mask("root"),
        vec![gltf_lsl_item(GLTF_ITEM_ROOT), gltf_material_item()],
        None,
    )]);
    let (says, notes) = start_gltf_script(&frame, uuid, GLTF_ITEM_ROOT, recording.root_script);
    assert_says("root", &recording.root_cases, &says, &section.says);
    assert_says("root sink", &recording.root_cases, &notes, &section.says);
    assert_materials(
        "root",
        section.sides,
        section.state("root"),
        &read_materials(&frame, uuid),
    );
}

/// The privacy section: the same script, the same state lines — the writes
/// never consult the permissions — and the one answer the owner mask changes:
/// the key the root section shows, the non-full-perm object hides behind
/// NULL_KEY (AssetKeyIfFullPerm, LSLSystemAPI.cs 7207).
#[test]
fn the_privacy_section_matches_the_phlox_recording() {
    let recording = gltf_recording();
    let section = recording.section("privacy");
    let uuid = Uuid::from_u128(GLTF_ROOT_UUID);
    let mask = section.mask("root");
    let full = ferroan_types::PERM_MODIFY | ferroan_types::PERM_COPY | ferroan_types::PERM_TRANSFER;
    assert!(mask & full != full, "the privacy mask is full: {mask:08x}");
    // The permissions gate the key read and nothing else: the privacy run's
    // recorded state is the root run's, line for line.
    assert_eq!(
        section.state("root"),
        recording.section("root").state("root"),
        "the privacy run's recorded state is not the root run's"
    );
    let frame = gltf_frame(vec![gltf_part(
        uuid,
        1,
        mask,
        vec![gltf_lsl_item(GLTF_ITEM_ROOT), gltf_material_item()],
        None,
    )]);
    let (says, notes) = start_gltf_script(&frame, uuid, GLTF_ITEM_ROOT, recording.root_script);
    assert_says("privacy", &recording.root_cases, &says, &section.says);
    assert_says("privacy sink", &recording.root_cases, &notes, &section.says);
    assert_materials(
        "privacy",
        section.sides,
        section.state("root"),
        &read_materials(&frame, uuid),
    );
}

/// The linkset section: the script in the root, the child's state read from
/// the parts the scene holds. The link-number writes, the unconditional link
/// constants and the absent link all answer through the recording; a write
/// that hit the wrong prim fails the child's or the root's state lines.
#[test]
fn the_linkset_section_matches_the_phlox_recording() {
    let recording = gltf_recording();
    let section = recording.section("linkset");
    let root_uuid = Uuid::from_u128(GLTF_ROOT_UUID);
    let child_uuid = Uuid::from_u128(GLTF_CHILD_UUID);
    assert_eq!(
        section.prims[0].uuid, root_uuid,
        "the root prim is not the recorded one"
    );
    assert_eq!(
        section.prims[1].uuid, child_uuid,
        "the child prim is not the recorded one"
    );
    let frame = gltf_frame(vec![
        gltf_part(
            root_uuid,
            1,
            section.mask("root"),
            vec![gltf_lsl_item(GLTF_ITEM_ROOT), gltf_material_item()],
            None,
        ),
        gltf_part(child_uuid, 2, section.mask("child"), Vec::new(), None),
    ]);
    let (says, notes) =
        start_gltf_script(&frame, root_uuid, GLTF_ITEM_ROOT, recording.linkset_script);
    assert_says("linkset", &recording.linkset_cases, &says, &section.says);
    assert_says(
        "linkset sink",
        &recording.linkset_cases,
        &notes,
        &section.says,
    );
    assert_materials(
        "linkset root",
        section.sides,
        section.state("root"),
        &read_materials(&frame, root_uuid),
    );
    assert_materials(
        "linkset child",
        section.sides,
        section.state("child"),
        &read_materials(&frame, child_uuid),
    );
}

/// The phlox section, case by case: the script the pinned engine cannot
/// compile, driven here as the frame's own scene calls in the script's order,
/// each answer assembled the way the script would say it. The recording's
/// seed lines build the starting state; its `error` lines are the pin's four
/// ShoutError texts, which nothing in Ferroan reproduces (the bridge has no
/// shout channel, docs/found/Q505.md) — the test asserts the recording
/// carries exactly those four and matches every channel-0 answer.
#[test]
fn the_phlox_section_matches_the_pin_through_scene_calls() {
    let recording = gltf_recording();
    let section = recording.section("phlox");
    let root_uuid = Uuid::from_u128(GLTF_ROOT_UUID);
    let child_uuid = Uuid::from_u128(GLTF_CHILD_UUID);
    assert_eq!(
        section.prims[0].uuid, root_uuid,
        "the root prim is not the recorded one"
    );
    assert_eq!(
        section.prims[1].uuid, child_uuid,
        "the child prim is not the recorded one"
    );
    let owner = SceneOwner::Part(root_uuid);

    // The seeds build the starting state: the root's parseable face-one
    // override, the child's unparseable face-zero one and its parsed-but-
    // not-a-map face-one one, exactly as the recording's seed lines carry
    // them.
    let root_seed = section.seed("root");
    let child_seed = section.seed("child");
    let root_materials = crate::payloads::RenderMaterials {
        overrides: Some(
            root_seed
                .overrides
                .as_ref()
                .expect("the root seed carries an override")
                .iter()
                .map(|(te, data)| crate::payloads::MaterialOverride {
                    te_index: *te,
                    data: String::from_utf8_lossy(data).into_owned(),
                })
                .collect(),
        ),
    };
    let child_materials = crate::payloads::RenderMaterials {
        overrides: Some(
            child_seed
                .overrides
                .as_ref()
                .expect("the child seed carries an override")
                .iter()
                .map(|(te, data)| crate::payloads::MaterialOverride {
                    te_index: *te,
                    data: String::from_utf8_lossy(data).into_owned(),
                })
                .collect(),
        ),
    };
    let frame = gltf_frame(vec![
        gltf_part(
            root_uuid,
            1,
            section.mask("root"),
            vec![gltf_material_item()],
            Some(root_materials),
        ),
        gltf_part(
            child_uuid,
            2,
            section.mask("child"),
            Vec::new(),
            Some(child_materials),
        ),
    ]);

    // The seeds are the state before the run.
    let empty_entries = GltfPartState {
        materials: true,
        entries: Vec::new(),
        overrides: root_seed.overrides.clone(),
    };
    assert_materials(
        "phlox seed root",
        section.sides,
        &empty_entries,
        &read_materials(&frame, root_uuid),
    );
    let child_empty = GltfPartState {
        materials: true,
        entries: Vec::new(),
        overrides: child_seed.overrides.clone(),
    };
    assert_materials(
        "phlox seed child",
        section.sides,
        &child_empty,
        &read_materials(&frame, child_uuid),
    );

    // The twenty cases, in the script's order. Each answer is assembled the
    // way the script says it: the dumped list, the cast integer, the verbatim
    // string, the read-back text.
    let mut answers: Vec<String> = vec![
        // glgoseed: the child's unparseable seed override, face five.
        joined(&call(
            &frame,
            SceneCall {
                func: SCENE_GET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![2, 0],
                    ..SceneArgs::default()
                },
            },
        )),
        // glgobreak: LINK_SET over ALL_SIDES reads the root's seeded face one
        // and breaks — the child's seed is never reached.
        joined(&call(
            &frame,
            SceneCall {
                func: SCENE_GET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![-1, -1],
                    ..SceneArgs::default()
                },
            },
        )),
        // glgone: the child's face five carries no override.
        joined(&call(
            &frame,
            SceneCall {
                func: SCENE_GET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![2, 5],
                    ..SceneArgs::default()
                },
            },
        )),
        // glgononmap: the child's face-one seed parses to a list, not a map —
        // the pin's `is OSDMap` test fails without a catch (LSLSystemAPI.cs
        // 22376), so the entry adds nothing and the answer is the empty dump.
        // A port answering `raw` for a parsed non-map would say the text here.
        joined(&call(
            &frame,
            SceneCall {
                func: SCENE_GET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![2, 1],
                    ..SceneArgs::default()
                },
            },
        )),
    ];

    // renderall: llRenderMaterial over every face, proved by the root's own
    // reads — the six names, the READALL text.
    let write = call(
        &frame,
        SceneCall {
            func: SCENE_RENDER_MATERIAL,
            owner,
            args: SceneArgs {
                texts: vec![GLTF_MAT_NAME.as_bytes().to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert!(
        matches!(write, SceneAnswer::Value(SceneValue::Void)),
        "llRenderMaterial answered {write:?}"
    );
    let mut readall = String::new();
    for face in 0..section.sides {
        readall.push(' ');
        readall.push_str(&text_of(&call(
            &frame,
            SceneCall {
                func: SCENE_GET_RENDER_MATERIAL,
                owner,
                args: SceneArgs {
                    ints: vec![face],
                    ..SceneArgs::default()
                },
            },
        )));
    }
    answers.push(readall);

    // glgonull: the root's overrides list is null now — renderall's material
    // write took its seeded face-one override with it, and the pin's Put
    // nulls the list when its last entry leaves (GltfMaterialOverride.cs
    // 375) — so the LINK_SET read passes the root and answers the child's
    // unparseable seed. A read that stopped at the first part regardless of
    // its list would answer the empty list here.
    answers.push(joined(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![-1, -1],
                ..SceneArgs::default()
            },
        },
    )));

    // ovrset: the full-parameter write — every override key at once, the
    // metallic factor the round-to-even midpoint. Phlox answers 1. The
    // parameter keys are the literals the engine's own builtins.txt declares
    // (OVERRIDE_GLTF_BASE_COLOR_FACTOR 1, EMISSIVE 8, METALLIC 6, ROUGHNESS
    // 7, BASE_ALPHA_MODE 3, BASE_ALPHA_MASK 4, BASE_DOUBLE_SIDED 5, lines
    // 1016-1023), not the constants beside the handler: a write replayed
    // with the handler's own constants would match even a wrong constant
    // there, while the script's engine resolves its OVERRIDE_GLTF_* names
    // to these literals.
    let full = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                lists: vec![vec![
                    ListValue::Int(1),
                    ListValue::Vector([0.5, 0.25, 0.75]),
                    ListValue::Int(8),
                    ListValue::Vector([0.125, 0.25, 0.5]),
                    ListValue::Int(6),
                    ListValue::Float(0.0625),
                    ListValue::Int(7),
                    ListValue::Float(0.75),
                    ListValue::Int(3),
                    ListValue::Int(2),
                    ListValue::Int(4),
                    ListValue::Float(0.5),
                    ListValue::Int(5),
                    ListValue::Int(1),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        full,
        SceneAnswer::Value(SceneValue::Int(1)),
        "the full override write did not answer 1"
    );
    answers.push("1".to_owned());

    // ovrface: a face past the last changes nothing, and answers 0.
    let bad_face = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 99],
                lists: vec![vec![
                    ListValue::Int(1),
                    ListValue::Vector([0.5, 0.25, 0.75]),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        bad_face,
        SceneAnswer::Value(SceneValue::Int(0)),
        "the out-of-face override write did not answer 0"
    );
    answers.push("0".to_owned());

    // ovrempty: an empty parameter list edits nothing, and answers 0.
    let empty = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                lists: vec![Vec::new()],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        empty,
        SceneAnswer::Value(SceneValue::Int(0)),
        "the empty override write did not answer 0"
    );
    answers.push("0".to_owned());

    // ovrclamp: the value readers clamp — metallic 4.0 and roughness -1.0
    // land at r1 and r0, the base colour's 5.0 and -2.0 at r1 and r0
    // (GltfUnit and GltfColor's Math.Clamp, LSLSystemAPI.cs 20082 and
    // 20098), where a dropped clamp stores the raw numbers. Answers 1.
    let clamp = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 2],
                lists: vec![vec![
                    ListValue::Int(6),
                    ListValue::Float(4.0),
                    ListValue::Int(7),
                    ListValue::Float(-1.0),
                    ListValue::Int(1),
                    ListValue::Vector([5.0, -2.0, 0.5]),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        clamp,
        SceneAnswer::Value(SceneValue::Int(1)),
        "the clamped override write did not answer 1"
    );
    answers.push("1".to_owned());

    // ovrbadtype: a wrong-typed value — the pin's `when` guard fails, it
    // shouts and answers 0 before any write, so the valid pair ahead of it
    // stores nothing either and the face keeps ovrclamp's data.
    let badtype = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 2],
                lists: vec![vec![
                    ListValue::Int(6),
                    ListValue::Float(0.5),
                    ListValue::Int(6),
                    ListValue::Text(b"x".to_vec()),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        badtype,
        SceneAnswer::Value(SceneValue::Int(0)),
        "the wrong-typed override write did not answer 0"
    );
    answers.push("0".to_owned());

    // ovrbadmode: an alpha mode past MASK — GltfAlphaMode's range test
    // (LSLSystemAPI.cs 20114) fails the guard, the pin shouts and answers
    // 0, and face three — which carries no override — stays without one.
    let badmode = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 3],
                lists: vec![vec![ListValue::Int(3), ListValue::Int(7)]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        badmode,
        SceneAnswer::Value(SceneValue::Int(0)),
        "the out-of-range alpha mode write did not answer 0"
    );
    answers.push("0".to_owned());

    // gmostored: the face-zero data verbatim, the write's own bytes.
    answers.push(text_of(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_MATERIAL_OVERRIDE,
            owner,
            args: SceneArgs {
                ints: vec![0],
                lists: vec![Vec::new()],
                ..SceneArgs::default()
            },
        },
    )));

    // gmonone: face one's override was cleared by the material write; the
    // answer is the empty string.
    answers.push(text_of(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_MATERIAL_OVERRIDE,
            owner,
            args: SceneArgs {
                ints: vec![1],
                lists: vec![Vec::new()],
                ..SceneArgs::default()
            },
        },
    )));

    // gmoalias: face 256. The pin casts the face to a byte where it compares
    // it (LSLSystemAPI.cs 21394), so 256 aliases onto face zero's entry and
    // answers its data; a widened compare would answer the empty string here.
    answers.push(text_of(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_MATERIAL_OVERRIDE,
            owner,
            args: SceneArgs {
                ints: vec![256],
                lists: vec![Vec::new()],
                ..SceneArgs::default()
            },
        },
    )));

    // gmoall: ALL_SIDES. The pin short-circuits on it before the byte cast
    // (LSLSystemAPI.cs 21394), so the read answers face zero's entry — the
    // data `gmostored` answers — where a port without the short-circuit
    // casts -1 to 255 and answers the empty string.
    answers.push(text_of(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_MATERIAL_OVERRIDE,
            owner,
            args: SceneArgs {
                ints: vec![-1],
                lists: vec![Vec::new()],
                ..SceneArgs::default()
            },
        },
    )));

    // glgoparsed: the face-zero data parsed into readable keys and values.
    answers.push(joined(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                ..SceneArgs::default()
            },
        },
    )));

    // glgoalias: the same cast on the list read (LSLSystemAPI.cs 22368) —
    // face 256 aliases onto face zero's entry and answers its parsed data.
    answers.push(joined(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 256],
                ..SceneArgs::default()
            },
        },
    )));

    // unres: a material that resolves to nothing writes nothing — the pin
    // shouts and sets nothing; Ferroan answers void and the face keeps the
    // material the renderall write gave it.
    let unres = call(
        &frame,
        SceneCall {
            func: SCENE_SET_RENDER_MATERIAL,
            owner,
            args: SceneArgs {
                texts: vec![b"no-such-material".to_vec()],
                ints: vec![0],
                ..SceneArgs::default()
            },
        },
    );
    assert!(
        matches!(unres, SceneAnswer::Value(SceneValue::Void)),
        "the unresolvable material write answered {unres:?}"
    );
    answers.push(text_of(&call(
        &frame,
        SceneCall {
            func: SCENE_GET_RENDER_MATERIAL,
            owner,
            args: SceneArgs {
                ints: vec![0],
                ..SceneArgs::default()
            },
        },
    )));

    // badparam: the first parameter is not a constant — the pin shouts and
    // answers 0 without a write.
    let bad = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                lists: vec![vec![
                    ListValue::Text(b"not-an-int".to_vec()),
                    ListValue::Vector([1.0, 2.0, 3.0]),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        bad,
        SceneAnswer::Value(SceneValue::Int(0)),
        "the bad-parameter override write did not answer 0"
    );
    answers.push("0".to_owned());

    // ovrkeyclear: the key-typed unset — `(key)""` is the empty string in the
    // pin's lists (Phlox holds keys as strings, llGetListEntryType
    // 16126-16129), so GltfUnset (LSLSystemAPI.cs 20050) takes it as the
    // clear. Face zero's base colour — ovrset's <0.5, 0.25, 0.75> — is nulled
    // and the write answers 1: the edit seeds from the stored data, so the
    // surviving alpha keeps the entry and ToData writes the codec's default
    // colour over it, the recorded data coming back {'bc':[r1,r1,r1,r1],…}
    // with the other fields. A reader that took only ListValue::Text as the
    // unset would answer 0 here and keep the stored colour, failing this
    // answer and the final state below.
    let keyclear = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                lists: vec![vec![ListValue::Int(1), ListValue::Key(vec![])]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        keyclear,
        SceneAnswer::Value(SceneValue::Int(1)),
        "the key-typed unset override write did not answer 1"
    );
    answers.push("1".to_owned());

    // Every assembled answer against the recording's say, named by its case.
    assert_eq!(
        answers.len(),
        section.says.len(),
        "the plan answered {} cases, the pin recorded {}",
        answers.len(),
        section.says.len()
    );
    for (((name, _expr), answer), want) in recording
        .phlox_cases
        .iter()
        .zip(&answers)
        .zip(&section.says)
    {
        let expected = format!("{name} {answer}");
        assert_eq!(
            expected.as_bytes(),
            want.as_slice(),
            "case {name}: Ferroan says {:?}, the pin recorded {:?}",
            expected,
            String::from_utf8_lossy(want)
        );
    }

    // The final state of both parts: the root's entries and its one stored
    // override, the child's untouched seed.
    assert_materials(
        "phlox root",
        section.sides,
        section.state("root"),
        &read_materials(&frame, root_uuid),
    );
    assert_materials(
        "phlox child",
        section.sides,
        section.state("child"),
        &read_materials(&frame, child_uuid),
    );
}

/// The recording's last case through the script's own call — the encoding the
/// phlox replay assumes is proven here on the production path. The replay
/// drives `ovrkeyclear` as a hand-built `SceneCall` carrying
/// `ListValue::Key(vec![])`, which assumes that is what the shim's list walk
/// encodes for a script's `(key)""`; this run is the LSL script itself,
/// compiled by the LSL compiler and run on the region-start entry the
/// production path uses, its `llSetLinkGLTFOverrides` calls crossing the real
/// walk and the real bridge into the frame's handlers.
///
/// The state the run starts from is the recording's own prefix, driven as the
/// phlox replay drives it: renderall's material write (every face carries a
/// material before an override edit stores, and the write takes the seed's
/// face-one override with it), ovrset's full-parameter write on face zero and
/// ovrclamp's clamped write on face two — the three cases that carry state
/// into the recording's last case. Every case between them is a read or a
/// write the pin refused, and the recording's final state lines show they
/// stored nothing: face zero enters the last case with ovrset's data and face
/// two with ovrclamp's.
///
/// The script then makes the three calls the key encoding decides, in this
/// order:
///
/// - `(key)NULL_KEY` on face two's metallic factor is the pin's wrong type —
///   a non-empty key is the non-empty string `GltfVector`'s type test fails
///   (LSLSystemAPI.cs 20078-20081, the arm `ovrbadtype` records for `"x"`) —
///   and answers 0 without a write. It is the compressed-key probe: the walk
///   renders a compressed key as its canonical UUID text, because `strlen` on
///   the 16 binary bytes would truncate a nil or leading-zero key to the
///   empty text `(key)""` is and the readers' empty-key test would take it
///   for the clear. A walk regressed to `strlen` clears face two's `mf` here,
///   and the state compare below fails on the recording's `{'mf':r1,…}`.
/// - `(key)"abc"` on face two's roughness factor is the uncompressed
///   non-empty key — the key's own string, which fails the same type test —
///   and likewise answers 0 without a write. Together the two probes kill a
///   reader that took any key as the unset.
/// - `(key)""` on face zero's base colour is the recording's case: the empty
///   key is the pin's unset (`GltfUnset`, the empty string in Phlox's
///   string-held lists), the write clears `bc` and answers 1. The engine
///   declares the function void, so the script cannot say the answer; the
///   phlox replay's hand-driven step pins it (`ovrkeyclear 1`, and the
///   mutation that reverts the readers' Key arm turns that replay red). The
///   edit seeds from the stored data, so the surviving alpha keeps the entry
///   and `ToData` writes the codec's default colour over it —
///   `{'bc':[r1,r1,r1,r1],…}` with the other fields, the recording's own
///   root-override line.
///
/// The final state is the recording's root state byte for byte — the entries,
/// both overrides and the `MatOvrd` column the sync left — so a call that
/// wrote what it should not, or failed to write what it should, fails the
/// compare. The script's one say is the marker below; the recording's say
/// for the case carries the answer, which the void declaration keeps out of
/// the script's reach.
#[test]
fn the_scripts_own_key_calls_leave_the_pins_recorded_state() {
    let recording = gltf_recording();
    let section = recording.section("phlox");
    let root_uuid = Uuid::from_u128(GLTF_ROOT_UUID);
    assert_eq!(
        section.prims[0].uuid, root_uuid,
        "the root prim is not the recorded one"
    );
    let owner = SceneOwner::Part(root_uuid);

    // The seed builds the starting state exactly as the recording's seed
    // lines carry it (the phlox replay's own construction).
    let root_seed = section.seed("root");
    let root_materials = crate::payloads::RenderMaterials {
        overrides: Some(
            root_seed
                .overrides
                .as_ref()
                .expect("the root seed carries an override")
                .iter()
                .map(|(te, data)| crate::payloads::MaterialOverride {
                    te_index: *te,
                    data: String::from_utf8_lossy(data).into_owned(),
                })
                .collect(),
        ),
    };
    let frame = gltf_frame(vec![gltf_part(
        root_uuid,
        1,
        section.mask("root"),
        vec![gltf_lsl_item(GLTF_ITEM_ROOT), gltf_material_item()],
        Some(root_materials),
    )]);

    // The state-carrying prefix, the phlox replay's own calls.
    let materials_write = call(
        &frame,
        SceneCall {
            func: SCENE_RENDER_MATERIAL,
            owner,
            args: SceneArgs {
                texts: vec![GLTF_MAT_NAME.as_bytes().to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert!(
        matches!(materials_write, SceneAnswer::Value(SceneValue::Void)),
        "renderall answered {materials_write:?}"
    );
    let full = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 0],
                lists: vec![vec![
                    ListValue::Int(1),
                    ListValue::Vector([0.5, 0.25, 0.75]),
                    ListValue::Int(8),
                    ListValue::Vector([0.125, 0.25, 0.5]),
                    ListValue::Int(6),
                    ListValue::Float(0.0625),
                    ListValue::Int(7),
                    ListValue::Float(0.75),
                    ListValue::Int(3),
                    ListValue::Int(2),
                    ListValue::Int(4),
                    ListValue::Float(0.5),
                    ListValue::Int(5),
                    ListValue::Int(1),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        full,
        SceneAnswer::Value(SceneValue::Int(1)),
        "the full override write did not answer 1"
    );
    let clamp = call(
        &frame,
        SceneCall {
            func: SCENE_SET_LINK_GLTF_OVERRIDES,
            owner,
            args: SceneArgs {
                ints: vec![1, 2],
                lists: vec![vec![
                    ListValue::Int(6),
                    ListValue::Float(4.0),
                    ListValue::Int(7),
                    ListValue::Float(-1.0),
                    ListValue::Int(1),
                    ListValue::Vector([5.0, -2.0, 0.5]),
                ]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        clamp,
        SceneAnswer::Value(SceneValue::Int(1)),
        "the clamped override write did not answer 1"
    );

    // The recording's last case and its two wrong-type companions, as the
    // script's own calls. The cast style is the recording script's: a cast
    // wraps a parenthesized expression.
    let source = "default\n\
        {\n\
        \x20   state_entry()\n\
        \x20   {\n\
        \x20       llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_METALLIC_FACTOR, (key)NULL_KEY]);\n\
        \x20       llSetLinkGLTFOverrides(LINK_ROOT, 2, [OVERRIDE_GLTF_ROUGHNESS_FACTOR, (key)\"abc\"]);\n\
        \x20       llSetLinkGLTFOverrides(LINK_ROOT, 0, [OVERRIDE_GLTF_BASE_COLOR_FACTOR, (key)\"\"]);\n\
        \x20       llSay(0, \"ovrkeyclear\");\n\
        \x20   }\n\
        }\n";
    let (says, _notes) = start_gltf_script(&frame, root_uuid, GLTF_ITEM_ROOT, source);
    assert_eq!(
        says.len(),
        1,
        "the script said {} lines, the run carries one say: {:?}",
        says.len(),
        says
    );
    assert_eq!(says[0].channel, 0, "the marker did not say on channel 0");
    assert_eq!(
        &says[0].message, b"ovrkeyclear",
        "the script did not run its own calls to the marker"
    );

    // The final state: the recording's own root state — face zero's data with
    // the codec's default colour over the surviving alpha, face two's clamp
    // untouched by both probes, all six materials, and the column the sync
    // left. A probe that wrote, or a clear that failed, fails here.
    assert_materials(
        "phlox root via the script's own calls",
        section.sides,
        section.state("root"),
        &read_materials(&frame, root_uuid),
    );
}

/// The pin's null-host rule (D181) that no recording can carry: a scene call
/// whose part is gone — the owner names no live part, in either owner shape —
/// answers what the pin's null host answers: the reads the empty or zero
/// value (NULL_KEY, 0, the empty string, the empty list) and the writes
/// nothing, and the live part's own state stays untouched.
#[test]
fn a_gone_part_answers_the_pins_null_host() {
    let live = Uuid::from_u128(GLTF_ROOT_UUID);
    let gone = Uuid::from_u128(GLTF_CHILD_UUID);
    let frame = gltf_frame(vec![gltf_part(live, 1, 0, Vec::new(), None)]);
    let nil_key = SceneValue::Text(Uuid::nil().to_string().into_bytes());

    // The reads on a UUID no part carries, and on a local id no live part
    // carries: the same answers through both owner shapes.
    for owner in [SceneOwner::Part(gone), SceneOwner::Local(4242)] {
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_GET_RENDER_MATERIAL,
                owner,
                args: SceneArgs {
                    ints: vec![0],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(nil_key.clone()),
            "the gone part's material read is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_IS_LINK_GLTF_MATERIAL,
                owner,
                args: SceneArgs {
                    ints: vec![0, 0],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Int(0)),
            "the gone part's is-link read is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_GET_MATERIAL_OVERRIDE,
                owner,
                args: SceneArgs {
                    ints: vec![0],
                    lists: vec![Vec::new()],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Text(Vec::new())),
            "the gone part's override read is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_GET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![-1, -1],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::List(Vec::new())),
            "the gone part's override-list read is not the pin's null host"
        );

        // The writes on the gone owner: the null host's no-answer, and the
        // live part's own state untouched — nothing was applied anywhere.
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_SET_RENDER_MATERIAL,
                owner,
                args: SceneArgs {
                    texts: vec![b"Q505Mat".to_vec()],
                    ints: vec![0],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Void),
            "the gone part's material write is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_RENDER_MATERIAL,
                owner,
                args: SceneArgs {
                    texts: vec![b"Q505Mat".to_vec()],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Void),
            "the gone part's render-material write is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_SET_LINK_RENDER_MATERIAL,
                owner,
                args: SceneArgs {
                    ints: vec![0, 0],
                    texts: vec![b"Q505Mat".to_vec()],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Void),
            "the gone part's link material write is not the pin's null host"
        );
        let answer = call(
            &frame,
            SceneCall {
                func: SCENE_SET_LINK_GLTF_OVERRIDES,
                owner,
                args: SceneArgs {
                    ints: vec![-4, 0],
                    lists: vec![vec![ListValue::Int(1)]],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Int(0)),
            "the gone part's override write is not the pin's null host"
        );
    }
    let state = read_materials(&frame, live);
    assert!(
        !state.materials,
        "the gone part's writes touched the live part"
    );
    assert!(
        state.entries.is_empty(),
        "the gone part's writes touched the live part"
    );
    assert!(
        state.overrides.is_none(),
        "the gone part's writes touched the live part"
    );
}

/// The delivery half of a material write (D39): the frame offers the viewers
/// with its next feed, and the material word carries `FULL_UPDATE |
/// MATERIAL_OVR`, the two bits `classify` reads (`terse.rs` 1081-1090). The
/// recording cannot carry it — the pin's viewers see the change through its
/// own schedule, and the live bot check is pending — so the test drives the
/// write on the frame's own channel with a viewer attached and reads the
/// feed's queue: the write must offer the part exactly once, with both bits.
#[test]
fn a_material_write_offers_the_viewers_the_material_word() {
    let live = Uuid::from_u128(GLTF_ROOT_UUID);
    let frame = gltf_frame(vec![gltf_part(
        live,
        1,
        0,
        vec![gltf_material_item()],
        None,
    )]);
    let feed = material_viewer(&frame, Uuid::from_u128(GLTF_AGENT));
    // Whatever the arrival queued drains first, so the write's word is the
    // only update the feed holds afterwards.
    while feed.take_update().is_some() {}
    // The write through the bridge's own channel: every face takes the named
    // material, and the handler offers the viewers when anything changed.
    let answer = call(
        &frame,
        SceneCall {
            func: SCENE_RENDER_MATERIAL,
            owner: SceneOwner::Part(live),
            args: SceneArgs {
                texts: vec![GLTF_MAT_NAME.as_bytes().to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert!(matches!(answer, SceneAnswer::Value(SceneValue::Void)));
    let Some(ViewerUpdate::Full { queued, part, .. }) = feed.take_update() else {
        panic!("the write offered no update to the viewer");
    };
    assert_eq!(part.uuid, live, "the write offered another part");
    assert_eq!(
        queued.flags,
        FULL_UPDATE | MATERIAL_OVR,
        "the write's word is not the material word"
    );
    assert!(
        !feed.has_updates(),
        "the write offered the viewer more than the one word"
    );
}

/// The viewer the delivery test attaches: the health tests' rooted shape —
/// attach, handshake, login and reuse — so the presence is a logged-in
/// viewer and the frame's viewer order carries it.
fn material_viewer(frame: &TerrainFrame, agent: Uuid) -> Arc<ViewerFeed> {
    let feed = frame.new_feed();
    let seeds = Arc::new(AtomicBool::new(false));
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::clone(&seeds),
        circuit_open: Arc::new(AtomicBool::new(true)),
        look: look_of(&agent.as_u128().to_string()),
        teleport_flags: 1 << 7,
        rights: DeleteRights::default(),
        viewer_god: false,
    };
    frame
        .attach(agent, link)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the attach answered");
    seeds.store(true, Ordering::Release);
    frame
        .handshake_reply(agent, 0x7)
        .expect("the handshake answered");
    login(frame, agent, pose_at([128.0, 128.0, 25.0]));
    reuse(frame, agent);
    wait_frames(frame, 2);
    feed
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("the hex is hex"))
        .collect()
}

fn gltf_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
