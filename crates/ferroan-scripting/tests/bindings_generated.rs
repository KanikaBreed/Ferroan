// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The generated host-binding tables of Q432b and the scene-call tables of
//! Q432c against the sources they are generated from.
//!
//! `build.rs` scans `src/bindings/` and writes five files under `OUT_DIR`:
//! the C++ include the shim compiles (the pure and scene id enums, the
//! binding fragments, `register_pure` and `register_scene`), the Rust
//! `PURE_*` constants, the Rust dispatch `ferroan_pure_call` includes, the
//! scene `SCENE_*` constants the frame's handler reads from `scene_ids`, and
//! the scene dispatch `ferroan_scene_call` includes. This test re-runs the
//! one scan and the one generator — the same `bindings_gen.rs` the build
//! script includes — over the same directory and holds every artifact byte
//! for byte against what is on disk, so a binding file edited without a
//! regeneration, a stale `OUT_DIR` and a nondeterministic generator all fail
//! here. The parsers' refusals are checked on synthetic markers: a repeated
//! id, a repeated name, a trampoline defined twice, a name registered twice
//! on one table, an argument list past `FerroanPureArgs` or
//! `FerroanSceneArgs`, a scene marker carrying `rust`, a scene value that is
//! neither read nor write, and the malformed fields.
//!
//! What this test does not prove is that the generated code is correct C++
//! or Rust: the conformance suite and the script-oracle recordings run every
//! binding through a real script, and those are the pass rule for the
//! behaviour. This test holds the artifacts to the sources.
//!
//! Three of its tests tie the generated registration to the shim that calls
//! it, because a table mismatch registers nothing and fails nowhere: the
//! `register_pure` call sites against the pure markers' `tables`, per call
//! site and against the three environments the shim makes; the
//! `register_scene` call sites against the scene markers' `tables` the same
//! way, and against the environments installing the pure bindings; and the
//! hand-written `register_iw` against the markers that belong on the `iw`
//! table.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod bindings_gen {
    include!("../bindings_gen.rs");
}

use bindings_gen::{
    Arg, BindingFile, Marker, MarkerKind, ResultKind, SceneArg, SceneMark, SceneResult,
};
use std::collections::BTreeSet;
use std::path::Path;

// A valid pure marker with the fields a test varies.
fn marker(
    id: i64,
    name: &str,
    rust: &str,
    args: &str,
    result: ResultKind,
    lsl: &str,
    cfn: &str,
) -> Marker {
    Marker {
        line: 1,
        id,
        name: name.to_string(),
        kind: MarkerKind::Pure {
            rust: rust.to_string(),
            args: args
                .chars()
                .map(|c| match c {
                    's' => Arg::Str,
                    _ => Arg::Int,
                })
                .collect(),
            result,
        },
        lsl: lsl.to_string(),
        cfn: cfn.to_string(),
        tables: vec!["ll".to_string()],
    }
}

// A valid scene marker with the fields a test varies.
fn scene_marker(
    id: i64,
    name: &str,
    mark: SceneMark,
    args: Vec<SceneArg>,
    result: SceneResult,
    lsl: &str,
    cfn: &str,
) -> Marker {
    Marker {
        line: 1,
        id,
        name: name.to_string(),
        kind: MarkerKind::Scene { mark, args, result },
        lsl: lsl.to_string(),
        cfn: cfn.to_string(),
        tables: vec!["ll".to_string()],
    }
}

fn file(name: &str, markers: Vec<Marker>) -> BindingFile {
    BindingFile {
        file: name.to_string(),
        markers,
    }
}

#[test]
fn the_generated_artifacts_match_the_binding_files() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("bindings");
    let out = Path::new(env!("OUT_DIR"));
    let files = bindings_gen::scan_dir(&dir).expect("the shipped bindings scan cleanly");
    assert!(
        files.len() >= 2,
        "the bindings directory holds only {} files",
        files.len()
    );
    let generated = [
        ("ferroan_bindings.inc", bindings_gen::generate_inc(&files)),
        ("ferroan_pure_ids.rs", bindings_gen::generate_ids(&files)),
        (
            "ferroan_pure_dispatch.rs",
            bindings_gen::generate_dispatch(&files),
        ),
        (
            "ferroan_scene_ids.rs",
            bindings_gen::generate_scene_ids(&files),
        ),
        (
            "ferroan_scene_dispatch.rs",
            bindings_gen::generate_scene_dispatch(&files),
        ),
    ];
    for (name, text) in generated {
        let path = out.join(name);
        let on_disk = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
        assert_eq!(
            text, on_disk,
            "{name} under OUT_DIR is not what the scan of src/bindings generates; \
             the build script writes it, so a mismatch means a stale artifact"
        );
    }
}

