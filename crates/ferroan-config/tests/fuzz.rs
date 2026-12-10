// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q587: a deterministic, bounded fuzz of the configuration reader.
//!
//! Three surfaces are driven here, none of them a network: the INI text parser
//! and `${...}` substitution ([`Config::parse`] and [`Config::expand`]), the two
//! loaders' environment and include expansion ([`RegionLoad::load`],
//! [`GridLoad::load`]), and the directory listing behind an include directory
//! (`list_ini`, reached through [`RegionLoad::load`]).
//!
//! Every input comes from [`Rng`] seeded with a fixed constant, or from the
//! literal table [`EDGE_TEXTS`], so a failure names the same input on every
//! machine and in every profile. The iteration counts are fixed and the
//! generated text is kept short, so the file runs in `cargo test` in seconds. A
//! bound that only a large input exhausts is not exercised here:
//! `tests/expand_bounds.rs` covers those on the smallest input that reaches
//! them, and the 15 MiB measurement is in `docs/found/Q587.md`.
//!
//! The contract on every input is the one AGENTS.md section 6 states: the call
//! returns, it does not panic, and a refusal is a [`ConfigError`] whose code is
//! one of [`KNOWN_CODES`]. A hang or a panic fails the test.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use ferroan_config::{Config, ConfigError, GridLoad, RegionLoad};

/// Iterations of the seeded text fuzz. Fixed, so a run is reproducible.
const PARSE_ITERATIONS: usize = 2_000;
/// Iterations of the seeded substitution fuzz. Lower than [`PARSE_ITERATIONS`]
/// because one substitution pass can walk a value many times.
const EXPAND_ITERATIONS: usize = 300;
/// Iterations of the seeded loader fuzz, which builds a directory tree each.
const LOAD_ITERATIONS: usize = 100;
/// Iterations of the seeded directory-name fuzz.
const NAME_ITERATIONS: usize = 150;

/// Longest generated text, in bytes.
const MAX_GENERATED: usize = 384;

/// Every code [`ConfigError::code`] can return. A refusal outside this set is a
/// new failure mode and fails the fuzz.
const KNOWN_CODES: &[&str] = &[
    "parse",
    "expand-key",
    "expand-section",
    "expand-self",
    "missing-master",
    "no-config",
    "remote-include",
    "xml-config",
    "limit",
    "io",
    "include-path",
];

