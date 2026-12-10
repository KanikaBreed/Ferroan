// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Deterministic bounded fuzz of the Robust request layer (Q583).
//!
//! The targets are the entry points a Robust handler reaches from outside:
//! [`parse_query_string`] and its byte- and list-limited forms over an
//! `application/x-www-form-urlencoded` body, [`url_decode`], the two builders
//! ([`build_query_string`], [`build_xml_response`]), [`parse_xml_response`]
//! over a `text/xml` reply, and [`FormBody`] over a request body with a
//! [`BodyLimit`] installed. No socket is opened: `FormBody` is driven through
//! `FromRequest` on a request built here, and [`read_body`] over an in-memory
//! body.
//!
//! Every input comes from a fixed seed at a fixed iteration count, so a
//! failure names the seed and the iteration that produced it. The campaign
//! bounds itself three ways and each test asserts its own:
//!
//! * **time** — one family's whole campaign runs inside [`CAMPAIGN_BUDGET`];
//! * **input size** — no generated body or document is larger than
//!   [`MAX_INPUT`], except the deep family, which is bounded by its depth and
//!   stays far under `http.xml-chars`;
//! * **output size** — a parsed map stores no more entries than its input can
//!   hold elements, and a built query or document stays inside a multiple of
//!   the bytes it was built from.
//!
//! The contract is the one AGENTS.md section 6 sets: structured results for
//! everything from outside, and no panic, hang, unbounded allocation or
//! unbounded loop on any input. A result is accepted only as `Ok` or as the
//! structured refusal the module documents, so a new error variant, a panic
//! and an abort all fail here.
//!
//! Fidelity of the accepted bytes is not this file's job; that is
//! `oracle_fixtures.rs`, against the `fixtures/http` documents the pin
//! produced.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{FromRequest, Request};
use ferroan_http::{
    BodyLimit, Field, FieldMap, FormBody, HttpError, MAX_FIELDS, MAX_QUERY_BYTES, MAX_XML_CHARS,
    MAX_XML_DEPTH, build_query_string, build_xml_response, parse_query_string,
    parse_query_string_limited, parse_query_with_list_limit, parse_xml_response,
    parse_xml_response_limited, read_body, url_decode,
};

/// Seeds of the campaign. Each family runs every seed, so a regression that
/// depends on one input is reported with the seed that generated it.
const SEEDS: [u64; 6] = [
    0x0583_0000_0000_0001,
    0x0583_0000_0000_0002,
    0x0583_0000_0000_0003,
    0xdead_beef_0000_0004,
    0x0583_0000_0000_0005,
    0x0583_0000_0000_0006,
];

/// Iterations per family per seed.
const FORM_ITERATIONS: usize = 384;
const XML_ITERATIONS: usize = 384;
const MAP_ITERATIONS: usize = 192;
const BODY_ITERATIONS: usize = 48;

/// The largest generated form body or XML document, in bytes. The deep family
/// is bounded by its depth instead.
const MAX_INPUT: usize = 8 * 1024;

/// The wall-clock bound one family's campaign may take. The whole file runs in
/// a few seconds in debug on the build host; the bound is a regression signal
/// for a hang, not a performance target.
const CAMPAIGN_BUDGET: Duration = Duration::from_secs(120);

/// The deepest nesting the random documents reach: past `MAX_XML_DEPTH`, so
/// the depth refusal is exercised, and far below the stack a process has.
const RANDOM_DEPTH: usize = MAX_XML_DEPTH * 4;

/// The deepest nesting the dedicated deep family reaches, past the depth at
/// which the unfixed scanner aborted the process (quoted in
/// `deep_nesting_is_refused_rather_than_followed`).
const DEEP_DEPTH: usize = 20_000;

/// `query.rs` keeps the built query inside two mebibytes and reports the
/// refusal. The test does not import the constant; it states the number the
/// crate documents and checks the built text against it.
const BUILT_QUERY_BUDGET: usize = 2 * 1024 * 1024;

// ---------------------------------------------------------------------------
// The generator
// ---------------------------------------------------------------------------

