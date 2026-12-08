#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Fuzz hangs F058, F059, F060 and F098, and the F124 and F125 depth findings.
//!
//! The fuzzer stores the first 4,096 input bytes. F058 and F059 are the same
//! prefix, `(?:a|b)*` repeated, and the generator appended `a{1000}` after it.
//! That prefix matches. The hang is the prefix plus the suffix. F060 is the
//! whole pattern. F098's subject is cut at 4,096 bytes and the replacement is
//! not in the file, so the test uses `x` and count 1,000.
//!
//! F124 and F125 are not hangs in this crate. The generated tests built parse
//! trees directly from the mutated JSON bytes with their own recursive
//! builder, bypassing `parse`. The capture `findings/F124-F125.net.json`
//! records what .NET 10.0.14 at the pin does with the same two inputs: it
//! accepts F124's flat pattern, and it refuses F125's with an unterminated
//! character class, so no deep tree exists on either path. The tests below
//! run both inputs through `parse` and compare with that capture.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

use ferroan_regex::{MatchError, ParseError, TREE_DEPTH_LIMIT, captures, parse, replace};

const TIMEOUT_PREFIX: &str = "The Regex engine has timed out";

fn nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("bad hex {byte}"),
    }
}

fn finding(name: &str) -> Vec<u8> {
    let text = match name {
        "F058" => include_str!("findings/F058.hex"),
        "F059" => include_str!("findings/F059.hex"),
        "F060" => include_str!("findings/F060.hex"),
        "F098" => include_str!("findings/F098.hex"),
        "F124" => include_str!("findings/F124.hex"),
        "F125" => include_str!("findings/F125.hex"),
        _ => panic!("unknown finding {name}"),
    };
    let text = text.trim();
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty(), "{name} hex length");
    pairs
        .iter()
        .map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1]))
        .collect()
}

fn assert_timeout(result: Result<impl std::fmt::Debug, MatchError>) {
    match result {
        Err(MatchError::Timeout { message }) => {
            assert!(
                message.starts_with(TIMEOUT_PREFIX),
                "timeout text {message}"
            );
        }
        other => panic!("expected a timeout, got {other:?}"),
    }
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        return text.clone();
    }
    if let Some(text) = payload.downcast_ref::<&str>() {
        return (*text).to_owned();
    }
    "call panicked".to_owned()
}

/// Stop waiting after two seconds. Without the match timeout these patterns
/// do not return, and the test process has to fail before that.
fn within<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let value = catch_unwind(AssertUnwindSafe(work));
        let _ = tx.send(value);
    });
    drop(worker);
    match rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(value)) => value,
        Ok(Err(payload)) => panic!("{}", panic_text(payload)),
        Err(_) => panic!("call did not stop within 2s"),
    }
}

fn wide_prefix() -> String {
    let saved = finding("F058");
    assert_eq!(saved, finding("F059"), "F058 and F059 are one saved prefix");
    assert_eq!(saved.len(), 4096);
    let pattern = String::from_utf8(saved).expect("prefix");
    assert!(pattern.ends_with("(?:a|b)*"));
    assert!(!pattern.contains("a{1000}"));
    pattern
}

fn hung_choice() -> String {
    let mut pattern = wide_prefix();
    pattern.push_str("a{1000}");
    pattern
}

#[test]
fn f058_captures_hang() {
    let prefix = wide_prefix();
    let subject = "a".repeat(1_000);
    let matched = within({
        let prefix = prefix.clone();
        let subject = subject.clone();
        move || captures(&prefix, &subject, 0)
    });
    let matched = matched.expect("the saved prefix matches");
    assert!(!matched.is_empty());

    let pattern = hung_choice();
    let result = within(move || captures(&pattern, &subject, 0));
    assert_timeout(result);
}

#[test]
fn f059_next_span_hang() {
    let prefix = wide_prefix();
    let subject = "a".repeat(1_000);
    let replaced = within({
        let prefix = prefix.clone();
        let subject = subject.clone();
        move || replace(&prefix, &subject, "x", 1, 0)
    });
    assert_eq!(replaced.expect("the saved prefix replaces"), "x");

    let pattern = hung_choice();
    let result = within(move || replace(&pattern, &subject, "x", 1, 0));
    assert_timeout(result);
}

