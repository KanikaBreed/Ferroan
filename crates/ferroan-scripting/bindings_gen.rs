// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The host-binding scan and the generators of Q432b and Q432c, shared by
// `build.rs` and `tests/bindings_generated.rs`.
//
// Every host binding of a script function is one file under `src/bindings/`:
// the C++ trampoline plus one machine-readable marker line per function id it
// serves. A pure binding (Q432b) names its safe Rust body,
//
//     // ferroan-binding id=0 name=STRING_LENGTH rust=string_length args=s result=int lsl=StringLength cfn=ll_string_length tables=ll
//
// and a scene binding (Q432c) carries the `scene` key instead of `rust`: the
// frame thread answers the call over the request channel, so there is no Rust
// body on this side,
//
//     // ferroan-binding id=43200 name=GET_SCALE args= result=vector lsl=GetScale cfn=ll_get_scale tables=ll scene=read
//
// The fields:
//
// - `id` — the explicit stable function id. A row never changes an id once
//   it has shipped, and two ids are never equal: the scan fails the build
//   when two are. A pure binding takes its ids from the low range, a scene
//   binding from its own row's block (the item number times 100 up to +99:
//   Q432c is 43200-43299).
// - `name` — the symbolic name in capitals. It becomes `FERROAN_PURE_<name>`
//   or `FERROAN_SCENE_<name>` in the generated C++ enum and `PURE_<name>` or
//   `SCENE_<name>` in the generated Rust constants from the one scan, so the
//   two mirrors cannot drift.
// - `rust` — the safe Rust body the pure dispatch calls, a name re-exported
//   from `crate::functions`. A scene marker carrying it is refused: a scene
//   call has no Rust body here.
// - `args` — the LSL argument order, in the order the LSL signature takes
//   them. A pure marker takes one `s` per string argument and one `i` per
//   integer argument (at most four `s` and two `i`: `FerroanPureArgs` holds
//   that many), and the counts are the `checked(strs, ints)` the generated
//   arm runs. The fourth string slot is Q344's — `llVerifyRSA` takes four
//   strings and no binding before it did — so the bound and the two struct
//   mirrors moved together. A scene marker takes `s` text, `i` integer,
//   `k` key, `f` float, `v` vector, `r` rotation and `l` list arguments
//   (at most four `s` and `k` between them, four `i`, two `f`, two `v`,
//   two `r` and two `l`: `FerroanSceneArgs` holds that many), and the
//   counts are the tuple the generated arm checks.
// - `result` — what the binding answers. A pure body answers `int` or `str`,
//   which the generated arm wraps in `Outcome::Int`/`Outcome::Str`, or
//   `outcome`, for a body that answers an `Outcome` itself, a binding whose
//   pin throws carrying its own throw text. A scene call answers `void`,
//   `int`, `float`, `vector`, `rotation`, `text`, `key` or `list`, and the
//   generated arm refuses a frame answer of any other kind.
// - `scene` — the scene marker's kind: `read` for a call that reads scene
//   state, `write` for one whose state change the frame thread applies in
//   frame order (D39). Its presence is what makes a marker a scene marker.
// - `lsl` — the name the entry is registered under on the Lua table, the
//   stripped builtin name the LSL compiler imports.
// - `cfn` — the trampoline's C function name. One file defines one.
// - `tables` — the comma-separated Lua tables the generated `register_pure`
//   (pure markers) or `register_scene` (scene markers) fills with this entry.
//
// This file is included, never compiled as a module of its own: `build.rs`
// writes `mod bindings_gen { include!("bindings_gen.rs"); }` and the test
// writes the same with `"../bindings_gen.rs"`, so the build and the test run
// one parser and one generator, and the artifacts under `OUT_DIR` cannot
// drift from the sources. It must therefore compile in both contexts: only
// `std`, and nothing from either including crate.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;

// The prefix of a marker line, after leading whitespace.
const MARKER_PREFIX: &str = "// ferroan-binding ";

// The most string slots `FerroanPureArgs` holds. Q344 raised it from three to
// four for `llVerifyRSA`, the only entry in the engine that takes four, and
// `FerroanPureArgs` in executor.cpp and executor.rs moved with it.
const MAX_STR_ARGS: usize = 4;

// The most integer slots `FerroanPureArgs` holds.
const MAX_INT_ARGS: usize = 2;