/// splitmix64. Deterministic across hosts and Rust versions: no hash seed and
/// no platform randomness, so a failure reproduces from the seed alone.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        if limit == 0 {
            return 0;
        }
        (self.next_u64() % limit as u64) as usize
    }

    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        choices[self.below(choices.len())]
    }

    /// A run of one randomly chosen character, one to sixty-four of them.
    fn run(&mut self) -> String {
        let ch = match self.below(6) {
            0 => 'a',
            1 => '0',
            2 => ' ',
            3 => '%',
            4 => 'é',
            _ => '🦊',
        };
        std::iter::repeat_n(ch, 1 + self.below(64)).collect()
    }

    /// A run of random bytes from a URL-ish alphabet, as a lossy string.
    fn noise(&mut self) -> String {
        const ALPHABET: &[u8] =
            b"abcXYZ019_-.,~*!()$&=+%;:/?#[]@^|`'\"<>{}\t\r\n \xe9\x80\x80\xfe\xff";
        let count = 1 + self.below(64);
        let bytes: Vec<u8> = (0..count)
            .map(|_| ALPHABET[self.below(ALPHABET.len())])
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Pieces a form body is assembled from: separators, the escapes `UrlDecode`
/// understands, the ones it does not, list suffixes, and characters that are
/// neither ASCII nor a valid XML name.
const FORM_PIECES: &[&str] = &[
    "a",
    "b",
    "c",
    "METHOD",
    "PRINCIPAL",
    "uuids",
    "=",
    "&",
    "+",
    "%",
    "%2",
    "%20",
    "%25",
    "%zz",
    "%u00",
    "%u0041",
    "%uFFFF",
    "%u0000",
    "%uZZZZ",
    "%u",
    "[]",
    "a[]",
    "b[]",
    "uuids[]",
    "[]=x",
    "%5B%5D",
    "%5b%5d",
    " ",
    "\t",
    "\n",
    "\r",
    "é",
    "🦊",
    "\u{200B}",
    "0",
    "1",
    "-",
    "_",
    ".",
    "!",
    "'",
    "(",
    ")",
    "&amp;",
    "&#65;",
    ";",
    "<",
    ">",
    "\"",
    "/",
    "?",
    "#",
    "[",
    "]",
    "{",
    "}",
    "|",
    "\\",
    "^",
    "~",
    "`",
    "*",
    ":",
    "@",
    "$",
    ",",
];

/// Pieces an XML document is assembled from: the tags the scanner and the
/// reader recognise, the character data, comment and processing-instruction
/// forms, the entities, and the near-miss each of those has.
const XML_PIECES: &[&str] = &[
    "<",
    ">",
    "</",
    "<a>",
    "</a>",
    "<a ",
    "<a/>",
    "type=",
    "=",
    "\"List\"",
    "\"",
    "'",
    " ",
    "\n",
    "\t",
    "<ServerResponse>",
    "</ServerResponse>",
    "<ServerResponse/>",
    "<![CDATA[",
    "]]>",
    "<!--",
    "-->",
    "<?",
    "?>",
    "<!DOCTYPE",
    "&amp;",
    "&lt;",
    "&gt;",
    "&quot;",
    "&apos;",
    "&#65;",
    "&#x41;",
    "&#x110000;",
    "&#0;",
    "&#xZZ;",
    "&#;",
    "&zz;",
    "&",
    ";",
    "#",
    "!",
    "-",
    "?",
    "xml",
    "version",
    "encoding",
    "utf-8",
    "0",
    "9",
    "_x0041_",
    "_xZZZZ_",
    "_x0020_",
    "é",
    "🦊",
    "<m type=\"List\">",
    "</m>",
    "<z>1</z>",
    "<k/>",
    "<k></k>",
];

/// One random form body, at most `MAX_INPUT` bytes.
fn random_form(rng: &mut Rng) -> String {
    let mut out = String::new();
    while out.len() < MAX_INPUT {
        let piece = match rng.below(10) {
            0..=5 => rng.pick(FORM_PIECES).to_string(),
            6 => rng.run(),
            7 => rng.noise(),
            8 => "%".to_string(),
            _ => String::new(),
        };
        if out.len() + piece.len() > MAX_INPUT {
            break;
        }
        out.push_str(&piece);
    }
    out
}

/// One random document, at most `MAX_INPUT` bytes, with nesting no deeper than
/// `RANDOM_DEPTH`.
fn random_xml(rng: &mut Rng) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    while out.len() < MAX_INPUT {
        let piece = if depth > 0 && rng.below(4) == 0 {
            depth -= 1;
            "</a>".to_string()
        } else {
            match rng.below(10) {
                0..=5 => rng.pick(XML_PIECES).to_string(),
                6 => rng.run(),
                7 => rng.noise(),
                8 => {
                    depth = (depth + 1).min(RANDOM_DEPTH);
                    "<a>".to_string()
                }
                _ => String::new(),
            }
        };
        if out.len() + piece.len() > MAX_INPUT {
            break;
        }
        out.push_str(&piece);
    }
    out
}

/// A well-formed `<ServerResponse>` document with random children, so the
/// reader's own paths are exercised and not only its refusals. `depth` is the
/// nesting the document reaches; the children, the text, the entity forms and
/// the whitespace around them are random.
fn structured_xml(rng: &mut Rng, depth: usize) -> String {
    let mut out = String::new();
    if rng.below(3) == 0 {
        out.push_str("<?xml version=\"1.0\"?>");
    }
    if rng.below(4) == 0 {
        out.push_str("<!-- a comment -->");
    }
    out.push_str("<ServerResponse>");
    if rng.below(2) == 0 {
        // A chain that reaches the depth the caller asked for, so the reader's
        // own bound is exercised at real depths and not only at depth one.
        write_chain(rng, &mut out, depth);
    } else {
        write_children(rng, &mut out, depth);
    }
    out.push_str("</ServerResponse>");
    if rng.below(6) == 0 {
        // Whatever follows the root is not read.
        out.push_str(rng.pick(XML_PIECES));
    }
    out
}