#[test]
fn the_parser_reads_a_shipped_marker() {
    let line = "// ferroan-binding id=5 name=INSERT_STRING rust=insert_string args=sis result=str lsl=InsertString cfn=ll_insert_string tables=ll";
    let parsed = bindings_gen::parse_marker_line(line, 21).expect("the shipped form parses");
    assert_eq!(parsed.line, 21);
    assert_eq!(parsed.id, 5);
    assert_eq!(parsed.name, "INSERT_STRING");
    assert_eq!(
        parsed.kind,
        MarkerKind::Pure {
            rust: "insert_string".to_string(),
            args: vec![Arg::Str, Arg::Int, Arg::Str],
            result: ResultKind::Str,
        }
    );
    assert_eq!(parsed.lsl, "InsertString");
    assert_eq!(parsed.cfn, "ll_insert_string");
    assert_eq!(parsed.tables, vec!["ll".to_string()]);
}

#[test]
fn the_parser_reads_a_shipped_scene_marker() {
    // The two shipped scene markers, as they stand in src/bindings.
    let get = bindings_gen::parse_marker_line(
        "// ferroan-binding id=43200 name=GET_SCALE args= result=vector lsl=GetScale cfn=ll_get_scale tables=ll scene=read",
        1,
    )
    .expect("the shipped scene form parses");
    assert_eq!(
        get.kind,
        MarkerKind::Scene {
            mark: SceneMark::Read,
            args: Vec::new(),
            result: SceneResult::Vector,
        }
    );
    let set = bindings_gen::parse_marker_line(
        "// ferroan-binding id=43201 name=SET_SCALE args=v result=void lsl=SetScale cfn=ll_set_scale tables=ll scene=write",
        1,
    )
    .expect("the shipped scene form parses");
    assert_eq!(
        set.kind,
        MarkerKind::Scene {
            mark: SceneMark::Write,
            args: vec![SceneArg::Vector],
            result: SceneResult::Void,
        }
    );
    // The argument alphabet, one of each letter, in the order the grammar
    // names it: the counts tuple the generated arm checks reads them in the
    // text, integer, float, vector, rotation, list order, not the signature's.
    let all = bindings_gen::parse_marker_line(
        "// ferroan-binding id=43210 name=ALL args=sikfvrl result=list lsl=All cfn=ll_all tables=ll scene=read",
        1,
    )
    .expect("one of each argument letter parses");
    assert_eq!(
        all.kind,
        MarkerKind::Scene {
            mark: SceneMark::Read,
            args: vec![
                SceneArg::Text,
                SceneArg::Int,
                SceneArg::Key,
                SceneArg::Float,
                SceneArg::Vector,
                SceneArg::Rotation,
                SceneArg::List,
            ],
            result: SceneResult::List,
        }
    );
}

#[test]
fn the_parser_refuses_a_malformed_marker() {
    // Every line below is a marker the build must not accept.
    let bad = [
        "no marker prefix here",
        "// ferroan-binding id=0 name=X rust=f args=s result=int lsl=L cfn=c tables=ll extra=1",
        "// ferroan-binding id=0 name=X rust=f args=s result=int lsl=L cfn=c",
        "// ferroan-binding id id=0 name=X rust=f args=s result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 id=1 name=X rust=f args=s result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=-1 name=X rust=f args=s result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=99999999999999 name=X rust=f args=s result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=x rust=f args=s result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=X rust=Function args=s result=int lsl=L cfn=c tables=ll",
        // Five strings, one past the bound Q344 raised to four for
        // `llVerifyRSA`; four strings is a valid argument list now.
        "// ferroan-binding id=0 name=X rust=f args=sssss result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=X rust=f args=ssiii result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=X rust=f args=x result=int lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=X rust=f args=s result=string lsl=L cfn=c tables=ll",
        "// ferroan-binding id=0 name=X rust=f args=s result=int lsl=L cfn=c tables=",
        "// ferroan-binding id=0 name=X rust=f args=s result=int lsl=L cfn=c tables=ll,ll",
        "// ferroan-binding id=0 name=X rust=f args=s result=int lsl=L cfn=ll-string tables=ll",
    ];
    for line in bad {
        assert!(
            bindings_gen::parse_marker_line(line, 1).is_err(),
            "the parser accepted a malformed marker: {line}"
        );
    }
}