// The most text slots `FerroanSceneArgs` holds, `s` and `k` between them:
// a key crosses as its text.
const MAX_SCENE_TEXT_ARGS: usize = 4;

// The most integer slots `FerroanSceneArgs` holds.
const MAX_SCENE_INT_ARGS: usize = 4;

// The most float slots `FerroanSceneArgs` holds.
const MAX_SCENE_FLOAT_ARGS: usize = 2;

// The most vector slots `FerroanSceneArgs` holds.
const MAX_SCENE_VECTOR_ARGS: usize = 2;

// The most rotation slots `FerroanSceneArgs` holds.
const MAX_SCENE_ROTATION_ARGS: usize = 2;

// The most list slots `FerroanSceneArgs` holds.
const MAX_SCENE_LIST_ARGS: usize = 2;

// The largest function id. The C++ enum is `int32_t`, and the generated
// enumerators stay positive.
const MAX_ID: i64 = i32::MAX as i64 - 1;

// One LSL argument slot of a pure binding, in the order the LSL signature
// takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arg {
    Str,
    Int,
}

// One LSL argument slot of a scene binding, in the order the LSL signature
// takes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneArg {
    // `s`: a text argument.
    Text,
    // `i`: an integer argument.
    Int,
    // `k`: a key argument. It crosses as its text, bounded by
    // `script.scene-key-bytes`.
    Key,
    // `f`: a float argument.
    Float,
    // `v`: a vector argument, three components.
    Vector,
    // `r`: a rotation argument, four components.
    Rotation,
    // `l`: a list argument, nested lists included.
    List,
}

// What a scene call answers, and the kind the generated arm admits from the
// frame's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneResult {
    Void,
    Int,
    Float,
    Vector,
    Rotation,
    Text,
    Key,
    List,
}

// What the Rust body answers, and how the generated dispatch arm wraps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    // The body answers an integer; the arm wraps it in `Outcome::Int`.
    Int,
    // The body answers a string; the arm wraps it in `Outcome::Str`.
    Str,
    // The body answers an `Outcome` itself, throw texts included.
    Outcome,
}

// What a scene call is: the frame thread answers it over the request
// channel, and the marker says which way round it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneMark {
    // The call reads scene state (Q432c's `llGetScale`).
    Read,
    // The call writes scene state (Q432c's `llSetScale`): the frame thread
    // applies the change in frame order, as D39 gives it scene state.
    Write,
}

// What one marker is. The two kinds never mix: a pure marker names the Rust
// body the dispatch calls, a scene marker names the frame's handler the
// request path calls, and the generators, the enums and the dispatches are
// per kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    Pure {
        rust: String,
        args: Vec<Arg>,
        result: ResultKind,
    },
    Scene {
        mark: SceneMark,
        args: Vec<SceneArg>,
        result: SceneResult,
    },
}

// One marker line: one function id of one binding file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    // The line the marker came from, for an error message.
    pub line: usize,
    pub id: i64,
    pub name: String,
    pub kind: MarkerKind,
    pub lsl: String,
    pub cfn: String,
    pub tables: Vec<String>,
}

// One binding file: its markers, in the order they appear in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingFile {
    // The file name, for the generated `#include` and an error message.
    pub file: String,
    pub markers: Vec<Marker>,
}

// The marker keys. `scene` is the one optional key: a marker carrying it is
// a scene marker, and every other key is required. `rust` is required of a
// pure marker and refused on a scene one.
const KEYS: [&str; 9] = [
    "id",
    "name",
    "rust",
    "args",
    "result",
    "lsl",
    "cfn",
    "tables",
    "scene",
];

