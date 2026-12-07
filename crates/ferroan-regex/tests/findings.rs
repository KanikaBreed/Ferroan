#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Fuzz hangs F058, F059, F060 and F098.
//!
//! The fuzzer stores the first 4,096 input bytes. F058 and F059 are the same
//! prefix, `(?:a|b)*` repeated, and the generator appended `a{1000}` after it.
//! That prefix matches. The hang is the prefix plus the suffix. F060 is the
//! whole pattern. F098's subject is cut at 4,096 bytes and the replacement is
//! not in the file, so the test uses `x` and count 1,000.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use ferroan_regex::{MatchError, captures, replace};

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
