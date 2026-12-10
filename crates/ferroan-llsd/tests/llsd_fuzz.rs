// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Deterministic, bounded fuzz of the three LLSD decoders (Q584).
//!
//! The contract is the one AGENTS.md section 6 sets for anything from
//! outside: every input, valid or not, returns a structured error or a value
//! within the parse budget, and nothing panics, hangs, loops without end or
//! allocates past what the budget charges before the allocation. The inputs
//! are the oracle captures under `fixtures/oracle/llsd` plus hand-built edge
//! cases (depth, sizes, malformed numbers, dates, UUIDs, base64, encodings),
//! mutated with a fixed-seed PRNG: byte flips, inserts, deletes, truncations,
//! span duplications and splices. Every mutated input goes to all three
//! decoders, the way `src/bin/llsd-fuzz.rs` feeds one buffer, so a binary
//! document through the XML reader is as much a target as its own format.
//!
//! The run is deterministic: the seed, the corpus and the mutation schedule
//! are fixed, and the iteration count is a constant. A failure prints the
//! input as hex, so the finding can be saved and replayed. The whole test
//! finishes in seconds; each decoder call runs on the harness's one
//! reusable worker thread under a wall-clock limit, so an unbounded loop
//! fails the test at the limit instead of hanging the suite.
//!
//! Expectation source: none. A fuzz pass asserts the absence of panics,
//! hangs and unbounded work, not a decoded value; the values themselves are
//! pinned by `oracle_fixtures.rs` against the libopenmetaverse captures.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::any::Any;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ferroan_llsd::{from_binary, from_notation, from_xml};

/// Fixed seed: the same inputs on every run and every machine.
const SEED: u64 = 0x5184_0584_0000_0001;

/// Mutations, each fed to all three decoders.
const ITERS: usize = 20_000;

/// One decoder call past this is a hang and fails the test.
const PER_CALL_LIMIT: Duration = Duration::from_secs(10);

/// Mutated inputs past this are dropped: the decoders charge their budget
/// per input byte, so a smaller input keeps the run fast without losing the
/// edge cases the corpus already carries.
const MAX_INPUT: usize = 64 * 1024;

/// Bytes that mean something to one of the three formats, plus the
/// encodings and control bytes the readers special-case.
const ALPHABET: &[u8] = &[
    0x00, 0x09, 0x0a, 0x0d, 0x1e, 0x20, 0x21, 0x22, 0x23, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2b, 0x2d,
    0x2e, 0x2f, 0x30, 0x34, 0x36, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f, 0x41, 0x46, 0x5b, 0x5c,
    0x5d, 0x61, 0x62, 0x64, 0x65, 0x66, 0x69, 0x6b, 0x6c, 0x72, 0x73, 0x74, 0x75, 0x78, 0x7b, 0x7d,
    0x80, 0xc3, 0xa9, 0xe2, 0x82, 0xac, 0xef, 0xbb, 0xbf, 0xff, 0xfe, 0x00, 0xff,
];

/// SplitMix64: deterministic, dependency free, good enough to spread the
/// corpus across every mutation.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
}

fn hex_of(bytes: &[u8]) -> String {
    const HEAD: usize = 1024;
    let head = &bytes[..bytes.len().min(HEAD)];
    let head: String = head.iter().map(|byte| format!("{byte:02x}")).collect();
    if bytes.len() > HEAD {
        format!("{head}… ({} bytes)", bytes.len())
    } else {
        head
    }
}

/// One job for the reusable worker: the call with its panic catch and its
/// reply channel, so the worker's channel carries a single job type while
/// each call carries its own result type.
type Job = Box<dyn FnOnce() + Send>;

/// The harness's one worker thread, addressed by the sender the calling
/// thread holds. The worker exits when the sender goes away at thread end.
struct Worker {
    sender: std::sync::mpsc::Sender<Job>,
}

thread_local! {
    static WORKER: std::cell::RefCell<Option<Worker>> = const { std::cell::RefCell::new(None) };
}