// Parses one marker line and validates its fields. `text` is the whole line
// as it stands in the file and `line` its one-based number, both for the
// error message.
pub fn parse_marker_line(text: &str, line: usize) -> Result<Marker, String> {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix(MARKER_PREFIX) else {
        return Err(format!("line {line}: not a `{MARKER_PREFIX}`marker"));
    };
    let mut fields: BTreeMap<&str, &str> = BTreeMap::new();
    for token in rest.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            return Err(format!("line {line}: marker token `{token}` is not `key=value`"));
        };
        if !KEYS.contains(&key) {
            return Err(format!("line {line}: unknown marker key `{key}`"));
        }
        if fields.insert(key, value).is_some() {
            return Err(format!("line {line}: marker key `{key}` appears twice"));
        }
    }
    let need = |key: &str| -> Result<&str, String> {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| format!("line {line}: marker lacks `{key}`"))
    };
    let kind = match fields.get("scene").copied() {
        Some(scene) => {
            if fields.contains_key("rust") {
                return Err(format!(
                    "line {line}: a scene marker carries `rust`; a scene call has no Rust body, the frame thread answers it"
                ));
            }
            MarkerKind::Scene {
                mark: parse_scene_mark(scene, line)?,
                args: parse_scene_args(need("args")?, line)?,
                result: parse_scene_result(need("result")?, line)?,
            }
        }
        None => MarkerKind::Pure {
            rust: parse_word(need("rust")?, line, "rust", Word::Lower)?,
            args: parse_args(need("args")?, line)?,
            result: parse_result(need("result")?, line)?,
        },
    };
    Ok(Marker {
        line,
        id: parse_id(need("id")?, line)?,
        name: parse_word(need("name")?, line, "name", Word::Caps)?,
        kind,
        lsl: parse_word(need("lsl")?, line, "lsl", Word::Any)?,
        cfn: parse_word(need("cfn")?, line, "cfn", Word::Any)?,
        tables: parse_tables(need("tables")?, line)?,
    })
}

fn parse_id(value: &str, line: usize) -> Result<i64, String> {
    let id: i64 = value
        .parse()
        .map_err(|_| format!("line {line}: id `{value}` is not an integer"))?;
    if !(0..=MAX_ID).contains(&id) {
        return Err(format!("line {line}: id {id} is outside 0..={MAX_ID}"));
    }
    Ok(id)
}

// A bare word with no separator: `upper` asks for the capitals of a symbolic
// name, and the rest take the identifiers of a C or Rust name.
// The shape a word field takes: the capitals of a symbolic name, the lower
// snake of a Rust function name, or the identifiers of a C or Lua name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    Caps,
    Lower,
    Any,
}

fn parse_word(value: &str, line: usize, field: &str, word: Word) -> Result<String, String> {
    let bad = || {
        format!(
            "line {line}: {field} `{value}` is not a {}word",
            match word {
                Word::Caps => "capitalised ",
                Word::Lower => "lower snake case ",
                Word::Any => "",
            }
        )
    };
    let mut chars = value.chars();
    let first_ok = match (chars.next(), word) {
        (Some(first), Word::Caps) => first.is_ascii_uppercase(),
        (Some(first), Word::Lower) => first.is_ascii_lowercase(),
        (Some(first), Word::Any) => first.is_ascii_alphabetic() || first == '_',
        (None, _) => return Err(bad()),
    };
    let rest_ok = value.chars().all(|c| match word {
        Word::Caps => c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_',
        Word::Lower => c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_',
        Word::Any => c.is_ascii_alphanumeric() || c == '_',
    });
    if !first_ok || !rest_ok {
        return Err(bad());
    }
    Ok(value.to_string())
}

fn parse_args(value: &str, line: usize) -> Result<Vec<Arg>, String> {
    let mut args = Vec::new();
    let mut strs = 0;
    let mut ints = 0;
    for c in value.chars() {
        match c {
            's' => {
                strs += 1;
                args.push(Arg::Str);
            }
            'i' => {
                ints += 1;
                args.push(Arg::Int);
            }
            other => {
                return Err(format!(
                    "line {line}: args `{value}` carries `{other}`, which is not `s` or `i`"
                ));
            }
        }
    }
    if strs > MAX_STR_ARGS || ints > MAX_INT_ARGS {
        return Err(format!(
            "line {line}: args `{value}` overflows FerroanPureArgs (at most {MAX_STR_ARGS} string and {MAX_INT_ARGS} integer slots)"
        ));
    }
    Ok(args)
}

fn parse_result(value: &str, line: usize) -> Result<ResultKind, String> {
    match value {
        "int" => Ok(ResultKind::Int),
        "str" => Ok(ResultKind::Str),
        "outcome" => Ok(ResultKind::Outcome),
        other => Err(format!(
            "line {line}: result `{other}` is not `int`, `str` or `outcome`"
        )),
    }
}