/// `depth` nested `type="List"` elements with random names and one random
/// leaf, closed again. Each name is distinct, so every level is stored.
fn write_chain(rng: &mut Rng, out: &mut String, depth: usize) {
    for level in 0..depth {
        out.push_str(&format!("<n{level} type=\"List\">"));
    }
    out.push_str(&format!("<leaf>{}</leaf>", safe_text(rng)));
    for level in (0..depth).rev() {
        out.push_str(&format!("</n{level}>"));
    }
}

fn write_children(rng: &mut Rng, out: &mut String, depth: usize) {
    let count = 1 + rng.below(6);
    for position in 0..count {
        if rng.below(4) == 0 {
            out.push_str(rng.pick(&[" ", "\n", "\t", ""]));
        }
        // A distinct name per child, so the reader stores every one of them
        // instead of collapsing repeats.
        let name = format!("{}{position}", rng.pick(MAP_KEYS));
        if name.is_empty() {
            // An empty element name is a refusal, not a document.
            out.push_str("<>1</>");
            continue;
        }
        match rng.below(8) {
            0 if depth > 0 => {
                out.push_str(&format!("<{name} type=\"List\">"));
                write_children(rng, out, depth - 1);
                out.push_str(&format!("</{name}>"));
            }
            1 if depth > 0 => {
                out.push_str(&format!("<{name} type=\"List\"/>"));
            }
            2 => {
                out.push_str(&format!(
                    "<{name}><![CDATA[{text}]]></{name}>",
                    text = cdata_text(rng)
                ));
            }
            3 => {
                out.push_str(&format!(
                    "<{name}>{entity}</{name}>",
                    entity = entity_text(rng)
                ));
            }
            4 => {
                out.push_str(&format!(
                    "<{name}><!-- inner -->{text}</{name}>",
                    text = safe_text(rng)
                ));
            }
            5 => {
                out.push_str(&format!("<{name} />"));
            }
            6 => {
                out.push_str(&format!("<{name} type=\"Foo\">{}</{name}>", safe_text(rng)));
            }
            _ => {
                out.push_str(&format!("<{name}>{}</{name}>", safe_text(rng)));
            }
        }
    }
}

/// Text an XML writer accepts and a reader returns unchanged: no control
/// character, no raw `<`, `>` or `&`, and no carriage return, which the reader
/// normalises.
fn safe_text(rng: &mut Rng) -> String {
    let mut out = String::new();
    while out.len() < 48 {
        let piece = match rng.below(6) {
            0..=2 => rng.pick(VISIBLE_PIECES).to_string(),
            3 => rng.run(),
            4 => rng.pick(MAP_KEYS).to_string(),
            _ => String::new(),
        };
        if out.len() + piece.len() > 48 {
            break;
        }
        out.push_str(&piece);
    }
    out
}

/// Character data, which may hold anything but `]]>`.
fn cdata_text(rng: &mut Rng) -> String {
    let mut out = safe_text(rng);
    if rng.below(3) == 0 {
        out.push_str("]]>");
    }
    out
}

/// One character reference or named entity, well formed or not.
fn entity_text(rng: &mut Rng) -> String {
    match rng.below(8) {
        0 => "&amp;".to_string(),
        1 => "&#65;".to_string(),
        2 => "&#x41;".to_string(),
        3 => "&#x1F600;".to_string(),
        4 => "&#x110000;".to_string(),
        5 => "&#0;".to_string(),
        6 => "&zz;".to_string(),
        _ => "&".to_string(),
    }
}

/// Pieces that are always valid XML character data.
const VISIBLE_PIECES: &[&str] = &[
    "a", "b", "hello", "world", "Success", "true", "0", "1", "-1", " ", "-", "_", ".", "!", "'",
    "(", ")", "é", "🦊", "\u{200B}", "Malmö", "/", ":", "@", "$", ",", "?", "#", "[", "]", "{",
    "}", "|", "^", "~", "`", "*", "+", "=", ";", "%", "\"",
];

/// `depth` nested plain elements with no `ServerResponse` anywhere. The
/// scanner has to skip each one, and skipping is what recursed.
fn deep_without_a_response(depth: usize) -> String {
    let mut out = String::with_capacity(depth * 7);
    for _ in 0..depth {
        out.push_str("<a>");
    }
    for _ in 0..depth {
        out.push_str("</a>");
    }
    out
}