#[test]
fn the_parser_refuses_a_malformed_scene_marker() {
    // Every line below is a scene marker the build must not accept: the
    // scene grammar's own refusals, on top of the malformed-marker refusals
    // above, which the scene branch shares.
    let bad = [
        // A scene marker carrying `rust`: a scene call has no Rust body.
        "// ferroan-binding id=43200 name=X rust=f args= result=void lsl=L cfn=c tables=ll scene=read",
        // A scene value that is neither read nor write.
        "// ferroan-binding id=43200 name=X args= result=void lsl=L cfn=c tables=ll scene=sideways",
        // A scene marker lacking `scene`'s companions.
        "// ferroan-binding id=43200 name=X lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args= lsl=L cfn=c tables=ll scene=read",
        // A pure result word on a scene marker.
        "// ferroan-binding id=43200 name=X args= result=str lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args= result=outcome lsl=L cfn=c tables=ll scene=read",
        // An argument letter outside the scene alphabet.
        "// ferroan-binding id=43200 name=X args=q result=void lsl=L cfn=c tables=ll scene=read",
        // Argument counts past FerroanSceneArgs: five vectors, five
        // integers, three floats, five texts (`s` and `k` between them),
        // three rotations, three lists.
        "// ferroan-binding id=43200 name=X args=vvvvv result=void lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args=iiiii result=void lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args=fff result=void lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args=skksk result=void lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args=rrr result=void lsl=L cfn=c tables=ll scene=read",
        "// ferroan-binding id=43200 name=X args=lll result=void lsl=L cfn=c tables=ll scene=read",
    ];
    for line in bad {
        assert!(
            bindings_gen::parse_marker_line(line, 1).is_err(),
            "the parser accepted a malformed scene marker: {line}"
        );
    }
}

#[test]
fn the_parser_reads_a_scene_marker_at_its_bounds() {
    // The bounds the grammar allows, each at its limit: the parser accepts
    // them, and the generated arm's counts tuple is what refuses a call that
    // arrives with a different shape. One over each limit is refused above.
    let at_bounds = [
        "",         // no arguments
        "s",        // one text
        "k",        // one key
        "sk",       // text and key share the text budget
        "ssss",     // four texts
        "skks",     // four text and key between them
        "iiii",     // four integers
        "ff",       // two floats
        "vv",       // two vectors
        "rr",       // two rotations
        "ll",       // two lists
        "ffvvrrll", // two of each of the rest
    ];
    for args in at_bounds {
        let line = format!(
            "// ferroan-binding id=43200 name=X args={args} result=void lsl=L cfn=c tables=ll scene=read"
        );
        assert!(
            bindings_gen::parse_marker_line(&line, 1).is_ok(),
            "the parser refused a scene marker at its bound: {line}"
        );
    }
}

#[test]
fn validate_refuses_repeats_and_double_definitions() {
    // A repeated id: two files, one id.
    let repeated_id = vec![
        file(
            "a.cpp",
            vec![marker(0, "A", "fa", "s", ResultKind::Int, "LA", "ca")],
        ),
        file(
            "b.cpp",
            vec![marker(0, "B", "fb", "s", ResultKind::Str, "LB", "cb")],
        ),
    ];
    let error = bindings_gen::validate(&repeated_id).expect_err("a repeated id is refused");
    assert!(error.contains("id 0 is already taken"), "{error}");

    // A repeated symbolic name: it would name two enumerators.
    let repeated_name = vec![
        file(
            "a.cpp",
            vec![marker(0, "SAME", "fa", "s", ResultKind::Int, "LA", "ca")],
        ),
        file(
            "b.cpp",
            vec![marker(1, "SAME", "fb", "s", ResultKind::Str, "LB", "cb")],
        ),
    ];
    let error = bindings_gen::validate(&repeated_name).expect_err("a repeated name is refused");
    assert!(error.contains("the name SAME is already taken"), "{error}");

    // One trampoline defined in two files: the translation unit would
    // define the C function twice.
    let double_cfn = vec![
        file(
            "a.cpp",
            vec![marker(0, "A", "fa", "s", ResultKind::Int, "LA", "shared")],
        ),
        file(
            "b.cpp",
            vec![marker(1, "B", "fb", "s", ResultKind::Str, "LB", "shared")],
        ),
    ];
    let error = bindings_gen::validate(&double_cfn).expect_err("a double trampoline is refused");
    assert!(
        error.contains("defined in more than one binding file"),
        "{error}"
    );

    // Two markers of one file naming two trampolines.
    let two_in_one = vec![file(
        "a.cpp",
        vec![
            marker(0, "A", "fa", "s", ResultKind::Int, "LA", "c1"),
            marker(1, "B", "fb", "s", ResultKind::Str, "LB", "c2"),
        ],
    )];
    let error =
        bindings_gen::validate(&two_in_one).expect_err("two trampolines in one file are refused");
    assert!(error.contains("two trampolines"), "{error}");

    // One name registered by two trampolines on one table: the second would
    // silently replace the first.
    let double_registration = vec![
        file(
            "a.cpp",
            vec![marker(0, "A", "fa", "s", ResultKind::Int, "Same", "ca")],
        ),
        file(
            "b.cpp",
            vec![marker(1, "B", "fb", "s", ResultKind::Str, "Same", "cb")],
        ),
    ];
    let error =
        bindings_gen::validate(&double_registration).expect_err("a double registration is refused");
    assert!(
        error.contains("is registered on `ll` by two trampolines"),
        "{error}"
    );
}