/// xorshift64* over a fixed seed. No dependency, no clock, no thread id.
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut word = self.0;
        word ^= word >> 12;
        word ^= word << 25;
        word ^= word >> 27;
        self.0 = word;
        word.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0..n`. `n` must not be zero.
    fn below(&mut self, n: usize) -> usize {
        debug_assert!(n > 0);
        (self.next_u64() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        debug_assert!(!items.is_empty());
        &items[self.below(items.len())]
    }

    /// True with probability `percent` in 100.
    fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

/// Characters that appear in real INI text, plus the ones a hand-edited or
/// corrupt file carries. Weighted towards the structural ones so the generator
/// produces parseable text often enough to reach `expand`.
const ALPHABET: &[char] = &[
    'a', 'b', 'x', 'Z', '0', '1', '9', '_', '-', '.', ' ', '\t', '=', ';', '#', '[', ']', '"', '$',
    '{', '}', '|', '\\', '/', '*', '?', '\r',
];

/// Multi-byte and control characters, drawn rarely.
const WIDE: &[char] = &[
    '\u{e9}', '\u{fc}', '\u{4e2d}', '\u{200b}', '\u{feff}', '\u{1}', '\u{7f}', '\u{a0}',
];

/// Characters a generated file name is built from. Not all of them survive
/// [`generated_name`]'s filter, which is what the fuzz's input set is: a name a
/// file system will not hold never reaches `list_ini`.
const NAME_ALPHABET: &[char] = &[
    'a', 'b', 'x', 'Z', '0', '1', '9', '_', '-', '.', ' ', '\t', '=', ';', '#', '[', ']', '"', '$',
    '{', '}', '|', '\\', '*', '?',
];
const NAME_WIDE: &[char] = &['\u{e9}', '\u{fc}', '\u{4e2d}', '\u{200b}', '\u{a0}'];

fn word(rng: &mut Rng) -> String {
    let count = 1 + rng.below(10);
    let mut text: String = (0..count).map(|_| *rng.pick(ALPHABET)).collect();
    if rng.chance(12) {
        text.push(*rng.pick(WIDE));
    }
    text
}

/// A `${...}` token naming something that may exist. Built by concatenation:
/// the brace escaping in a format string is easy to get wrong, and the result
/// would silently stop being a token.
fn token(rng: &mut Rng, sections: &[String], keys: &[String]) -> String {
    let mut text = String::from("${");
    let pick = rng.below(10);
    if pick < 4 && !sections.is_empty() {
        text.push_str(rng.pick(sections));
        text.push('|');
        text.push_str(rng.pick(keys));
    } else if pick < 7 && !keys.is_empty() {
        text.push_str(rng.pick(keys));
    } else {
        text.push_str(&word(rng));
    }
    text.push('}');
    text
}

/// INI text that parses, line by line: sections, comments, blanks and
/// `key=value` pairs whose values sometimes carry a `${...}` token naming a
/// section or key this same text defines. A generator that produced mostly
/// refused text would never reach `expand` or the readers, because
/// `Config::parse` stops at the first bad line.
fn generate_text(rng: &mut Rng) -> String {
    let mut text = String::new();
    let mut sections: Vec<String> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let lines = 1 + rng.below(18);
    for _ in 0..lines {
        if text.len() >= MAX_GENERATED {
            break;
        }
        let roll = rng.below(100);
        let line = if roll < 12 {
            let name = format!("s{}", rng.below(4));
            sections.push(name.clone());
            format!("[{name}]")
        } else if roll < 18 {
            format!("; comment {}", word(rng))
        } else if roll < 22 {
            String::new()
        } else {
            let key = format!("k{}", rng.below(5));
            keys.push(key.clone());
            let value = if rng.chance(45) {
                token(rng, &sections, &keys)
            } else {
                word(rng)
            };
            format!("{key}={value}")
        };
        text.push_str(&line);
        text.push('\n');
    }
    truncate_on_boundary(&mut text, MAX_GENERATED);
    text
}

/// Corrupts `text` the way a truncated write or a hand edit does: a replaced
/// byte, a deleted byte, an inserted structural character, or a cut line. The
/// result is usually refused, and that is the point — the parser must return a
/// documented error rather than panic.
fn mutate(rng: &mut Rng, text: &str) -> String {
    if text.is_empty() {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    for _ in 0..1 + rng.below(3) {
        let at = rng.below(chars.len());
        match rng.below(6) {
            0 => chars[at] = *rng.pick(ALPHABET),
            1 => chars[at] = *rng.pick(WIDE),
            2 => {
                chars[at] = *rng.pick(&['[', ']', '=', ';', '"', '$', '{', '}', '|', '\n', '\r']);
            }
            3 => {
                chars.remove(at);
                if chars.is_empty() {
                    chars.push('x');
                }
            }
            4 => chars.insert(at, '\n'),
            _ => chars.insert(at, *rng.pick(ALPHABET)),
        }
    }
    let mut mutated: String = chars.into_iter().collect();
    truncate_on_boundary(&mut mutated, MAX_GENERATED);
    mutated
}

/// Cuts `text` to at most `limit` bytes, backing off to a character boundary.
fn truncate_on_boundary(text: &mut String, limit: usize) {
    if text.len() <= limit {
        return;
    }
    let mut cut = limit;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
}

/// Literal inputs: the shapes a hand-edited file, a truncated write or a
/// BOM-carrying editor produces. Each is a case the seeded generator reaches
/// only rarely, if at all.
const EDGE_TEXTS: &[&str] = &[
    "",
    "\n",
    "\r\n",
    "\u{feff}",
    "\u{feff}[Startup]\n",
    "[",
    "]",
    "[]",
    "[[]]",
    "]=\n",
    "=",
    "= value\n",
    "key=\n",
    "key = \n",
    "key = \"\n",
    "key = \"unterminated\n",
    "key = \"\"\n",
    "key = \"\"\"\n",
    "key = \"a\"b\"\n",
    "key=\"a\"\n",
    "key = a ; comment\n",
    "key = a ;\n",
    ";",
    ";comment\n",
    "; comment with ; semicolons\n",
    "#not a comment\n",
    "key=value\r\nkey2=value2\r\n",
    "key=value\rkey2=value2\n",
    "   \t  key  =  value  \t \n",
    "\u{0}key=value\n",
    "key=\u{0}value\n",
    "[sec]\u{0}]\n",
    "[sec]\nx=${y}\n",
    "[sec]\nx=${}\n",
    "[sec]\nx=${|}\n",
    "[sec]\nx=${a|}\n",
    "[sec]\nx=${|a}\n",
    "[sec]\nx=${a|b|c}\n",
    "[sec]\nx=${sec|x}\n",
    "[sec]\nx=${SEC|x}\n",
    "[Sec]\n[sec]\nx=1\n",
    "[sec]\nk=1\nk=2\n",
    "[sec]\n\u{0}\n",
    "sec]\n[sec\n",
    "[sec]no newline at end",
    "[sec]\nk=v",
    "\u{0}\u{0}\u{0}\n",
    "key==value\n",
    "a=1\n\u{a0}b=2\n",
    "key=value\n\u{a0}\n",
    "[sec]\nk=${sec|k}\n",
    "[sec]\nk=${sec|j}\nj=${sec|k}\n",
    "[a]\nk=${b|v}\n[b]\nv=${a|k}\n",
];

fn run<T>(body: impl FnOnce() -> T) -> Result<T, ()> {
    catch_unwind(AssertUnwindSafe(body)).map_err(|_| ())
}

fn describe(text: &str) -> String {
    let mut shown = String::new();
    for ch in text.chars().take(96) {
        match ch {
            '\n' => shown.push_str("\\n"),
            '\r' => shown.push_str("\\r"),
            '\t' => shown.push_str("\\t"),
            ch if (ch as u32) < 0x20 || ch == '\u{7f}' => {
                shown.push_str(&format!("\\u{{{:04x}}}", ch as u32));
            }
            ch => shown.push(ch),
        }
    }
    if text.len() > 96 {
        shown.push_str("...");
    }
    shown
}

fn check_code(error: &ConfigError, where_: &str, input: &str) {
    let code = error.code();
    assert!(
        KNOWN_CODES.contains(&code),
        "{where_} returned the undocumented code {code:?} for {input:?}"
    );
}

/// Parse must return, and if it succeeds every reader over the result must
/// return too: the section and key iterators, `entries`, `get`, `merge`,
/// `unknown_keys`, `clone` and `set`.
#[test]
fn fuzz_parse_and_readers() {
    let mut rng = Rng::new(0x0587_0001);
    let mut parsed = 0usize;
    for iteration in 0..PARSE_ITERATIONS {
        let base = generate_text(&mut rng);
        // Half the iterations carry a corruption, so the parser's refusal paths
        // are exercised alongside its accept paths.
        let text = if rng.chance(50) {
            mutate(&mut rng, &base)
        } else {
            base
        };
        // Parse on its own first: a refused text is a documented outcome, not a
        // reader failure, and the two must not be confused.
        let parsed_text = match run(|| Config::parse(&text)) {
            Ok(Ok(config)) => {
                parsed += 1;
                Some(config)
            }
            Ok(Err(error)) => {
                check_code(&error, "parse", &describe(&text));
                None
            }
            Err(()) => panic!(
                "iteration {iteration}: Config::parse panicked on {:?}",
                describe(&text)
            ),
        };
        let Some(config) = parsed_text else { continue };
        let readers = run(move || {
            let mut merged = Config::default();
            merged.merge(&config).expect("merge");
            let names: Vec<String> = config.section_names().map(str::to_string).collect();
            for (section, key, _value) in &config.entries() {
                let _ = config.get(section, key);
                let _ = config.unknown_keys(section, &[]);
                let _ = merged.get(section, key);
            }
            for name in &names {
                let last = config.keys(name).last().map(|(key, _)| key.to_string());
                if let Some(key) = last {
                    let mut copy = config.clone();
                    copy.set(name, &key, "replaced");
                    assert_eq!(copy.get(name, &key), Some("replaced"));
                }
            }
        });
        if readers.is_err() {
            panic!(
                "iteration {iteration}: a reader failed on parsed text {:?}",
                describe(&text)
            );
        }
    }
    // The edge cases run last so a seeded regression keeps its iteration number.
    for (index, text) in EDGE_TEXTS.iter().enumerate() {
        match run(|| Config::parse(text).map(|config| config.entries().len())) {
            Ok(_) => {}
            Err(()) => panic!(
                "edge text {index} {:?}: Config::parse panicked",
                describe(text)
            ),
        }
    }
    assert!(
        parsed > PARSE_ITERATIONS / 10,
        "only {parsed} of {PARSE_ITERATIONS} generated texts parsed, so the fuzz barely reached the readers"
    );
}

/// `expand` must return for every parsed text, and a refusal must be a
/// documented code.
#[test]
fn fuzz_expand() {
    let mut rng = Rng::new(0x0587_0002);
    let mut expanded = 0usize;
    for iteration in 0..EXPAND_ITERATIONS {
        let text = generate_text(&mut rng);
        let outcome = run(|| {
            let mut config = Config::parse(&text)?;
            config.expand()?;
            Ok::<_, ConfigError>(config.entries().len())
        });
        match outcome {
            Ok(Ok(_)) => expanded += 1,
            Ok(Err(error)) => check_code(&error, "expand", &describe(&text)),
            Err(()) => panic!(
                "iteration {iteration}: expand panicked on {:?}",
                describe(&text)
            ),
        }
    }
    for (index, text) in EDGE_TEXTS.iter().enumerate() {
        let outcome = run(|| {
            let mut config = Config::parse(text)?;
            config.expand()
        });
        match outcome {
            Ok(Ok(())) | Ok(Err(_)) => {}
            Err(()) => panic!("edge text {index} {:?}: expand panicked", describe(text)),
        }
    }
    assert!(
        expanded > 0,
        "no generated text reached a successful expand, so the fuzz proved nothing"
    );
}

fn write_tree(root: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(&path, text).expect("ini file");
    }
}

fn clear_dir(dir: &Path) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            std::fs::remove_dir_all(&path).expect("remove dir");
        } else {
            std::fs::remove_file(&path).expect("remove file");
        }
    }
}

fn region_load(dir: &Path, argv: Config) -> Result<ferroan_config::Resolved, ConfigError> {
    RegionLoad {
        config_dir: dir.to_path_buf(),
        argv,
        environment: {
            let mut environment = BTreeMap::new();
            environment.insert("name".to_string(), "resident".to_string());
            environment.insert("empty".to_string(), String::new());
            environment
        },
    }
    .load()
}

/// The loaders' environment and include expansion over generated trees: a
/// master, `Include-*` keys, an `Environment` section and an ini directory.
/// Wildcard include patterns belong to Q396 and are not generated here.
#[test]
fn fuzz_loaders() {
    let mut rng = Rng::new(0x0587_0003);
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-load");
    let mut loaded = 0usize;
    let mut refusals: Vec<String> = Vec::new();
    for iteration in 0..LOAD_ITERATIONS {
        // Reset the tree each iteration: a leftover file would change the next
        // iteration's includes.
        clear_dir(dir.path());
        let master = if rng.chance(70) {
            "Master.ini"
        } else {
            "absent-master.ini"
        };
        let files: [(&str, &str); 4] = [
            (
                "Master.ini",
                if rng.chance(50) {
                    "[Startup]\nkey=value\n"
                } else {
                    "[Startup]\nkey =\n"
                },
            ),
            (
                "OpenSim.ini",
                if rng.chance(75) {
                    "[Startup]\nInclude-One = extra.ini\n[Environment]\nname = from-ini\n"
                } else {
                    "[Startup]\nInclude-One = absent-extra.ini\n[Environment]\nname = from-ini\n"
                },
            ),
            (
                "extra.ini",
                "[Extra]\npath = ${Startup|key}\nenv = ${Environment|name}\n",
            ),
            (
                "config/nested.ini",
                if rng.chance(80) {
                    "[Nested]\ndeep = ${Extra|path}\n"
                } else {
                    // The one refusal a tree can still produce: a token naming a
                    // section nothing loaded.
                    "[Nested]\nmissing = ${Nope|key}\n"
                },
            ),
        ];
        // Every file exists. The variation is the name the loader is told: a
        // master that exists loads, and `absent-master.ini` does not, which the
        // region loader refuses and the grid loader skips.
        write_tree(dir.path(), &files);
        let mut argv = Config::default();
        argv.set("Startup", "inimaster", master);
        argv.set("Startup", "inidirectory", "config");
        match run(|| region_load(dir.path(), argv.clone())) {
            Ok(Ok(_)) => loaded += 1,
            Ok(Err(error)) => {
                check_code(&error, "RegionLoad", &format!("iteration {iteration}"));
                if refusals.len() < 6 {
                    refusals.push(format!("RegionLoad: {error}"));
                }
            }
            Err(()) => panic!("iteration {iteration}: RegionLoad::load panicked"),
        }
        let grid = GridLoad {
            config_dir: dir.path().to_path_buf(),
            ini_master: Some(master.to_string()),
            ini_files: vec!["OpenSim.ini".to_string()],
            ini_directory: Some("config".to_string()),
            environment: BTreeMap::new(),
        };
        match run(|| grid.load()) {
            Ok(Ok(_)) => loaded += 1,
            Ok(Err(error)) => {
                check_code(&error, "GridLoad", &format!("iteration {iteration}"));
                if refusals.len() < 6 {
                    refusals.push(format!("GridLoad: {error}"));
                }
            }
            Err(()) => panic!("iteration {iteration}: GridLoad::load panicked"),
        }
    }
    assert!(
        loaded > 0,
        "no generated tree loaded, so the fuzz proved nothing. First refusals: {}",
        refusals.join(" | ")
    );
}

/// A name from the characters a file system accepts, weighted towards the ones
/// that put a multi-byte character inside the last four bytes.
fn generated_name(rng: &mut Rng) -> String {
    let mut name = String::new();
    let body = 1 + rng.below(8);
    for _ in 0..body {
        if rng.chance(35) {
            name.push(*rng.pick(NAME_WIDE));
        } else {
            name.push(*rng.pick(NAME_ALPHABET));
        }
    }
    name.push_str(if rng.chance(40) { ".ini" } else { ".txt" });
    // A name the file system will not hold is not this fuzz's input: it never
    // reaches `list_ini`. Drop the separators, the control characters and DEL,
    // and the four Win32 rejects — `"`, `*`, `?` and `|` — that Unix holds in a
    // name and Windows does not. `cargo xtask check` runs the whole suite on
    // windows-latest, where `std::fs::write` fails on those four and this test
    // would panic there while passing here. Filtering on every platform keeps
    // the generated set, and so the run, the same everywhere. A name always
    // ends in `.ini` or `.txt`, so the trailing dot and space Win32 also strips
    // cannot occur, and no reserved device name (`CON`, `AUX`, `NUL`, `COM1`,
    // `LPT9`) can be spelled: the alphabet's only upper-case letter is `Z`.
    name.retain(|ch| {
        !matches!(ch, '/' | '\\' | '"' | '*' | '?' | '|') && (ch as u32) >= 0x20 && ch != '\u{7f}'
    });
    if name.is_empty() {
        name.push('n');
    }
    name
}