fn parse_scene_mark(value: &str, line: usize) -> Result<SceneMark, String> {
    match value {
        "read" => Ok(SceneMark::Read),
        "write" => Ok(SceneMark::Write),
        other => Err(format!(
            "line {line}: scene `{other}` is not `read` or `write`"
        )),
    }
}

fn parse_scene_args(value: &str, line: usize) -> Result<Vec<SceneArg>, String> {
    let mut args = Vec::new();
    let mut texts = 0;
    let mut ints = 0;
    let mut floats = 0;
    let mut vectors = 0;
    let mut rotations = 0;
    let mut lists = 0;
    for c in value.chars() {
        match c {
            's' => {
                texts += 1;
                args.push(SceneArg::Text);
            }
            'k' => {
                texts += 1;
                args.push(SceneArg::Key);
            }
            'i' => {
                ints += 1;
                args.push(SceneArg::Int);
            }
            'f' => {
                floats += 1;
                args.push(SceneArg::Float);
            }
            'v' => {
                vectors += 1;
                args.push(SceneArg::Vector);
            }
            'r' => {
                rotations += 1;
                args.push(SceneArg::Rotation);
            }
            'l' => {
                lists += 1;
                args.push(SceneArg::List);
            }
            other => {
                return Err(format!(
                    "line {line}: args `{value}` carries `{other}`, which is not `s`, `i`, `k`, `f`, `v`, `r` or `l`"
                ));
            }
        }
    }
    if texts > MAX_SCENE_TEXT_ARGS
        || ints > MAX_SCENE_INT_ARGS
        || floats > MAX_SCENE_FLOAT_ARGS
        || vectors > MAX_SCENE_VECTOR_ARGS
        || rotations > MAX_SCENE_ROTATION_ARGS
        || lists > MAX_SCENE_LIST_ARGS
    {
        return Err(format!(
            "line {line}: args `{value}` overflows FerroanSceneArgs (at most {MAX_SCENE_TEXT_ARGS} text and key, {MAX_SCENE_INT_ARGS} integer, {MAX_SCENE_FLOAT_ARGS} float, {MAX_SCENE_VECTOR_ARGS} vector, {MAX_SCENE_ROTATION_ARGS} rotation and {MAX_SCENE_LIST_ARGS} list slots)"
        ));
    }
    Ok(args)
}

fn parse_scene_result(value: &str, line: usize) -> Result<SceneResult, String> {
    match value {
        "void" => Ok(SceneResult::Void),
        "int" => Ok(SceneResult::Int),
        "float" => Ok(SceneResult::Float),
        "vector" => Ok(SceneResult::Vector),
        "rotation" => Ok(SceneResult::Rotation),
        "text" => Ok(SceneResult::Text),
        "key" => Ok(SceneResult::Key),
        "list" => Ok(SceneResult::List),
        other => Err(format!(
            "line {line}: result `{other}` is not a scene result (`void`, `int`, `float`, `vector`, `rotation`, `text`, `key` or `list`)"
        )),
    }
}

fn parse_tables(value: &str, line: usize) -> Result<Vec<String>, String> {
    let mut tables = Vec::new();
    for table in value.split(',') {
        if table.is_empty() {
            return Err(format!("line {line}: tables `{value}` carries an empty name"));
        }
        parse_word(table, line, "tables", Word::Any)?;
        if tables.contains(&table.to_string()) {
            return Err(format!("line {line}: tables `{value}` names `{table}` twice"));
        }
        tables.push(table.to_string());
    }
    Ok(tables)
}

// Parses one binding file's text into its markers.
fn parse_file(name: &str, text: &str) -> Result<BindingFile, String> {
    let mut markers = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().starts_with(MARKER_PREFIX) {
            markers.push(parse_marker_line(line, index + 1)?);
        }
    }
    if markers.is_empty() {
        return Err(format!("{name}: no `{MARKER_PREFIX}marker line"));
    }
    Ok(BindingFile {
        file: name.to_string(),
        markers,
    })
}