/// Run one job on the worker thread, starting the worker when this is the
/// harness's first call.
fn send_job(job: Job) {
    WORKER.with(|worker| {
        let mut worker = worker.borrow_mut();
        if worker.is_none() {
            let (send, receive) = std::sync::mpsc::channel::<Job>();
            std::thread::spawn(move || {
                while let Ok(job) = receive.recv() {
                    job();
                }
            });
            *worker = Some(Worker { sender: send });
        }
        // The send fails only when the worker is gone, which cannot happen
        // while this thread holds the sender; the receive in `guarded`
        // reports that shape as the hang it would be.
        let _ = worker
            .as_ref()
            .expect("the worker was set above")
            .sender
            .send(job);
    });
}

/// One decoder call under the panic and wall-clock guards.
///
/// The call runs on the harness's single reusable worker thread:
/// `catch_unwind` and an after-the-fact `elapsed` only measure a call that
/// returns, so a decoder that never returns would hang the suite instead
/// of failing it. The worker reports its outcome and its measured time;
/// when the wait times out at `PER_CALL_LIMIT` the test prints the input
/// for replay and aborts the process, because the worker cannot be
/// cancelled and would otherwise keep running — burning a core through the
/// remaining tests — after the failure. The worker is one thread for the
/// whole run, not one per call: a burst of microsecond calls that spawned
/// and dropped a thread each accumulates exiting threads — the reply is
/// sent before the child's OS teardown ends — against a host with a thread
/// limit. It is test-only and dies with the calling thread: the sender it
/// holds goes away at thread end and the worker exits.
fn guarded<T: Send + 'static>(
    label: &str,
    format: &str,
    input: &[u8],
    call: impl FnOnce(&[u8]) -> T + Send + 'static,
) -> T {
    let worker_input = input.to_vec();
    let (tx, rx) = std::sync::mpsc::channel();
    send_job(Box::new(move || {
        let started = Instant::now();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            move || -> Box<dyn Any + Send> { Box::new(call(&worker_input)) },
        ));
        let _ = tx.send((outcome, started.elapsed()));
    }));
    let (outcome, elapsed) = match rx.recv_timeout(PER_CALL_LIMIT) {
        Ok(pair) => pair,
        Err(error) => {
            // The worker cannot be cancelled: it is inside the loop that
            // failed to end. Print the replay input, then abort so a stuck
            // worker cannot outlive the failure — left running it would
            // burn a core through the rest of the suite, and in the CAPS
            // harness would also hold the runtime handle alive past the
            // failed test's unwind.
            eprintln!(
                "{label} {format}: one call did not finish within {PER_CALL_LIMIT:?} ({error}); \
                 an unbounded loop or allocation. Input: {} bytes, {}",
                input.len(),
                hex_of(input)
            );
            std::process::abort()
        }
    };
    assert!(
        elapsed < PER_CALL_LIMIT,
        "{label} {format}: one call took {elapsed:?}, past the {PER_CALL_LIMIT:?} limit \
         (an unbounded loop or allocation). Input: {} bytes, {}",
        input.len(),
        hex_of(input)
    );
    match outcome {
        // The worker boxed this call's own value; the downcast can only
        // fail if a call site boxes a different type than it receives.
        Ok(value) => *value
            .downcast::<T>()
            .expect("the worker boxes the value of the call it just ran"),
        Err(payload) => panic!(
            "{label} {format} panicked on {} bytes: {}\npayload: {payload:?}",
            input.len(),
            hex_of(input)
        ),
    }
}

/// Feed one input to all three decoders. A binary parse also owes the
/// consumed count within the input.
fn decode_all(label: &str, input: &[u8]) {
    let _ = guarded(label, "xml", input, from_xml);
    let (value, used) = guarded(label, "binary", input, |bytes| {
        from_binary(bytes).unwrap_or_else(|_| (ferroan_llsd::Llsd::Undef, 0))
    });
    let _ = value;
    assert!(
        used <= input.len(),
        "{label} binary: consumed {used} of {} bytes. Input: {}",
        input.len(),
        hex_of(input)
    );
    let _ = guarded(label, "notation", input, from_notation);
}