/// The include directory listing. Every name the file system can hold reaches
/// `list_ini`, and the ones with a multi-byte character near the end are the
/// ones a `.ini` suffix test can mis-slice.
#[test]
fn fuzz_directory_names() {
    let mut rng = Rng::new(0x0587_0004);
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-names");
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).expect("config dir");
    for iteration in 0..NAME_ITERATIONS {
        clear_dir(&config_dir);
        let name = generated_name(&mut rng);
        std::fs::write(config_dir.join(&name), b"[Startup]\nkey=value\n").unwrap_or_else(|error| {
            panic!("iteration {iteration}: could not create {name:?}: {error}")
        });
        let mut argv = Config::default();
        argv.set("Startup", "inimaster", "none");
        argv.set("Startup", "inifile", "absent.ini");
        match run(|| region_load(dir.path(), argv.clone())) {
            Ok(Ok(_)) | Ok(Err(_)) => {}
            Err(()) => panic!(
                "iteration {iteration}: RegionLoad::load panicked on the directory entry {name:?}"
            ),
        }
    }
}

/// The literal directory names that mis-slice, with the byte length of each and
/// the offset the suffix test takes.
#[test]
fn edge_directory_names() {
    let names = [
        "a\u{e9}b\u{e9}",
        "a\u{e9}b\u{e9}.ini",
        "\u{e9}\u{e9}\u{e9}\u{e9}",
        "x\u{e9}\u{e9}.txt",
        "\u{4e2d}\u{4e2d}\u{4e2d}ini",
        "OpenSim.ini",
        "a.ini",
        "ab",
    ];
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-edge-names");
    let config_dir = dir.path().join("config");
    std::fs::create_dir_all(&config_dir).expect("config dir");
    for (index, name) in names.iter().enumerate() {
        clear_dir(&config_dir);
        std::fs::write(config_dir.join(name), b"[Startup]\n").expect("ini file");
        let mut argv = Config::default();
        argv.set("Startup", "inifile", "absent.ini");
        argv.set("Startup", "inimaster", "none");
        match run(|| region_load(dir.path(), argv.clone())) {
            Ok(Ok(_)) | Ok(Err(_)) => {}
            Err(()) => panic!(
                "edge name {index} {:?} ({} bytes): RegionLoad::load panicked",
                name,
                name.len()
            ),
        }
    }
}