#[test]
fn two_ids_sharing_a_trampoline_register_once() {
    // The shipped `SubStringIndex` shape: one trampoline, two ids, one
    // registration. The enum carries both ids and the dispatch both arms;
    // the table takes the entry once, at the smaller id's place.
    let files = vec![file(
        "substring_index.cpp",
        vec![
            marker(
                7,
                "SUB_STRING_INDEX",
                "sub_string_index",
                "ss",
                ResultKind::Int,
                "SubStringIndex",
                "ll_substring_index",
            ),
            marker(
                11,
                "IW_SUB_STRING_INDEX",
                "sub_string_index_iw_entry",
                "ssii",
                ResultKind::Outcome,
                "SubStringIndex",
                "ll_substring_index",
            ),
        ],
    )];
    bindings_gen::validate(&files).expect("the shared-trampoline shape validates");
    let inc = bindings_gen::generate_inc(&files);
    assert_eq!(
        inc.matches("pure_set(L, \"SubStringIndex\", ll_substring_index);")
            .count(),
        1,
        "the entry is registered once:\n{inc}"
    );
    assert!(
        inc.contains("FERROAN_PURE_SUB_STRING_INDEX = 7,")
            && inc.contains("FERROAN_PURE_IW_SUB_STRING_INDEX = 11,")
    );
    let dispatch = bindings_gen::generate_dispatch(&files);
    assert!(
        dispatch.contains("PURE_SUB_STRING_INDEX => checked(2, 0)"),
        "{dispatch}"
    );
    assert!(
        dispatch.contains("PURE_IW_SUB_STRING_INDEX => checked(2, 2)"),
        "{dispatch}"
    );
    assert!(
        dispatch.contains("crate::functions::sub_string_index_iw_entry(str_at(0), str_at(1), int_at(0), int_at(1))"),
        "{dispatch}"
    );
}

#[test]
fn the_generator_orders_by_id_and_reads_the_argument_order() {
    // The enum, the constants and the arms come out in id order whatever
    // order the files and markers are listed in, and an interleaved
    // signature reads the slots the way the LSL order says.
    let files = vec![
        file(
            "z.cpp",
            vec![marker(
                4,
                "FOUR",
                "f4",
                "sis",
                ResultKind::Str,
                "Four",
                "c4",
            )],
        ),
        file(
            "a.cpp",
            vec![
                marker(0, "ZERO", "f0", "s", ResultKind::Int, "Zero", "c0"),
                marker(2, "TWO", "f2", "i", ResultKind::Str, "Two", "c2"),
            ],
        ),
    ];
    let inc = bindings_gen::generate_inc(&files);
    let zero = inc.find("FERROAN_PURE_ZERO").expect("the zero enumerator");
    let two = inc.find("FERROAN_PURE_TWO").expect("the two enumerator");
    let four = inc.find("FERROAN_PURE_FOUR").expect("the four enumerator");
    assert!(zero < two && two < four, "the enum is in id order:\n{inc}");
    assert!(!inc.contains("FERROAN_PURE_ONE"), "no invented enumerator");
    let dispatch = bindings_gen::generate_dispatch(&files);
    assert!(
        dispatch.contains("PURE_FOUR => checked(2, 1).map(|()| Outcome::Str(crate::functions::f4(str_at(0), int_at(0), str_at(1))))"),
        "the interleaved slots follow the args order:\n{dispatch}"
    );
    assert!(
        dispatch.contains(
            "PURE_ZERO => checked(1, 0).map(|()| Outcome::Int(crate::functions::f0(str_at(0))))"
        ),
        "{dispatch}"
    );
    assert!(
        dispatch.contains(
            "PURE_TWO => checked(0, 1).map(|()| Outcome::Str(crate::functions::f2(int_at(0))))"
        ),
        "{dispatch}"
    );
    let ids = bindings_gen::generate_ids(&files);
    assert!(
        ids.contains("pub(crate) const PURE_ZERO: std::ffi::c_int = 0;"),
        "{ids}"
    );
    assert!(
        ids.contains("pub(crate) const PURE_FOUR: std::ffi::c_int = 4;"),
        "{ids}"
    );
}