// Reads every `*.cpp` under `dir` in file-name order, parses each one's
// markers and runs the cross-file checks. The error names the file and the
// line, so a bad marker fails the build where it can still be read.
pub fn scan_dir(dir: &Path) -> Result<Vec<BindingFile>, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("could not read a binding file: {error}"))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) == Some("cpp") {
            let name = path
                .file_name()
                .and_then(|file| file.to_str())
                .ok_or_else(|| format!("{}: the file name is not UTF-8", path.display()))?;
            names.push(name.to_string());
        }
    }
    if names.is_empty() {
        return Err(format!(
            "no binding files under {}; the crate ships none",
            dir.display()
        ));
    }
    names.sort();
    let mut files = Vec::new();
    for name in &names {
        let path = dir.join(name);
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        files.push(parse_file(name, &text)?);
    }
    validate(&files)?;
    Ok(files)
}

// The cross-file checks: every id unique, every symbolic name unique, one
// definition per trampoline, and no name registered twice on one table.
pub fn validate(files: &[BindingFile]) -> Result<(), String> {
    let mut ids: BTreeSet<i64> = BTreeSet::new();
    let mut names: BTreeSet<&str> = BTreeSet::new();
    // Each (table, name) pair, mapped to the trampoline that registers it:
    // two trampolines on one name would silently replace each other, while
    // two markers of one trampoline are the shared-entry case and agree.
    let mut registrations: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    // The trampoline of every marker, mapped to the file that defines it: a
    // second definition would define the same C function twice in the one
    // translation unit the generated include produces.
    let mut trampolines: BTreeMap<&str, &str> = BTreeMap::new();
    for file in files {
        let mut file_cfn: Option<&str> = None;
        for marker in &file.markers {
            if !ids.insert(marker.id) {
                return Err(format!(
                    "{}:{}: id {} is already taken",
                    file.file, marker.line, marker.id
                ));
            }
            if !names.insert(marker.name.as_str()) {
                return Err(format!(
                    "{}:{}: the name {} is already taken",
                    file.file, marker.line, marker.name
                ));
            }
            // One file holds one trampoline; its markers may serve several
            // ids of it (the `iw` arity dispatch does).
            match file_cfn {
                None => file_cfn = Some(marker.cfn.as_str()),
                Some(cfn) if cfn == marker.cfn.as_str() => {}
                Some(cfn) => {
                    return Err(format!(
                        "{}: the markers name two trampolines, {cfn} and {}",
                        file.file, marker.cfn
                    ));
                }
            }
            if let Some(other) = trampolines.insert(marker.cfn.as_str(), file.file.as_str())
                && other != file.file
            {
                return Err(format!(
                    "{}: the trampoline {} is defined in more than one binding file ({other})",
                    file.file, marker.cfn
                ));
            }
            for table in &marker.tables {
                // `insert` hands back the claim that was there: the same
                // trampoline claiming it again is the shared-entry case, and
                // any other trampoline is the silent replacement to refuse.
                match registrations.insert(
                    (table.as_str(), marker.lsl.as_str()),
                    marker.cfn.as_str(),
                ) {
                    None => {}
                    Some(previous) if previous == marker.cfn.as_str() => {}
                    Some(previous) => {
                        return Err(format!(
                            "{}:{}: {} is registered on `{table}` by two trampolines, {previous} and {}",
                            file.file, marker.line, marker.lsl, marker.cfn
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

// Every marker of every file, ordered by id: the order of the generated enum,
// of the generated constants and of the generated dispatch arms.
fn markers_by_id(files: &[BindingFile]) -> Vec<(&Marker, &str)> {
    let mut all: Vec<(&Marker, &str)> = Vec::new();
    for file in files {
        for marker in &file.markers {
            all.push((marker, file.file.as_str()));
        }
    }
    all.sort_by_key(|(marker, _)| marker.id);
    all
}

// Whether a marker is a scene marker: the generators, the enums and the
// dispatches are per kind, and the one scan tells them apart by the `scene`
// key alone.
fn is_scene(marker: &Marker) -> bool {
    matches!(marker.kind, MarkerKind::Scene { .. })
}

// The marker's scene fields, for a scene marker; `None` for a pure one.
fn scene_fields(marker: &Marker) -> Option<(&SceneMark, &[SceneArg], &SceneResult)> {
    match &marker.kind {
        MarkerKind::Scene {
            mark,
            args,
            result,
        } => Some((mark, args, result)),
        MarkerKind::Pure { .. } => None,
    }
}

// The counts tuple the generated scene arm checks: the marker's text,
// integer, float, vector, rotation and list argument counts, in that order.
fn scene_counts(args: &[SceneArg]) -> (usize, usize, usize, usize, usize, usize) {
    let mut counts = (0, 0, 0, 0, 0, 0);
    for arg in args {
        match arg {
            SceneArg::Text | SceneArg::Key => counts.0 += 1,
            SceneArg::Int => counts.1 += 1,
            SceneArg::Float => counts.2 += 1,
            SceneArg::Vector => counts.3 += 1,
            SceneArg::Rotation => counts.4 += 1,
            SceneArg::List => counts.5 += 1,
        }
    }
    counts
}

// The `crate::scene::SceneExpect` variant the generated scene arm admits,
// from the marker's result word.
fn scene_expect(result: &SceneResult) -> &'static str {
    match result {
        SceneResult::Void => "Void",
        SceneResult::Int => "Int",
        SceneResult::Float => "Float",
        SceneResult::Vector => "Vector",
        SceneResult::Rotation => "Rotation",
        SceneResult::Text => "Text",
        SceneResult::Key => "Key",
        SceneResult::List => "List",
    }
}

// The generated C++ include: the id enums, one `#include` per binding file
// and the generated `register_pure` and `register_scene`.
pub fn generate_inc(files: &[BindingFile]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by build.rs from the files in src/bindings/. Do not edit:\n\
         // every change belongs in a binding file or in the generators.\n\
         //\n\
         // The pure script functions' ids, trampolines and registration table\n\
         // (P4.F1.7, Q341; the generated layout, Q432b) and the scene call ids,\n\
         // trampolines and registration table (Q432c). executor.cpp includes\n\
         // this file once, at the site the hand-written enum and register_pure\n\
         // used to sit. Each src/bindings/<name>.cpp is a fragment of this one\n\
         // translation unit, not a standalone source: it sees FerroanPureArgs,\n\
         // pure_string, pure_int and pure_invoke, and the scene section's\n\
         // FerroanSceneArgs, FerroanSceneElement, FerroanSceneList, scene_invoke\n\
         // and the scene readers, defined above the include, and the ids below.\n\
         // build.rs scans the\n\
         // directory, fails on a repeated id, a repeated name, a second\n\
         // definition of a trampoline or a name registered twice on one table,\n\
         // and regenerates all of this from the markers.\n\
         //\n\
         // The code is plain C++17 with no compiler-specific construct: g++,\n\
         // c++ and cl all compile it, and the CI's macOS and Windows jobs are\n\
         // the gate for those hosts.\n",
    );
    out.push_str(
        "\n// The pure function ids, matching `PURE_*` in executor.rs. The ids are\n\
         // the markers' explicit `id` fields and the names their `name` fields.\n\
         enum : int32_t {\n",
    );
    for (marker, _) in markers_by_id(files) {
        if is_scene(marker) {
            continue;
        }
        out.push_str(&format!(
            "    FERROAN_PURE_{} = {},\n",
            marker.name, marker.id
        ));
    }
    out.push_str("};\n");
    out.push_str(
        "\n// The scene-call ids, matching `SCENE_*` in `crate::scene_ids` (the\n\
         // generated ferroan_scene_ids.rs the frame's handler reads). One id\n\
         // space serves both kinds: the scan refuses a repeated id across all\n\
         // markers.\n\
         enum : int32_t {\n",
    );
    for (marker, _) in markers_by_id(files) {
        if !is_scene(marker) {
            continue;
        }
        out.push_str(&format!(
            "    FERROAN_SCENE_{} = {},\n",
            marker.name, marker.id
        ));
    }
    out.push_str("};\n");
    out.push_str("\n// One fragment per binding file, in file order.\n");
    for file in files {
        out.push_str(&format!("#include \"bindings/{}\"\n", file.file));
    }
    out.push_str("\n// Registers the stripped names the LSL compiler imports on a table:\n");
    out.push_str("// each entry whose marker lists the table the call passes. The four\n");
    out.push_str("// `iw` functions also go on the SLua `iw` table through register_iw,\n");
    out.push_str("// which creates that table and stays hand-written.\n");
    out.push_str("void register_pure(lua_State *L, const char *table) {\n");
    out.push_str("    lua_getglobal(L, table);\n");
    out.push_str("    if (lua_istable(L, -1)) {\n");
    for (table, entries) in registration_entries(files, false) {
        out.push_str(&format!("        if (std::strcmp(table, \"{table}\") == 0) {{\n"));
        for (lsl, cfn) in entries {
            out.push_str(&format!("            pure_set(L, \"{lsl}\", {cfn});\n"));
        }
        out.push_str("        }\n");
    }
    out.push_str("    }\n");
    out.push_str("    lua_pop(L, 1);\n");
    out.push_str("}\n");
    out.push_str("\n// Registers the scene-call entries the way register_pure registers\n");
    out.push_str("// the pure ones: each scene marker's table, through the scene readers'\n");
    out.push_str("// own `scene_set`. A scene call without a host context — a script the\n");
    out.push_str("// region did not start on a part — is refused by the Rust entry with\n");
    out.push_str("// its own text, so the registration is the same everywhere the pure\n");
    out.push_str("// bindings go.\n");
    out.push_str("void register_scene(lua_State *L, const char *table) {\n");
    out.push_str("    lua_getglobal(L, table);\n");
    out.push_str("    if (lua_istable(L, -1)) {\n");
    for (table, entries) in registration_entries(files, true) {
        out.push_str(&format!("        if (std::strcmp(table, \"{table}\") == 0) {{\n"));
        for (lsl, cfn) in entries {
            out.push_str(&format!("            scene_set(L, \"{lsl}\", {cfn});\n"));
        }
        out.push_str("        }\n");
    }
    out.push_str("    }\n");
    out.push_str("    lua_pop(L, 1);\n");
    out.push_str("}\n");
    out
}

// The generated Rust constants, in id order.
pub fn generate_ids(files: &[BindingFile]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by build.rs from the files in src/bindings/. Do not edit.\n\
         //\n\
         // The function ids the shim passes. They match the FERROAN_PURE_*\n\
         // enumerators in the generated ferroan_bindings.inc, from the one\n\
         // marker scan, so the two mirrors cannot drift.\n",
    );
    for (marker, _) in markers_by_id(files) {
        if is_scene(marker) {
            continue;
        }
        out.push_str(&format!(
            "pub(crate) const PURE_{}: std::ffi::c_int = {};\n",
            marker.name, marker.id
        ));
    }
    out
}

// The generated scene-call constants, in id order. `lib.rs` wraps them in
// the public `scene_ids` module the frame's handler matches on, so the frame
// and the generated dispatch read the one scan's ids.
pub fn generate_scene_ids(files: &[BindingFile]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by build.rs from the files in src/bindings/. Do not edit.\n\
         //\n\
         // The scene-call function ids the shim passes. They match the\n\
         // FERROAN_SCENE_* enumerators in the generated ferroan_bindings.inc,\n\
         // from the one marker scan, so the two mirrors cannot drift.\n",
    );
    for (marker, _) in markers_by_id(files) {
        if !is_scene(marker) {
            continue;
        }
        out.push_str(&format!(
            "pub const SCENE_{}: std::ffi::c_int = {};\n",
            marker.name, marker.id
        ));
    }
    out
}

// The generated `ferroan_pure_call` dispatch: one arm per pure id, in id
// order, and the unknown-id fallback. The arm bodies are the markers' `rust`
// functions called with the argument block's slots in the `args` order.
pub fn generate_dispatch(files: &[BindingFile]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by build.rs from the files in src/bindings/. Do not edit.\n\
         //\n\
         // The ferroan_pure_call dispatch, one arm per pure binding id in id\n\
         // order. `checked`, `str_at` and `int_at` are ferroan_pure_call's\n\
         // closures over the argument block; each arm's body is the safe Rust\n\
         // function the marker's `rust` field names, called with the argument\n\
         // block's slots in the marker's `args` order.\n",
    );
    out.push_str("\nmatch func {\n");
    for (marker, _) in markers_by_id(files) {
        let MarkerKind::Pure {
            rust,
            args,
            result,
        } = &marker.kind
        else {
            continue;
        };
        let strs = args.iter().filter(|arg| **arg == Arg::Str).count();
        let ints = args.len() - strs;
        let call = render_call(rust, args);
        let body = match result {
            ResultKind::Int => format!("Outcome::Int({call})"),
            ResultKind::Str => format!("Outcome::Str({call})"),
            ResultKind::Outcome => call,
        };
        out.push_str(&format!(
            "    PURE_{name} => checked({strs}, {ints}).map(|()| {body}),\n",
            name = marker.name,
        ));
    }
    out.push_str("    _ => {\n");
    out.push_str("        write_err(err, err_cap, \"pure call without a function id\");\n");
    out.push_str("        Err(PURE_INTERNAL)\n");
    out.push_str("    }\n");
    out.push_str("}\n");
    out
}

// The generated `ferroan_scene_call` dispatch: one arm per scene id, in id
// order, and the unknown-id fallback. Each arm calls `scene_arm`, which
// checks the argument block's counts against the marker's `args`, decodes
// it, hands the call to the installed bridge and admits the frame's answer
// only in the kind the marker's `result` names.
pub fn generate_scene_dispatch(files: &[BindingFile]) -> String {
    let mut out = String::new();
    out.push_str(
        "// Generated by build.rs from the files in src/bindings/. Do not edit.\n\
         //\n\
         // The ferroan_scene_call dispatch, one arm per scene binding id in id\n\
         // order. `args` is the argument block, `owner` and `bridge` the\n\
         // thread's scene context, and the counts tuple the marker's `args`\n\
         // reads (text, integer, float, vector, rotation, list); the arm\n\
         // refuses a block whose counts differ and an answer the marker's\n\
         // `result` does not name.\n",
    );
    out.push_str("\nmatch func {\n");
    for (marker, _) in markers_by_id(files) {
        let Some((_mark, args, result)) = scene_fields(marker) else {
            continue;
        };
        let counts = scene_counts(args);
        out.push_str(&format!(
            "    crate::scene_ids::SCENE_{name} => scene_arm(args, owner, &bridge, func, {counts:?}, crate::scene::SceneExpect::{expect}, err, err_cap),\n",
            name = marker.name,
            counts = counts,
            expect = scene_expect(result),
        ));
    }
    out.push_str("    _ => {\n");
    out.push_str("        write_err(err, err_cap, \"scene call without a function id\");\n");
    out.push_str("        Err(SCENE_INTERNAL)\n");
    out.push_str("    }\n");
    out.push_str("}\n");
    out
}

// The call the generated pure arm makes: the marker's Rust function with the
// argument block's slots, strings and integers in their own order, in the
// LSL signature's order.
fn render_call(rust: &str, args: &[Arg]) -> String {
    let mut slots: Vec<String> = Vec::new();
    let mut next_str = 0;
    let mut next_int = 0;
    for arg in args {
        match arg {
            Arg::Str => {
                slots.push(format!("str_at({next_str})"));
                next_str += 1;
            }
            Arg::Int => {
                slots.push(format!("int_at({next_int})"));
                next_int += 1;
            }
        }
    }
    format!("crate::functions::{rust}({})", slots.join(", "))
}

// The registration entries grouped by table, for one kind of marker: each
// distinct (table, name, trampoline) once, at the smallest id among the
// markers that produced it, tables in order and entries within a table by
// id. Two ids can share one entry — the `iw` arity dispatch registers
// `SubStringIndex` once for both — and the smallest id places it where the
// first of them sits.
fn registration_entries(
    files: &[BindingFile],
    scene: bool,
) -> Vec<(String, Vec<(String, String)>)> {
    // Each distinct (table, name, trampoline) once, at the smallest id among
    // the markers that produced it.
    let mut kept: BTreeMap<(String, String, String), i64> = BTreeMap::new();
    for (marker, _) in markers_by_id(files) {
        if is_scene(marker) != scene {
            continue;
        }
        for table in &marker.tables {
            let key = (table.clone(), marker.lsl.clone(), marker.cfn.clone());
            kept.entry(key)
                .and_modify(|id| *id = (*id).min(marker.id))
                .or_insert(marker.id);
        }
    }
    // Tables in order, entries within a table by id.
    let mut tables: BTreeMap<String, Vec<(i64, String, String)>> = BTreeMap::new();
    for ((table, lsl, cfn), id) in &kept {
        tables
            .entry(table.clone())
            .or_default()
            .push((*id, lsl.clone(), cfn.clone()));
    }
    let mut out: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (table, mut entries) in tables {
        entries.sort_by_key(|entry| entry.0);
        out.push((
            table,
            entries
                .into_iter()
                .map(|(_, lsl, cfn)| (lsl, cfn))
                .collect(),
        ));
    }
    out
}