/// `depth` nested `type="List"` elements under a `ServerResponse`. This is the
/// nesting the reader's own bound covers.
fn deep_list_under_a_response(depth: usize) -> String {
    let mut out = String::from("<ServerResponse>");
    for index in 0..depth {
        out.push_str(&format!("<m{index} type=\"List\">"));
    }
    out.push_str("<z>1</z>");
    for index in (0..depth).rev() {
        out.push_str(&format!("</m{index}>"));
    }
    out.push_str("</ServerResponse>");
    out
}

/// A `ServerResponse` buried under `depth` elements the scanner skips first.
fn deep_response_under_wrappers(depth: usize) -> String {
    let mut out = String::with_capacity(depth * 11);
    for _ in 0..depth {
        out.push_str("<wrap>");
    }
    out.push_str("<ServerResponse><z>1</z></ServerResponse>");
    for _ in 0..depth {
        out.push_str("</wrap>");
    }
    out
}

/// Keys the builders have to survive: valid names, names that need escaping,
/// names that are not valid at all, and the empty key.
const MAP_KEYS: &[&str] = &[
    "a",
    "Success",
    "Message",
    "friend0",
    "",
    "a b",
    "a:b",
    "1abc",
    "xml",
    "_x0020_",
    "_xZZZZ_",
    "café",
    "🦊",
    "a-b_c.d",
    "é",
    "A",
    "\t",
    " ",
    "&",
    "<",
    ">",
    "\"",
    "'",
    "/",
    "\\",
    "%",
    "+",
    "=",
    "[",
    "]",
    "\u{200B}",
    "0123456789",
];

/// A value's text, including the control characters an XML writer refuses.
fn random_text(rng: &mut Rng) -> String {
    let mut out = String::new();
    while out.len() < 64 {
        let piece = match rng.below(8) {
            0..=3 => rng.pick(FORM_PIECES).to_string(),
            4 => rng.run(),
            5 => rng.noise(),
            6 => {
                char::from_u32(rng.below(0x20) as u32).map_or_else(|| 'a'.to_string(), String::from)
            }
            _ => String::new(),
        };
        if out.len() + piece.len() > 64 {
            break;
        }
        out.push_str(&piece);
    }
    out
}

fn random_field(rng: &mut Rng, depth: usize) -> Field {
    match rng.below(12) {
        0 => Field::Bool(rng.below(2) == 0),
        1 => Field::Int(rng.next_u64() as i32),
        2 => Field::Uuid(format!(
            "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
            rng.next_u64(),
            rng.below(0x10_0000),
            rng.below(0x10_0000),
            rng.below(0x10_0000),
            rng.next_u64()
        )),
        3 => Field::Null,
        4 if depth > 0 => Field::Map(random_map(rng, depth - 1)),
        5 => Field::List((0..rng.below(8)).map(|_| random_text(rng)).collect()),
        _ => Field::Str(random_text(rng)),
    }
}

fn random_map(rng: &mut Rng, depth: usize) -> FieldMap {
    let mut map = FieldMap::new();
    let count = rng.below(12);
    for _ in 0..count {
        let key = rng.pick(MAP_KEYS).to_string();
        if map.contains_key(&key) {
            continue;
        }
        map.insert(key, random_field(rng, depth));
    }
    map
}

fn map_content_bytes(map: &FieldMap) -> usize {
    let mut total = 0;
    for (key, value) in map {
        total += key.len();
        match value {
            Field::Str(text) | Field::Uuid(text) => total += text.len(),
            Field::List(items) => total += items.iter().map(String::len).sum::<usize>(),
            Field::Map(nested) => total += map_content_bytes(nested),
            Field::Null => {}
            Field::Bool(_) => total += 5,
            Field::Int(_) => total += 11,
        }
    }
    total
}

// ---------------------------------------------------------------------------
// The contract
// ---------------------------------------------------------------------------

/// What one family counted. Each test prints its own line, so a run leaves the
/// coverage it actually had rather than the coverage the loop intended.
#[derive(Default, Debug)]
struct Tally {
    parsed: usize,
    refused: usize,
    most_entries: usize,
    longest_input: usize,
    longest_built: usize,
}

impl Tally {
    fn note(&mut self, input_len: usize, entries: usize, built: usize) {
        self.longest_input = self.longest_input.max(input_len);
        self.most_entries = self.most_entries.max(entries);
        self.longest_built = self.longest_built.max(built);
    }

    fn line(&self, family: &str) -> String {
        format!(
            "{family}: parsed={} refused={} most-entries={} longest-input={} longest-built={}",
            self.parsed, self.refused, self.most_entries, self.longest_input, self.longest_built
        )
    }
}

/// The only refusal a form or XML entry point may return. A new variant, a
/// panic and an abort all fail here.
fn is_structured_refusal(error: &HttpError) -> bool {
    matches!(error, HttpError::Limit { .. })
}