fn counted(marker: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![marker];
    out.extend_from_slice(&(bytes.len() as i32).to_be_bytes());
    out.extend_from_slice(bytes);
    out
}

/// A binary array nesting `depth` levels with one undef at the bottom.
fn binary_deep(depth: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..depth {
        out.extend_from_slice(b"[\0\0\0\x01");
    }
    out.push(b'!');
    out.extend(std::iter::repeat_n(b']', depth));
    out
}

/// An XML document nesting `depth` arrays with one undef at the bottom.
fn xml_deep(depth: usize) -> Vec<u8> {
    let mut out = String::from("<llsd><array>");
    for _ in 0..depth {
        out.push_str("<array>");
    }
    out.push_str("<undef/>");
    for _ in 0..depth {
        out.push_str("</array>");
    }
    out.push_str("</array></llsd>");
    out.into_bytes()
}

/// A notation array nesting `depth` levels.
fn notation_deep(depth: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..depth {
        out.extend_from_slice(b"[");
    }
    out.push(b'!');
    out.extend(std::iter::repeat_n(b']', depth));
    out
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn utf32le(text: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe, 0x00, 0x00];
    for c in text.chars() {
        out.extend_from_slice(&u32::from(c).to_le_bytes());
    }
    out
}

/// The hand-built edge cases: the areas the item names (depth, sizes,
/// malformed numbers, dates, UUIDs, base64) plus the encoding and structure
/// corners the readers special-case.
fn edge_cases() -> Vec<(&'static str, Vec<u8>)> {
    let mut cases: Vec<(&'static str, Vec<u8>)> = Vec::new();
    let mut add = |name: &'static str, bytes: Vec<u8>| cases.push((name, bytes));

    // Empty and one-byte inputs for every format.
    add("empty", Vec::new());
    add("nul", vec![0]);
    for (name, marker) in [
        ("bin-undef", b'!'),
        ("bin-bool-false", b'0'),
        ("bin-bool-true", b'1'),
        ("bin-int", b'i'),
        ("bin-real", b'r'),
        ("bin-uuid", b'u'),
        ("bin-binary", b'b'),
        ("bin-string", b's'),
        ("bin-uri", b'l'),
        ("bin-date", b'd'),
        ("bin-array", b'['),
        ("bin-map", b'{'),
        ("bin-unknown-marker", b'z'),
    ] {
        add(name, vec![marker]);
    }

    // Depth: at, one past and far past each format's cap.
    for depth in [127, 128, 129, 130, 1000] {
        add("binary-depth", binary_deep(depth));
        add("notation-depth", notation_deep(depth));
    }
    for depth in [255, 256, 257, 600] {
        add("xml-depth", xml_deep(depth));
    }
    // Deep binary maps with keys, which charge per entry.
    add("binary-map-depth", {
        let mut out = Vec::new();
        for _ in 0..140 {
            out.extend_from_slice(b"{\0\0\0\x01k\0\0\0\x01a");
        }
        out.push(b'!');
        out.extend(std::iter::repeat_n(b'}', 140));
        out
    });

    // Sizes: counts and lengths far past the input.
    add("binary-array-huge-count", b"[\x7f\xff\xff\xff".to_vec());
    add("binary-map-huge-count", b"{\x7f\xff\xff\xff".to_vec());
    add("binary-string-huge-len", b"s\x7f\xff\xff\xff".to_vec());
    add("binary-negative-len", b"s\xff\xff\xff\xff".to_vec());
    add(
        "binary-negative-count-array",
        b"[\xff\xff\xff\xff]".to_vec(),
    );
    add("binary-long-string", counted(b's', &vec![b'a'; 100_000]));
    add("binary-long-bad-utf8", counted(b's', &vec![0xff; 100_000]));
    add("notation-s-huge-len", b"s(2000000)\"".to_vec());
    add("notation-s-negative-len", b"s(-1)\"x\"".to_vec());
    add(
        "notation-s-overflow-len",
        b"s(99999999999999999999)\"x\"".to_vec(),
    );
    add("notation-long-string", {
        let mut out = b"'".to_vec();
        out.extend(std::iter::repeat_n(b'a', 100_000));
        out.push(b'\'');
        out
    });
    add(
        "xml-long-string",
        b"<llsd><map><key>k</key><string>"
            .to_vec()
            .into_iter()
            .chain(std::iter::repeat_n(b'a', 100_000))
            .chain(b"</string></map></llsd>".to_vec())
            .collect(),
    );

    // Malformed numbers: integers and reals in every format.
    add("bin-int-truncated", b"i\0\0".to_vec());
    add("bin-real-truncated", b"r\0\0\0\0\0".to_vec());
    add("bin-uuid-truncated", b"u\0\0".to_vec());
    add(
        "notation-int-digits",
        b"i1234567890123456789012345678901234567890".to_vec(),
    );
    add("notation-int-minus", b"i-".to_vec());
    add("notation-real-e", b"r1e".to_vec());
    add("notation-real-huge-exp", b"r1e999999999".to_vec());
    add("notation-real-nan", b"rnan".to_vec());
    add("notation-real-dotted", b"r1.2.3".to_vec());
    add("notation-real-only-sign", b"r-+".to_vec());
    add(
        "xml-int-overflow",
        b"<llsd><integer>99999999999999999999</integer></llsd>".to_vec(),
    );
    add(
        "xml-int-white",
        b"<llsd><integer>  -12 </integer></llsd>".to_vec(),
    );
    add("xml-real-nan", b"<llsd><real>NaN</real></llsd>".to_vec());
    add(
        "xml-real-inf-word",
        b"<llsd><real>Infinity</real></llsd>".to_vec(),
    );
    add(
        "xml-real-infinity-symbol",
        b"<llsd><real>\xe2\x88\x9e</real></llsd>".to_vec(),
    );
    add("xml-real-empty", b"<llsd><real></real></llsd>".to_vec());
    add("xml-real-self-closing", b"<llsd><real/></llsd>".to_vec());

    // Dates: every text form, the extremes, and the binary double.
    for text in [
        "2020-01-02T03:04:05",
        "2020-01-02T03:04:05.123Z",
        "2020-01-02T03:04:05+01:00",
        "2020-01-02T03:04:05-00:01",
        "2020-13-02T03:04:05Z",
        "2020-00-02T03:04:05Z",
        "2020-01-32T03:04:05Z",
        "2020-01-02T25:04:05Z",
        "0000-00-00T00:00:00Z",
        "99999-01-02T03:04:05Z",
        "2020-01-02 03:04:05",
        "not a date",
        "",
        "2020-02-29T00:00:00Z",
        "2023-02-29T00:00:00Z",
    ] {
        add(
            "xml-date",
            format!("<llsd><date>{text}</date></llsd>").into_bytes(),
        );
        add("notation-date", format!("d\"{text}\"").into_bytes());
    }
    for seconds in [
        f64::MAX,
        f64::MIN,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NAN,
        -f64::NAN,
        315_537_897_600.0,
        -315_537_897_600.0,
        315_537_897_601.0,
        -62_135_596_800.0,
        -62_135_596_801.0,
        1e-300,
        -1e-300,
        5e-324,
        1.797_693_134_862_315_7e300,
    ] {
        let mut bytes = vec![b'd'];
        bytes.extend_from_slice(&seconds.to_le_bytes());
        add("bin-date-double", bytes);
    }

    // UUIDs: the accepted and refused spellings.
    for text in [
        "97f4aeca-88a1-42a1-b385-b97b18abb255",
        "97F4AECA-88A1-42A1-B385-B97B18ABB255",
        "97f4aeca88a142a1b385b97b18abb255",
        " 97f4aeca-88a1-42a1-b385-b97b18abb255 ",
        "{97f4aeca-88a1-42a1-b385-b97b18abb255}",
        "urn:uuid:97f4aeca-88a1-42a1-b385-b97b18abb255",
        "97f4aeca-88a1-42a1-b385-b97b18abb25",
        "97f4aeca-88a1-42a1-b385-b97b18abb2555",
        "97f4aexa-88a1-42a1-b385-b97b18abb255",
        "97f4aeca88a142a1b385b97b18abb25",
        "",
        "                                        ",
    ] {
        add(
            "xml-uuid",
            format!("<llsd><uuid>{text}</uuid></llsd>").into_bytes(),
        );
        add("notation-uuid", format!("u{text}").into_bytes());
    }
    add("bin-uuid-short", b"u\0\0\0".to_vec());

    // Base64: padding, whitespace, alphabet, length.
    for text in [
        "AQID",
        "AQIDBA==",
        "AQIDBA=",
        "AQIDB",
        "A",
        "A===",
        "====",
        "AA==AA==",
        "A Q\t\r\nI D",
        "A-Q_id",
        "a!b@c#",
        "",
        "                            ",
    ] {
        add(
            "xml-binary-base64",
            format!("<llsd><binary encoding=\"base64\">{text}</binary></llsd>").into_bytes(),
        );
        add(
            "xml-binary-bad-encoding",
            format!("<llsd><binary encoding=\"hex\">{text}</binary></llsd>").into_bytes(),
        );
        add("notation-binary", format!("b64\"{text}\"").into_bytes());
    }
    add(
        "xml-binary-long-base64",
        b"<llsd><binary encoding=\"base64\">"
            .to_vec()
            .into_iter()
            .chain(std::iter::repeat_n(b'A', 200_000))
            .chain(b"</binary></llsd>".to_vec())
            .collect(),
    );
    add("notation-binary-raw", b"b(\"raw\")".to_vec());
    add("notation-binary-no-base", b"b5\"x\"".to_vec());
    add("notation-binary-bare", b"b".to_vec());

    // XML structure and encoding corners.
    add(
        "xml-decl-utf8",
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-decl-utf16",
        b"<?xml version=\"1.0\" encoding=\"utf-16\"?><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-decl-ucs4",
        b"<?xml version=\"1.0\" encoding=\"ucs-4\"?><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-decl-iso",
        b"<?xml version=\"1.0\" encoding=\"iso-ir-100\"?><llsd><integer>1</integer></llsd>"
            .to_vec(),
    );
    add(
        "xml-decl-latin1",
        b"<?xml version=\"1.0\" encoding=\"latin-1\"?><llsd><string>caf\xe9</string></llsd>"
            .to_vec(),
    );
    add(
        "xml-decl-bogus",
        b"<?xml version=\"1.0\" encoding=\"bogus\"><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add("xml-decl-broken", b"<?xml version".to_vec());
    add(
        "xml-decl-second",
        b"<?xml version=\"1.0\"?><llsd><integer>1</integer></llsd><?xml version=\"1.0\"?>".to_vec(),
    );
    add(
        "bom-utf8",
        [
            vec![0xef, 0xbb, 0xbf],
            b"<llsd><integer>1</integer></llsd>".to_vec(),
        ]
        .concat(),
    );
    add(
        "bom-utf16le-doc",
        utf16le("<llsd><integer>42</integer></llsd>"),
    );
    add(
        "bom-utf32le-doc",
        utf32le("<llsd><integer>42</integer></llsd>"),
    );
    add(
        "xml-bare-utf16le",
        utf16le("<llsd><integer>42</integer></llsd>"),
    );
    add("xml-nul", b"<llsd><integer>\0</integer></llsd>".to_vec());
    add(
        "xml-control",
        b"<llsd><integer>\x01\x02</integer></llsd>".to_vec(),
    );
    add(
        "xml-entity-named",
        b"<llsd><string>&lt;&gt;&amp;&quot;&apos;</string></llsd>".to_vec(),
    );
    add(
        "xml-entity-undeclared",
        b"<llsd><string>&foo;</string></llsd>".to_vec(),
    );
    add(
        "xml-entity-no-semi",
        b"<llsd><string>&lt</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-max",
        b"<llsd><string>&#2147483647;</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-overflow",
        b"<llsd><string>&#99999999999999999999;</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-hex-overflow",
        b"<llsd><string>&x7ffffffff;</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-surrogates",
        b"<llsd><string>&#xD800;&#xDC00;&#xD800;</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-zero",
        b"<llsd><string>&#0;&#x0;</string></llsd>".to_vec(),
    );
    add(
        "xml-charref-digits",
        b"<llsd><string>&#0000000000000000000000000000041;</string></llsd>".to_vec(),
    );
    add(
        "xml-cdata",
        b"<llsd><string><![CDATA[<not>&tags]]></string></llsd>".to_vec(),
    );
    add(
        "xml-cdata-unterminated",
        b"<llsd><string><![CDATA[open</string></llsd>".to_vec(),
    );
    add(
        "xml-comment",
        b"<llsd><!-- c --><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-comment-unterminated",
        b"<llsd><!-- open</llsd>".to_vec(),
    );
    add(
        "xml-comment-nested-dashes",
        b"<llsd><!-- a -- b --><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-pi",
        b"<?php echo ?><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-doctype",
        b"<!DOCTYPE llsd><llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-doctype-after-root",
        b"<llsd><integer>1</integer></llsd><!DOCTYPE x>".to_vec(),
    );
    add(
        "xml-attr-dup",
        b"<llsd><binary encoding=\"base64\" encoding=\"hex\">AQID</binary></llsd>".to_vec(),
    );
    add(
        "xml-attr-ns",
        b"<llsd xmlns:a=\"urn:x\"><a:integer>1</a:integer></llsd>".to_vec(),
    );
    add(
        "xml-attr-quote-in-value",
        b"<llsd><string attr=\"a'b\">x</string></llsd>".to_vec(),
    );
    add(
        "xml-lt-in-attr",
        b"<llsd><string attr=\"<\">x</string></llsd>".to_vec(),
    );
    add(
        "xml-mismatched-end",
        b"<llsd><integer>1</string></llsd>".to_vec(),
    );
    add(
        "xml-unclosed",
        b"<llsd><map><key>k</key><integer>1</integer>".to_vec(),
    );
    add(
        "xml-extra-root",
        b"<llsd><integer>1</integer></llsd><llsd><integer>2</integer></llsd>".to_vec(),
    );
    add(
        "xml-namespace-wrapped",
        b"<llsd><map><key>k</key><value><integer>1</integer></value></map></llsd>".to_vec(),
    );
    add(
        "xml-key-not-string",
        b"<llsd><map><key><integer>1</integer></key></map></llsd>".to_vec(),
    );
    add("xml-self-closing-map", b"<llsd><map/></llsd>".to_vec());
    add("xml-self-closing-array", b"<llsd><array/></llsd>".to_vec());
    add(
        "xml-unknown-element",
        b"<llsd><widget>1</widget></llsd>".to_vec(),
    );
    add("xml-root-is-value", b"<integer>1</integer>".to_vec());
    add("xml-no-root", b"   ".to_vec());
    add(
        "xml-text-before-root",
        b"hello<llsd><integer>1</integer></llsd>".to_vec(),
    );
    add(
        "xml-brackets-in-text",
        b"<llsd><string>]]&gt;</string></llsd>".to_vec(),
    );
    add(
        "xml-uri-accepted",
        b"<llsd><uri>http://example.test/x</uri></llsd>".to_vec(),
    );
    add(
        "xml-uri-refused",
        b"<llsd><uri>https://:example.test/x</uri></llsd>".to_vec(),
    );
    add(
        "xml-uri-long",
        format!("<llsd><uri>http://x/{}\"</uri></llsd>", "b".repeat(70_000)).into_bytes(),
    );

    // Attribute and declaration lists at and past the caps
    // (`llsd.xml-attrs`, `llsd.xml-ns-decls`): refused at the bound, and
    // the walk that the bound stops stays small.
    add("xml-attrs-at-cap", {
        let mut out = String::from("<llsd><string ");
        for i in 0..256 {
            out.push_str(&format!("a{i}=\"\" "));
        }
        out.push_str(">x</string></llsd>");
        out.into_bytes()
    });
    add("xml-attrs-past-cap", {
        let mut out = String::from("<llsd><string ");
        for i in 0..4096 {
            out.push_str(&format!("a{i}=\"\" "));
        }
        out.push_str(">x</string></llsd>");
        out.into_bytes()
    });
    add("xml-ns-decls-at-cap", {
        let mut out = String::from("<llsd");
        for i in 0..64 {
            out.push_str(&format!(" xmlns:p{i}=\"urn:x\""));
        }
        out.push_str("><string>x</string></llsd>");
        out.into_bytes()
    });
    add("xml-ns-decls-past-cap", {
        let mut out = String::from("<llsd");
        for i in 0..4096 {
            out.push_str(&format!(" xmlns:p{i}=\"urn:x\""));
        }
        out.push_str("><string>x</string></llsd>");
        out.into_bytes()
    });
    // A two-level chain at the declaration cap, with prefixed attributes
    // on the child: the walk the cap bounds, kept small by it.
    add("xml-ns-chain-under-cap", {
        let mut out = String::from("<llsd><array");
        for i in 0..32 {
            out.push_str(&format!(" xmlns:p{i}=\"urn:x\""));
        }
        out.push_str("><array");
        for i in 0..32 {
            out.push_str(&format!(" xmlns:q{i}=\"urn:x\""));
        }
        out.push_str("><string p0_0:a=\"\" p31_31:b=\"\">x</string></array></array></llsd>");
        out.into_bytes()
    });

    // Notation structure corners.
    add("notation-header-spaced", b"<? llsd/notation ?>i5".to_vec());
    add(
        "notation-header-unchecked",
        b"<? anything at all here ?>i5".to_vec(),
    );
    add("notation-boolean-words", b"truefalseTRUEFALSE".to_vec());
    add("notation-boolean-partial", b"tr".to_vec());
    add("notation-escape-hex", b"'\\x41\\x7f\\x80'".to_vec());
    add("notation-escape-bad-hex", b"'\\xZZ'".to_vec());
    add("notation-escape-truncated", b"'\\x4".to_vec());
    add("notation-escape-backslash-eof", b"'\\ ".to_vec());
    add("notation-nul-in-string", b"'a\0b'".to_vec());
    add("notation-unterminated", b"'open".to_vec());
    add("notation-array-trailing-comma", b"[1,2,]".to_vec());
    add("notation-map-missing-colon", b"{'a'}".to_vec());
    add("notation-map-nonstring-key", b"{1:'a'}".to_vec());
    add("notation-uri", b"l\"http://example.test/x\"".to_vec());
    add(
        "notation-uri-refused",
        b"l\"https://:example.test/x\"".to_vec(),
    );
    add("notation-after-value", b"i5 trailing".to_vec());
    add("notation-whitespace-only", b"   \t\r\n ".to_vec());
    add("notation-only-header", b"<? llsd/notation ?>".to_vec());

    cases
}

/// The corpus: the oracle captures (real C# output, all under the size cap)
/// and the edge cases.
fn corpus() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds: Vec<(&'static str, Vec<u8>)> = Vec::new();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oracle/llsd");
    let mut paths: Vec<PathBuf> = Vec::new();
    fn walk(dir: &PathBuf, paths: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, paths);
            } else {
                paths.push(path);
            }
        }
    }
    walk(&dir, &mut paths);
    paths.sort();
    let mut oracle_read = 0usize;
    for path in paths {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.len() > MAX_INPUT {
            continue;
        }
        // Leak the label so the corpus keeps one type; there are at most a
        // few hundred fixture files and the test never reads the labels back.
        let label: &'static str = Box::leak(Box::new(format!(
            "oracle/{}",
            path.strip_prefix(&dir).unwrap_or(&path).display()
        )));
        seeds.push((label, bytes));
        oracle_read += 1;
    }
    // The module doc and docs/found/Q584.md say the run feeds every oracle
    // capture. `walk` returns silently when the directory is missing and
    // unreadable files are skipped, so without this count a missing or
    // empty fixture tree would shrink the corpus to the hand-built edge
    // cases and the run would report a pass over less coverage than it
    // claims.
    assert!(
        oracle_read > 0,
        "no oracle LLSD captures could be read from {}; the run must not \
         silently continue with only the hand-built edge cases",
        dir.display()
    );
    seeds.extend(edge_cases());
    seeds
}