#[test]
fn the_scene_generators_emit_the_ids_arms_and_registration() {
    // The two shipped scene markers' shape, on synthetic files: the scene
    // enum and the `register_scene` entries in the include, the `SCENE_*`
    // constants, and the dispatch arms with the counts tuple and the
    // expected answer kind the markers' `args` and `result` name. A scene
    // marker never appears in the pure artifacts, and a pure marker never
    // appears in the scene ones.
    let files = vec![file(
        "scale.cpp",
        vec![
            scene_marker(
                43200,
                "GET_SCALE",
                SceneMark::Read,
                Vec::new(),
                SceneResult::Vector,
                "GetScale",
                "ll_get_scale",
            ),
            scene_marker(
                43201,
                "SET_SCALE",
                SceneMark::Write,
                vec![
                    SceneArg::Text,
                    SceneArg::Int,
                    SceneArg::Key,
                    SceneArg::Float,
                    SceneArg::Vector,
                    SceneArg::Rotation,
                    SceneArg::List,
                ],
                SceneResult::Void,
                "SetScale",
                "ll_set_scale",
            ),
        ],
    )];
    let inc = bindings_gen::generate_inc(&files);
    assert!(
        inc.contains("FERROAN_SCENE_GET_SCALE = 43200,")
            && inc.contains("FERROAN_SCENE_SET_SCALE = 43201,"),
        "the scene enum is missing:\n{inc}"
    );
    assert!(
        !inc.contains("FERROAN_PURE_GET_SCALE") && !inc.contains("FERROAN_PURE_SET_SCALE"),
        "a scene marker leaked into the pure enum:\n{inc}"
    );
    assert!(
        inc.contains("void register_scene(lua_State *L, const char *table) {"),
        "no register_scene in the include:\n{inc}"
    );
    assert!(
        inc.contains("scene_set(L, \"GetScale\", ll_get_scale);")
            && inc.contains("scene_set(L, \"SetScale\", ll_set_scale);"),
        "the scene registration entries are missing:\n{inc}"
    );
    assert!(
        !inc.contains("pure_set(L, \"GetScale\"") && !inc.contains("pure_set(L, \"SetScale\""),
        "a scene marker leaked into the pure registration:\n{inc}"
    );
    let ids = bindings_gen::generate_scene_ids(&files);
    assert!(
        ids.contains("pub const SCENE_GET_SCALE: std::ffi::c_int = 43200;")
            && ids.contains("pub const SCENE_SET_SCALE: std::ffi::c_int = 43201;"),
        "{ids}"
    );
    assert!(
        !bindings_gen::generate_ids(&files).contains("GET_SCALE"),
        "a scene marker leaked into the pure ids"
    );
    let dispatch = bindings_gen::generate_scene_dispatch(&files);
    // The counts tuple reads text (s and k between them), integer, float,
    // vector, rotation, list — the order `scene_arm` checks the block in.
    assert!(
        dispatch.contains(
            "crate::scene_ids::SCENE_GET_SCALE => scene_arm(args, owner, &bridge, func, (0, 0, 0, 0, 0, 0), crate::scene::SceneExpect::Vector, err, err_cap),"
        ),
        "{dispatch}"
    );
    assert!(
        dispatch.contains(
            "crate::scene_ids::SCENE_SET_SCALE => scene_arm(args, owner, &bridge, func, (2, 1, 1, 1, 1, 1), crate::scene::SceneExpect::Void, err, err_cap),"
        ),
        "{dispatch}"
    );
    assert!(
        dispatch.contains("scene call without a function id")
            && dispatch.contains("Err(SCENE_INTERNAL)"),
        "{dispatch}"
    );
    assert!(
        !bindings_gen::generate_dispatch(&files).contains("GET_SCALE"),
        "a scene marker leaked into the pure dispatch"
    );
}

// The three script environments the shim makes, and the tables each fills
// with the pure bindings: the default-script run (`populate_say`), the region
// start (`populate_start`) and the quanta sessions (`populate_print`). Each
// calls `register_pure(L, "ll")` beside `register_iw(L)` and, since Q353,
// `register_pure(L, "ossl")` after `register_ossl` for the four `osAES`
// entries, and executor.cpp's own comments name the three. The list is this
// test's statement of where the bindings install, and the comparison against
// the call sites is per site rather than per set: each environment is one
// row per table, so a set still reads `["ll"] == ["ll"]` when a setup stops
// calling `register_pure` — the omission the past reviews keep re-finding,
// where a scheduled and a region-start setup each dropped bindings and
// `ll.Log(0)` diverged.
const REGISTRATION_SITES: &[(&str, &str)] = &[
    ("populate_print", "ll"),
    ("populate_print", "ossl"),
    ("populate_say", "ll"),
    ("populate_say", "ossl"),
    ("populate_start", "ll"),
    ("populate_start", "ossl"),
];