/// A parsed form body stores no more fields than the bytes it came from can
/// hold terms for: every field costs at least one byte of the body.
fn assert_form_result(result: &Result<FieldMap, HttpError>, body: &str, tally: &mut Tally) {
    match result {
        Ok(map) => {
            tally.parsed += 1;
            assert!(
                map.len() <= body.len(),
                "a {}-byte body stored {} fields",
                body.len(),
                map.len()
            );
            tally.note(body.len(), map.len(), 0);
        }
        Err(error) => {
            tally.refused += 1;
            assert!(
                is_structured_refusal(error),
                "a {}-byte body was refused with {error:?}",
                body.len()
            );
        }
    }
}

/// A parsed document stores no more entries than its bytes can hold elements
/// for. The cheapest element is `<a/>`, four bytes.
fn assert_xml_result(result: &Result<FieldMap, HttpError>, doc: &str, tally: &mut Tally) {
    match result {
        Ok(map) => {
            tally.parsed += 1;
            assert!(
                map.len() * 4 <= doc.len() + 4,
                "a {}-byte document stored {} entries",
                doc.len(),
                map.len()
            );
            tally.note(doc.len(), map.len(), 0);
        }
        Err(error) => {
            tally.refused += 1;
            assert!(
                is_structured_refusal(error),
                "a {}-byte document was refused with {error:?}",
                doc.len()
            );
        }
    }
}

fn check_campaign(start: Instant, family: &str, seed_index: usize) {
    assert!(
        start.elapsed() < CAMPAIGN_BUDGET,
        "the {family} campaign took {} after seed index {seed_index}",
        start.elapsed().as_secs()
    );
}

// ---------------------------------------------------------------------------
// The families
// ---------------------------------------------------------------------------

#[test]
fn form_bodies_never_panic_and_never_store_more_than_they_hold() {
    let start = Instant::now();
    let mut tally = Tally::default();
    for (seed_index, seed) in SEEDS.iter().enumerate() {
        for iteration in 0..FORM_ITERATIONS {
            let mut rng = Rng(seed ^ (iteration as u64));
            let body = random_form(&mut rng);
            let result = parse_query_string(&body);
            assert_form_result(&result, &body, &mut tally);
            if let Ok(map) = &result {
                // Rebuilding a parsed body and parsing it again has to land on
                // the same map. A refusal there is the byte limit and is
                // allowed, because encoding can triple a raw body.
                match build_query_string(map) {
                    Ok(text) => {
                        tally.note(body.len(), map.len(), text.len());
                        assert!(
                            text.len() <= BUILT_QUERY_BUDGET + 3 * MAX_INPUT,
                            "seed {seed} iteration {iteration} built {} bytes",
                            text.len()
                        );
                        let again = parse_query_string(&text);
                        assert_form_result(&again, &text, &mut tally);
                        match &again {
                            Ok(parsed) => assert_eq!(
                                parsed, map,
                                "seed {seed} iteration {iteration} did not reach a fixed point"
                            ),
                            Err(error) => panic!(
                                "seed {seed} iteration {iteration}: the rebuilt body was refused with {error:?}"
                            ),
                        }
                    }
                    Err(error) => {
                        assert!(
                            is_structured_refusal(&error) || matches!(error, HttpError::Query(_)),
                            "seed {seed} iteration {iteration} built with {error:?}"
                        );
                    }
                }
            }
            // The same body through the limited entry points.
            let _ = parse_query_string_limited(&body, MAX_QUERY_BYTES, MAX_FIELDS);
            let _ = parse_query_with_list_limit(&body, "uuids", 4096, "http.list-items");
            let _ = url_decode(&body);
        }
        check_campaign(start, "form", seed_index);
    }
    println!("{}", tally.line("form"));
}