#[test]
fn f060_captures_hang() {
    let saved = finding("F060");
    let pattern = String::from_utf8(saved).expect("pattern");
    assert!(pattern.ends_with("a{2463,}"));
    let subject = "a".repeat(10_000);
    let result = within(move || captures(&pattern, &subject, 0));
    assert_timeout(result);
}

#[test]
fn f098_replace_hang() {
    let saved = finding("F098");
    let nul = saved.iter().position(|byte| *byte == 0).expect("nul");
    let pattern = String::from_utf8(saved[..nul].to_vec()).expect("pattern");
    let subject = String::from_utf8(saved[nul + 1..].to_vec()).expect("subject");
    assert_eq!(pattern, ".*;A LGcs07hOF9gi3n");
    assert_eq!(subject.len(), 4076);
    assert!(!subject.contains('\0'));
    let result = within(move || replace(&pattern, &subject, "x", 1_000, 0));
    assert_timeout(result);
}

/// The captured .NET outcomes for the F124 and F125 inputs.
///
/// Expectation source: `findings/F124-F125.net.json`, captured from
/// `new Regex(pattern)` on .NET 10.0.14 at pin
/// `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The digest covers the
/// canonical `OK`/`ERR` text of both cases in file order.
fn capture() -> serde_json::Value {
    let value: serde_json::Value =
        serde_json::from_str(include_str!("findings/F124-F125.net.json")).expect("capture json");
    assert_eq!(value["runtime"].as_str(), Some("10.0.14"));
    assert_eq!(
        value["pin"].as_str(),
        Some("41f18f983bb2bfc82e033fed410d361ba57d5aa4")
    );
    let cases = value["cases"].as_array().expect("cases");
    let mut canonical = String::new();
    for case in cases {
        if case["ok"].as_bool() == Some(true) {
            canonical.push_str("OK\n");
        } else {
            canonical.push_str("ERR\n");
            canonical.push_str(case["message"].as_str().expect("message"));
            canonical.push('\n');
        }
    }
    let digest = format!("{:x}", Sha256::digest(canonical.as_bytes()));
    assert_eq!(
        value["digest"].as_str(),
        Some(digest.as_str()),
        "capture digest"
    );
    value
}

fn captured_case(name: &str) -> serde_json::Value {
    let value = capture();
    let cases = value["cases"].as_array().expect("cases");
    cases
        .iter()
        .find(|case| case["finding"].as_str() == Some(name))
        .cloned()
        .unwrap_or_else(|| panic!("no captured case for {name}"))
}

#[test]
fn f124_pattern_is_accepted_and_shallow() {
    // Expectation source: the capture's F124 case, `"ok": true`.
    let saved = finding("F124");
    assert_eq!(saved.len(), 85);
    let pattern = String::from_utf8(saved).expect("F124 input is UTF-8");
    assert!(captured_case("F124")["ok"].as_bool() == Some(true));
    let parsed = match parse(&pattern) {
        Ok(parsed) => parsed,
        Err(err) => panic!("the capture says .NET accepts this pattern, parse said {err}"),
    };
    // The finding's overflow was the generated test's own recursive tree
    // builder, whose `build` recursion is about 1,089 frames deep on the
    // finding's 85-byte input. `parse` does not call that builder, and the
    // tree it returns for this flat literal pattern measures 3 deep
    // (`Node::depth`), inside the crate's own `regex.tree-depth` bound.
    assert!(
        parsed.tree().depth() <= TREE_DEPTH_LIMIT,
        "tree depth {}",
        parsed.tree().depth()
    );
}

#[test]
fn f125_unterminated_set_is_refused() {
    // Expectation source: the capture's F125 message, the `RegexParseException`
    // text .NET 10.0.14 produces for the same input at the pin. The mutated
    // JSON's `[` opens a character class that swallows the rest of the input,
    // so `parse` refuses before any tree is built. The finding's allocation
    // abort came from the generated test building Cond nodes directly, a path
    // `parse` never takes.
    let saved = finding("F125");
    assert_eq!(saved.len(), 4096);
    let pattern = String::from_utf8(saved).expect("F125 input is UTF-8");
    let case = captured_case("F125");
    assert_eq!(case["ok"].as_bool(), Some(false));
    let expected = case["message"].as_str().expect("message");
    let err = match parse(&pattern) {
        Ok(_) => panic!("the capture says .NET refuses this pattern, parse accepted it"),
        Err(err) => err,
    };
    match &err {
        ParseError::Invalid { message } => assert_eq!(message, expected),
        other => panic!("expected the captured refusal, got {other:?}"),
    }
}