// The shim the generated registration is called from.
fn executor_cpp() -> String {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(manifest.join("src/executor.cpp")).expect("could not read executor.cpp")
}

// The shipped binding files, scanned the way build.rs scans them.
fn shipped_bindings() -> Vec<BindingFile> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    bindings_gen::scan_dir(&manifest.join("src/bindings"))
        .expect("the shipped bindings scan cleanly")
}

// One call site of a registration function in the shim.
#[derive(Debug)]
struct Site {
    // The function the call sits in.
    function: String,
    // The table the call passes, where the call passes one.
    table: Option<String>,
    // The one-based line, for a failure message.
    line: usize,
}

// The name of the function a line sits in: the nearest preceding column-0 line
// holding a `(` and ending in `{`, the form every definition in the shim
// takes. The scan fails loudly when it finds none rather than attributing a
// site to a guessed function, so a layout change cannot pass as a match.
fn enclosing_function(lines: &[&str], at: usize) -> String {
    for index in (0..at).rev() {
        let line = lines[index];
        let trimmed = line.trim_end();
        let at_column_zero = line.chars().next().is_some_and(|c| !c.is_whitespace());
        if at_column_zero && trimmed.contains('(') && trimmed.ends_with('{') {
            let head = trimmed.split('(').next().unwrap_or_default();
            return head
                .rsplit(|c: char| c.is_whitespace())
                .next()
                .unwrap_or_default()
                .to_string();
        }
    }
    panic!(
        "no function definition above line {} of executor.cpp",
        at + 1
    );
}

// Every call site of `needle`, comment lines skipped so a comment quoting the
// call is not a site. A `needle` ending in `(L, "` also reads the table the
// call passes.
fn call_sites(lines: &[&str], needle: &str) -> Vec<Site> {
    let mut out = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") {
            continue;
        }
        let Some(at) = trimmed.find(needle) else {
            continue;
        };
        let mut table = None;
        if needle.ends_with("(L, \"") {
            let rest = &trimmed[at + needle.len()..];
            let close = rest.find('"').unwrap_or_else(|| {
                panic!(
                    "line {}: a {needle} call site whose table name is not closed",
                    index + 1
                )
            });
            table = Some(rest[..close].to_string());
        }
        out.push(Site {
            function: enclosing_function(lines, index),
            table,
            line: index + 1,
        });
    }
    out
}