#[test]
fn xml_documents_never_panic_and_never_store_more_than_they_hold() {
    let start = Instant::now();
    let mut tally = Tally::default();
    let mut soup = 0usize;
    let mut built_from_a_parsed_document = 0usize;
    for (seed_index, seed) in SEEDS.iter().enumerate() {
        for iteration in 0..XML_ITERATIONS {
            let mut rng = Rng(seed ^ (iteration as u64));
            // Half the campaign is token soup, which mostly lands on a
            // refusal; half is a well-formed document with random children,
            // which lands in the reader.
            let doc = if iteration % 2 == 0 {
                random_xml(&mut rng)
            } else {
                soup += 1;
                let depth = rng.below(RANDOM_DEPTH) + 1;
                structured_xml(&mut rng, depth)
            };
            let result = parse_xml_response(&doc);
            assert_xml_result(&result, &doc, &mut tally);
            if let Ok(map) = &result {
                match build_xml_response(map) {
                    Ok(text) => {
                        built_from_a_parsed_document += 1;
                        tally.note(doc.len(), map.len(), text.len());
                        // Every `&` becomes `&amp;`, every character that is
                        // not a name character becomes `_xHHHH_`, and every
                        // entry costs its open and close tag.
                        let slack = 8 * doc.len() + 64 * map.len() + 64;
                        assert!(
                            text.len() <= slack,
                            "seed {seed} iteration {iteration} built {} bytes of xml from {} bytes",
                            text.len(),
                            doc.len()
                        );
                        let again = parse_xml_response(&text);
                        assert_xml_result(&again, &text, &mut tally);
                    }
                    Err(error) => {
                        assert!(
                            matches!(error, HttpError::Xml(_) | HttpError::Limit { .. }),
                            "seed {seed} iteration {iteration} built with {error:?}"
                        );
                    }
                }
            }
            let _ = parse_xml_response_limited(&doc, MAX_XML_CHARS, MAX_XML_DEPTH);
            // A small character cap and a shallow depth cap take the same
            // document through the same refusals.
            let _ = parse_xml_response_limited(&doc, 64, MAX_XML_DEPTH);
            let _ = parse_xml_response_limited(&doc, MAX_XML_CHARS, 1);
        }
        check_campaign(start, "xml", seed_index);
    }
    println!(
        "{} structured={soup} rebuilt={built_from_a_parsed_document}",
        tally.line("xml")
    );
}

#[test]
fn maps_never_panic_the_builders() {
    let start = Instant::now();
    let mut tally = Tally::default();
    for (seed_index, seed) in SEEDS.iter().enumerate() {
        for iteration in 0..MAP_ITERATIONS {
            let mut rng = Rng(seed ^ (iteration as u64));
            let map = random_map(&mut rng, 4);
            let content = map_content_bytes(&map);
            match build_query_string(&map) {
                Ok(text) => {
                    tally.note(content, map.len(), text.len());
                    assert!(
                        text.len() <= BUILT_QUERY_BUDGET + 3 * content + 64,
                        "seed {seed} iteration {iteration} built {} bytes of query from {} bytes of map",
                        text.len(),
                        content
                    );
                }
                Err(error) => {
                    tally.refused += 1;
                    assert!(
                        is_structured_refusal(&error) || matches!(error, HttpError::Query(_)),
                        "seed {seed} iteration {iteration} built a query with {error:?}"
                    );
                }
            }
            match build_xml_response(&map) {
                Ok(text) => {
                    tally.note(content, map.len(), text.len());
                    assert!(
                        text.len() <= 8 * content + 64 * map.len() + 64,
                        "seed {seed} iteration {iteration} built {} bytes of xml from {} bytes of map",
                        text.len(),
                        content
                    );
                    // What the builder wrote is a document the parser accepts,
                    // and the parser stores no more of it than it holds bytes.
                    let parsed = parse_xml_response(&text);
                    assert_xml_result(&parsed, &text, &mut tally);
                    assert!(
                        parsed.is_ok(),
                        "seed {seed} iteration {iteration}: {parsed:?}"
                    );
                }
                Err(error) => {
                    tally.refused += 1;
                    assert!(
                        matches!(error, HttpError::Xml(_) | HttpError::Limit { .. }),
                        "seed {seed} iteration {iteration} built xml with {error:?}"
                    );
                }
            }
        }
        check_campaign(start, "map", seed_index);
    }
    println!("{}", tally.line("map"));
}

#[tokio::test]
async fn request_bodies_are_bounded_before_they_are_decoded() {
    let start = Instant::now();
    let mut tally = Tally::default();
    for (seed_index, seed) in SEEDS.iter().enumerate() {
        for iteration in 0..BODY_ITERATIONS {
            let mut rng = Rng(seed ^ (iteration as u64));
            let body = random_form(&mut rng);
            // The limit a route installs, and the two defaults: the byte cap a
            // form is parsed under and the character cap `FormBody` falls back
            // to when a route installs nothing.
            for limit in [1024usize, MAX_QUERY_BYTES, MAX_XML_CHARS] {
                let mut request = Request::builder()
                    .method("POST")
                    .uri("/friends")
                    .body(Body::from(body.clone()))
                    .unwrap();
                request.extensions_mut().insert(BodyLimit(limit));
                match FormBody::from_request(request, &()).await {
                    Ok(FormBody(map)) => {
                        tally.parsed += 1;
                        assert!(
                            map.len() <= body.len(),
                            "seed {seed} iteration {iteration} stored {} fields from {} bytes",
                            map.len(),
                            body.len()
                        );
                    }
                    Err(error) => {
                        tally.refused += 1;
                        assert!(
                            is_structured_refusal(&error),
                            "seed {seed} iteration {iteration} at limit {limit} was refused with {error:?}"
                        );
                    }
                }
            }
            // A body one byte over the installed limit is refused by the
            // reader itself, before any decoding, and the refusal names that
            // limit. The limit is small here so the campaign does not allocate
            // the fifty megabytes the module default would.
            let mut request = Request::builder()
                .method("POST")
                .uri("/friends")
                .body(Body::from(vec![b'x'; 65]))
                .unwrap();
            request.extensions_mut().insert(BodyLimit(64));
            let error = match FormBody::from_request(request, &()).await {
                Ok(_) => panic!(
                    "seed {seed} iteration {iteration}: a 65-byte body passed a 64-byte limit"
                ),
                Err(error) => error,
            };
            assert!(
                matches!(error, HttpError::Limit { limit: 64, .. }),
                "seed {seed} iteration {iteration}: {error:?}"
            );
            // `read_body` on its own, with no extractor in the way.
            assert!(
                read_body(Body::from(body.clone()), MAX_QUERY_BYTES)
                    .await
                    .is_ok(),
                "seed {seed} iteration {iteration}"
            );
            let refusal = read_body(Body::from(vec![b'x'; 65]), 64).await;
            assert!(
                matches!(refusal, Err(HttpError::Limit { limit: 64, .. })),
                "seed {seed} iteration {iteration}: {refusal:?}"
            );
        }
        check_campaign(start, "body", seed_index);
    }
    println!("{}", tally.line("body"));
}