/// One mutation of `base`, drawn from the operations the readers can trip
/// on: flips inside a length or count field, truncations before a payload,
/// duplicated spans that double a count's meaning, and splices of two
/// corpus documents.
fn mutate(rng: &mut Rng, base: &[u8], all: &[Vec<u8>]) -> Vec<u8> {
    let mut out = base.to_vec();
    if out.is_empty() {
        let n = 1 + rng.below(8);
        for _ in 0..n {
            out.push(ALPHABET[rng.below(ALPHABET.len())]);
        }
        return out;
    }
    let ops = 1 + rng.below(4);
    for _ in 0..ops {
        match rng.below(11) {
            0 => {
                let i = rng.below(out.len());
                out[i] = ALPHABET[rng.below(ALPHABET.len())];
            }
            1 => {
                let i = rng.below(out.len() + 1);
                out.insert(i, ALPHABET[rng.below(ALPHABET.len())]);
            }
            2 => {
                let i = rng.below(out.len());
                out.remove(i);
            }
            3 => {
                let n = rng.below(out.len() + 1);
                out.truncate(n);
            }
            4 => {
                let a = rng.below(out.len());
                let b = a + 1 + rng.below(out.len() - a);
                let span = out[a..b].to_vec();
                let at = rng.below(out.len() + 1);
                out.splice(at..at, span);
            }
            5 => {
                let n = rng.below(17);
                for _ in 0..n {
                    out.push(rng.byte());
                }
            }
            6 => {
                let i = rng.below(out.len());
                out[i] = out[i].wrapping_add(if rng.next_u64() & 1 == 0 { 1 } else { 0xff });
            }
            7 => {
                let a = rng.below(out.len());
                let b = a + 1 + rng.below(out.len() - a);
                for slot in &mut out[a..b] {
                    *slot = 0;
                }
            }
            8 => {
                let a = rng.below(out.len());
                let b = rng.below(out.len());
                out.swap(a, b);
            }
            9 => {
                let src = &all[rng.below(all.len())];
                if src.is_empty() {
                    continue;
                }
                let a = rng.below(out.len() + 1);
                let take = rng.below(src.len() + 1);
                let span = src[..take].to_vec();
                out.splice(a..a, span);
            }
            _ => {
                let src = &all[rng.below(all.len())];
                if src.is_empty() {
                    continue;
                }
                let cut = rng.below(src.len() + 1);
                out = src[..cut].to_vec();
            }
        }
        if out.len() > MAX_INPUT {
            out.truncate(MAX_INPUT);
        }
        if out.is_empty() {
            out.push(ALPHABET[rng.below(ALPHABET.len())]);
        }
    }
    out
}

/// The seeded run: every corpus document as it is, then `ITERS` mutations.
#[test]
fn the_llsd_decoders_survive_seeded_fuzzing() {
    // corpus() fails the test itself when the oracle fixture tree is
    // missing or empty, so a pass always includes the oracle captures.
    let seeds = corpus();
    for (name, doc) in &seeds {
        decode_all(name, doc);
    }
    // A second pass over the corpus must agree with the first: the decoders
    // are pure functions of their input.
    for (name, doc) in &seeds {
        let first = from_xml(doc);
        let second = from_xml(doc);
        assert_eq!(
            format!("{first:?}"),
            format!("{second:?}"),
            "{name}: two xml parses of one input disagree"
        );
    }
    let mut rng = Rng(SEED);
    let flat: Vec<Vec<u8>> = seeds.iter().map(|(_, doc)| doc.clone()).collect();
    for index in 0..ITERS {
        let base = &flat[rng.below(flat.len())];
        let input = mutate(&mut rng, base, &flat);
        decode_all(&format!("mutation #{index}"), &input);
    }
}