// The `pure_set(L, "Name", trampoline);` entries `register_iw` writes, in the
// order the function writes them. The body ends at the first column-0 `}`,
// the function's own closing brace in the shim's layout: an indented one
// closes the `lua_istable` guard inside it, and stopping there read no entry
// at all. A `pure_set` of any other shape inside the function fails the test
// instead of being skipped, so an entry the scan did not read cannot pass
// unnoticed.
fn register_iw_entries(lines: &[&str]) -> Vec<(String, String)> {
    let start = lines
        .iter()
        .position(|line| line.starts_with("void register_iw("))
        .expect("no register_iw definition in executor.cpp");
    let mut out = Vec::new();
    for (offset, line) in lines[start + 1..].iter().enumerate() {
        if line.starts_with('}') {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") || !trimmed.contains("pure_set(L,") {
            continue;
        }
        let line_no = start + offset + 2;
        let rest = trimmed
            .strip_prefix("pure_set(L, \"")
            .and_then(|rest| rest.strip_suffix(");"))
            .unwrap_or_else(|| {
                panic!("executor.cpp line {line_no}: a register_iw entry that is not `pure_set(L, \"Name\", trampoline);`")
            });
        let (name, cfn) = rest.split_once("\", ").unwrap_or_else(|| {
            panic!("executor.cpp line {line_no}: a register_iw entry with no name and trampoline")
        });
        out.push((name.to_string(), cfn.trim().to_string()));
    }
    out
}

#[test]
fn the_markers_tables_are_the_tables_the_call_sites_fill() {
    // The generated register_pure fills an entry only for the tables its
    // marker lists, through the strcmp filter. A table a call site passes
    // that no marker names therefore registers nothing, and a marker
    // naming a table no call site passes is never filled — either way a
    // pure function is silently missing from an environment, with no build
    // error and nothing else to catch it. The tie runs per call site: each
    // site's function and table against the three environments, and each
    // marker's tables against the tables the sites pass.
    let cpp = executor_cpp();
    let lines: Vec<&str> = cpp.lines().collect();
    let sites = call_sites(&lines, "register_pure(L, \"");
    assert!(
        !sites.is_empty(),
        "no register_pure call site parsed from executor.cpp; the needle is stale"
    );
    let mut expected: Vec<(&str, &str)> = REGISTRATION_SITES.to_vec();
    expected.sort();
    let mut found: Vec<(&str, &str)> = Vec::new();
    let mut parsed: Vec<String> = Vec::new();
    for site in &sites {
        found.push((
            site.function.as_str(),
            site.table.as_deref().unwrap_or_default(),
        ));
        parsed.push(format!(
            "{} at line {} passes {:?}",
            site.function, site.line, site.table
        ));
    }
    found.sort();
    assert_eq!(
        found, expected,
        "the register_pure call sites are not the environments the shim makes: \
         parsed {parsed:?}, expected {expected:?}. A setup that stops calling \
         register_pure leaves its scripts without the seventeen pure functions, with \
         no build error and nothing else to catch it."
    );

    let files = shipped_bindings();
    let mut marker_tables: BTreeSet<&str> = BTreeSet::new();
    for file in &files {
        for marker in &file.markers {
            // Only the pure markers ride `register_pure`: the scene markers'
            // tables are tied by the scene test below.
            if !matches!(marker.kind, MarkerKind::Pure { .. }) {
                continue;
            }
            for table in &marker.tables {
                marker_tables.insert(table.as_str());
            }
        }
    }
    let site_tables: BTreeSet<&str> = sites
        .iter()
        .filter_map(|site| site.table.as_deref())
        .collect();
    assert_eq!(
        marker_tables, site_tables,
        "a call site whose table no marker names fills nothing, and a marker naming a table no call site passes is never filled"
    );
}

#[test]
fn the_scene_tables_are_the_tables_the_call_sites_fill() {
    // The same tie for the scene markers (Q432c): the generated
    // `register_scene` fills an entry only for the tables its marker lists,
    // through the strcmp filter, and the shim calls it beside
    // `register_pure` in the same three environments. A setup that stops
    // calling `register_scene` leaves its scripts without the scene call in
    // that environment, with no build error and nothing else to catch it —
    // the omission the past reviews keep re-finding on the pure side.
    let cpp = executor_cpp();
    let lines: Vec<&str> = cpp.lines().collect();
    let sites = call_sites(&lines, "register_scene(L, \"");
    assert!(
        !sites.is_empty(),
        "no register_scene call site parsed from executor.cpp; the needle is stale"
    );
    let files = shipped_bindings();
    let mut marker_tables: BTreeSet<&str> = BTreeSet::new();
    let mut scene_markers = 0;
    for file in &files {
        for marker in &file.markers {
            if !matches!(marker.kind, MarkerKind::Scene { .. }) {
                continue;
            }
            scene_markers += 1;
            for table in &marker.tables {
                marker_tables.insert(table.as_str());
            }
        }
    }
    assert!(
        scene_markers > 0,
        "no shipped scene marker, so the tie proves nothing; Q432c ships llGetScale and llSetScale"
    );

    // Since Q353 the pure bindings fill two tables in every
    // environment (`ll` and `ossl`), so `REGISTRATION_SITES` carries
    // one row per environment per pure table, while `register_scene`
    // fills only the tables the scene markers name. The expected
    // scene sites are therefore the environments times the scene
    // markers' own tables: the tie stays per site, and its table side
    // is the markers', so a scene marker naming a table the shim does
    // not call and a call site no marker names both still fail here.
    let environments: BTreeSet<&str> = REGISTRATION_SITES
        .iter()
        .map(|(fn_name, _)| *fn_name)
        .collect();
    let mut expected: Vec<(&str, &str)> = environments
        .iter()
        .flat_map(|fn_name| marker_tables.iter().map(move |table| (*fn_name, *table)))
        .collect();
    expected.sort();
    let mut found: Vec<(&str, &str)> = Vec::new();
    let mut parsed: Vec<String> = Vec::new();
    for site in &sites {
        found.push((
            site.function.as_str(),
            site.table.as_deref().unwrap_or_default(),
        ));
        parsed.push(format!(
            "{} at line {} passes {:?}",
            site.function, site.line, site.table
        ));
    }
    found.sort();
    assert_eq!(
        found, expected,
        "the register_scene call sites are not the environments the shim makes: \
         parsed {parsed:?}, expected {expected:?}"
    );

    let site_tables: BTreeSet<&str> = sites
        .iter()
        .filter_map(|site| site.table.as_deref())
        .collect();
    assert_eq!(
        marker_tables, site_tables,
        "a register_scene call site whose table no scene marker names fills nothing, and a scene marker naming a table no call site passes is never filled"
    );

    // The scene bindings install where the pure bindings do: a region-start
    // script's `state_entry` can make a scene call, and the quanta and
    // eval sessions register the names too — the call itself is refused
    // there without a host context, which is the Rust entry's answer, not a
    // missing registration.
    let scene_functions: Vec<&str> = {
        let mut names: Vec<&str> = sites.iter().map(|site| site.function.as_str()).collect();
        names.sort();
        names.dedup();
        names
    };
    let pure_sites = call_sites(&lines, "register_pure(L, \"");
    let mut pure_functions: Vec<&str> = pure_sites
        .iter()
        .map(|site| site.function.as_str())
        .collect();
    pure_functions.sort();
    // Each environment registers the pure bindings through two calls
    // since Q353 (the `ll` and `ossl` tables) and the scene bindings
    // through one, so a function appears once per call; the tie is
    // over environments, not calls, the reading the `iw` tie takes
    // for the same reason.
    pure_functions.dedup();
    assert_eq!(
        scene_functions, pure_functions,
        "the environments installing the scene bindings are {scene_functions:?} and the environments installing the pure bindings are {pure_functions:?}"
    );
}

#[test]
fn the_iw_table_carries_the_entries_the_markers_name() {
    // `register_iw` creates the `iw` global the engine does not make (D124)
    // and writes its entries by hand, so it sits outside both the generated
    // registration and the tie above, which parses `register_pure(L, "…")`
    // only. Since D167 (Q418) each `iw` function sits under two keys: the
    // cut name SLua scripts call and the full name the patched LSL compiler
    // imports (`iw.iwReverseString`). An entry dropped from it, or a
    // marker's `lsl` or `cfn` renamed, leaves the `iw` namespace silently
    // short with nothing to catch it. The two sides are tied here: the
    // entries `register_iw` writes are, for every marker whose symbolic name
    // carries the `IW_` prefix — the convention the four P4.F1.7 entries
    // follow, and the only field that says an entry belongs on the second
    // namespace — the (lsl, cfn) pair and the pair whose name prefixes the
    // cut name with `iw`, the full name the compiler imports, and the table
    // installs where the pure bindings do.
    let cpp = executor_cpp();
    let lines: Vec<&str> = cpp.lines().collect();
    let entries = register_iw_entries(&lines);
    assert!(
        !entries.is_empty(),
        "no pure_set entry parsed from register_iw; the needle is stale"
    );
    let files = shipped_bindings();
    let mut expected: Vec<(String, String)> = Vec::new();
    let mut iw_names: Vec<&str> = Vec::new();
    for file in &files {
        for marker in &file.markers {
            if marker.name.starts_with("IW_") {
                iw_names.push(marker.name.as_str());
                expected.push((marker.lsl.clone(), marker.cfn.clone()));
                // D167: the compiler strips two characters from an `iw*`
                // name to import it, so the full name the patched compiler
                // imports is the cut name prefixed with `iw`, and
                // register_iw binds the same trampoline under it.
                expected.push((format!("iw{}", marker.lsl), marker.cfn.clone()));
            }
        }
    }
    assert!(
        !expected.is_empty(),
        "no marker carries the IW_ prefix, so no entry is expected on the `iw` table; the convention the four P4.F1.7 bindings follow is stale"
    );
    expected.sort();
    let mut written = entries;
    written.sort();
    assert_eq!(
        written,
        expected,
        "the `iw` table does not carry the entries the markers name: register_iw writes {written:?}, the IW_ markers ({}) name {expected:?}",
        iw_names.join(", ")
    );

    // A setup that drops `register_iw` leaves its SLua scripts without the
    // `iw` names the markers carry, in the same three environments the pure
    // bindings install.
    // Each environment installs two tables since Q353 (the four `osAES`
    // entries ride `ossl`), so a function appears once per `register_pure`
    // call; the tie is over environments, not calls. A setup that drops
    // `register_iw` while keeping both `register_pure` calls still diverges,
    // and a dropped call is the per-site tie of
    // `the_markers_tables_are_the_tables_the_call_sites_fill`.
    let iw_sites = call_sites(&lines, "register_iw(L)");
    let mut iw_functions: Vec<&str> = iw_sites.iter().map(|site| site.function.as_str()).collect();
    iw_functions.sort();
    iw_functions.dedup();
    let pure_sites = call_sites(&lines, "register_pure(L, \"");
    let mut pure_functions: Vec<&str> = pure_sites
        .iter()
        .map(|site| site.function.as_str())
        .collect();
    pure_functions.sort();
    pure_functions.dedup();
    assert_eq!(
        iw_functions, pure_functions,
        "the environments installing the pure bindings are {pure_functions:?} and the environments installing the `iw` table are {iw_functions:?}"
    );
}