#[test]
fn edge_case_inputs_are_refused_or_parsed_and_never_panic() {
    // The shapes a hand-written client or a truncated reply produces. Each one
    // is accepted as `Ok` or as the structured refusal; a panic, an abort and
    // any other variant fail here.
    let forms = [
        "",
        " ",
        "&",
        "=",
        "[]",
        "[]=x",
        "a[]",
        "a[]=",
        "a=&b",
        "a=1&",
        "&a=1",
        "%",
        "%2",
        "%zz",
        "%u",
        "%u00",
        "%uZZZZ",
        "%u0041",
        "%uFFFF",
        "%u0000",
        "+",
        "a=+",
        "a=%20",
        "a=é",
        "a=🦊",
        "a=\u{200B}",
        "a\tb=c",
        "a\nb=c",
        "a=b=c",
        "a=b&c=d",
        "METHOD=authenticate&PRINCIPAL=00000000-0000-0000-0000-000000000000",
        "uuids[]=&uuids[]=&uuids[]=",
        "a=_x0041_",
        "a=%C3",
        "a=%C3%",
        &"=".repeat(64),
        &"a".repeat(4096),
    ];
    for body in forms {
        let result = parse_query_string(body);
        match &result {
            Ok(map) => assert!(
                map.len() <= body.len(),
                "{body:?} stored {} fields",
                map.len()
            ),
            Err(error) => assert!(
                is_structured_refusal(error),
                "{body:?} was refused with {error:?}"
            ),
        }
        // The same body through the limited entry points, with a cap the body
        // can reach, so the refusal paths run on real input.
        for max_bytes in [0usize, 1, body.len()] {
            let limited = parse_query_string_limited(body, max_bytes, MAX_FIELDS);
            if let Err(error) = &limited {
                assert!(is_structured_refusal(error), "{body:?} limited: {error:?}");
            }
        }
        for maximum in [0usize, 1] {
            let listed = parse_query_with_list_limit(body, "uuids", maximum, "http.list-items");
            if let Err(error) = &listed {
                assert!(is_structured_refusal(error), "{body:?} listed: {error:?}");
            }
        }
        let _ = url_decode(body);
    }

    // One byte past the byte cap, and one field past the field cap.
    let over = "a".repeat(MAX_QUERY_BYTES + 1);
    assert!(matches!(
        parse_query_string(&over),
        Err(HttpError::Limit { what: "query", .. })
    ));
    let many_fields = (0..=MAX_FIELDS)
        .map(|index| format!("f{index}="))
        .collect::<Vec<_>>()
        .join("&");
    assert!(matches!(
        parse_query_string(&many_fields),
        Err(HttpError::Limit {
            what: "query fields",
            ..
        })
    ));
    let many_items = (0..=4096)
        .map(|index| format!("uuids[]={index}&"))
        .collect::<String>();
    assert!(matches!(
        parse_query_string(&many_items),
        Err(HttpError::Limit {
            what: "query list",
            ..
        })
    ));

    let documents = [
        "",
        " ",
        "\n\t\r",
        "<",
        ">",
        "<>",
        "<a",
        "<a>",
        "</a>",
        "<a/>",
        "<a></a>",
        "<!--",
        "<!-- x",
        "<!-- x -->",
        "<?",
        "<?xml",
        "<?xml version=\"1.0\"?>",
        "<!DOCTYPE html>",
        "<![CDATA[",
        "<![CDATA[x",
        "<![CDATA[x]]>",
        "<![CDATA[x]]>]]>",
        "<ServerResponse>",
        "<ServerResponse/>",
        "<ServerResponse></ServerResponse>",
        "<ServerResponse><a>1</a></ServerResponse>",
        "<ServerResponse><a type=\"List\"/></ServerResponse>",
        "<ServerResponse><a type=\"List\"><b>1</b></a></ServerResponse>",
        "<ServerResponse><a>&amp;&#65;&#x42;&#x1F600;</a></ServerResponse>",
        "<ServerResponse><a>&#x110000;</a></ServerResponse>",
        "<ServerResponse><a>&#0;</a></ServerResponse>",
        "<ServerResponse><a>&zz;</a></ServerResponse>",
        "<ServerResponse><a>&</a></ServerResponse>",
        "<ServerResponse><a>b</ServerResponse>",
        "<ServerResponse><a>1<b>2</b></a></ServerResponse>",
        "<ServerResponse><a type=\"List\">1</a></ServerResponse>",
        "<other><ServerResponse><a>1</a></ServerResponse></other>",
        "<ServerResponse><a>line1\r\nline2\rline3</a></ServerResponse>",
        "<ServerResponse><a>_x0041_</a></ServerResponse>",
        "<a>é</a><ServerResponse><b>🦊</b></ServerResponse>",
        "\u{feff}<ServerResponse><a>1</a></ServerResponse>",
        "<ServerResponse>\u{0}a</ServerResponse>",
        "<ServerResponse><a>]]&gt;</a></ServerResponse>",
    ];
    for doc in documents {
        let result = parse_xml_response(doc);
        match &result {
            Ok(map) => assert!(
                map.len() * 4 <= doc.len() + 4,
                "{doc:?} stored {} entries",
                map.len()
            ),
            Err(error) => assert!(is_structured_refusal(error), "{doc:?}: {error:?}"),
        }
        let _ = parse_xml_response_limited(doc, MAX_XML_CHARS, MAX_XML_DEPTH);
        let _ = parse_xml_response_limited(doc, doc.len().saturating_sub(1), MAX_XML_DEPTH);
    }

    // One character past the character cap, on a document that would otherwise
    // parse.
    let at_cap = "<ServerResponse><a>1</a></ServerResponse>";
    assert!(parse_xml_response_limited(at_cap, at_cap.len(), MAX_XML_DEPTH).is_ok());
    assert!(matches!(
        parse_xml_response_limited(at_cap, at_cap.len() - 1, MAX_XML_DEPTH),
        Err(HttpError::Limit { what: "xml", .. })
    ));
}

#[test]
fn deep_nesting_is_refused_rather_than_followed() {
    // The scanner recursed once per element it skipped and had no depth bound
    // of its own, so a document with no `ServerResponse` root used the stack
    // without limit. On the tree before this fix, `PROBE=1 PROBE_DEPTH=12000`
    // — an 84,000-byte document — aborted the process under `timeout 60`:
    // "thread 'probe' (523582) has overflowed its stack / fatal runtime error:
    // stack overflow", exit 134. Depth 10,000 (70,000 bytes) returned. A
    // buried `ServerResponse` aborted at the same depth. The bound is
    // `http.xml-depth`, the id the reader already reports for list nesting.
    let mut tally = Tally::default();
    for depth in [
        0,
        1,
        MAX_XML_DEPTH - 2,
        MAX_XML_DEPTH - 1,
        MAX_XML_DEPTH,
        MAX_XML_DEPTH + 1,
        RANDOM_DEPTH,
        DEEP_DEPTH,
        DEEP_DEPTH * 4,
    ] {
        // The two scanner shapes are read at the depth they nest to. The list
        // shape is the reader's, which counts the root's own children first, so
        // its bound is one shallower: `MAX_XML_DEPTH` nested lists are the
        // sixty-fifth level and are refused. The buried shape puts the response
        // two levels under the last wrapper, for its own children.
        for (name, doc, served) in [
            (
                "no response root",
                deep_without_a_response(depth),
                depth <= MAX_XML_DEPTH,
            ),
            (
                "buried response",
                deep_response_under_wrappers(depth),
                depth + 2 <= MAX_XML_DEPTH,
            ),
            (
                "nested list",
                deep_list_under_a_response(depth),
                depth < MAX_XML_DEPTH,
            ),
        ] {
            assert!(
                doc.len() < MAX_XML_CHARS,
                "{name} at depth {depth} is {} bytes, past the character cap",
                doc.len()
            );
            match parse_xml_response(&doc) {
                Ok(map) => {
                    tally.parsed += 1;
                    assert!(
                        served,
                        "{name} at depth {depth} parsed {} entries past the bound",
                        map.len()
                    );
                    tally.note(doc.len(), map.len(), 0);
                }
                Err(error) => {
                    tally.refused += 1;
                    assert!(
                        !served,
                        "{name} at depth {depth} was refused inside the bound with {error:?}"
                    );
                    assert!(
                        is_structured_refusal(&error),
                        "{name} at depth {depth} was refused with {error:?}"
                    );
                }
            }
        }
    }
    println!("{}", tally.line("deep"));
}
