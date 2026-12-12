// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexInterpreter.cs
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexRunner.cs
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Backtracking match for a parsed pattern.
//!
//! [`captures`] follows `Regex.Match` and `Match.NextMatch`. Each successful
//! entry of `Match.Groups` is emitted in that order, as `Value` then `Index`.
//! That is the sequence `osMatchString` pushes. A hole in the group walk is
//! never successful. A balancing group is refused. [`captures`] and
//! [`captures_timeout`] stop each `Match` and `NextMatch` at 250 ms. A timeout
//! ends that loop. [`is_match_timeout`] stops after the first match, and
//! [`first_match_timeout`] returns that one match's captures without searching
//! past it. A subject longer than 65,536 UTF-16 code units is refused before
//! it is copied, and the copied captures stop at that same length. The list of
//! stored records, including a successful group whose value is empty, stops at
//! 65,536.
//!
//! The backtrack stack and the list of nodes still to match live on the heap.
//! A choice stores one continuation index and the length of the capture undo
//! log, so arming a choice does not copy the pending nodes or the captures.
//! A frame is reused once the active continuation, every saved choice and
//! every saved assertion head leaves it unreachable. A long subject or a wide
//! pattern does not grow the native stack. Lookbehind runs right to left from
//! the current position. Capture slots are one per declared group, in
//! `group_numbers` order, so a sparse number does not size the vector. A group
//! number maps to its slot once per search.

use std::collections::HashMap;

use std::time::{Duration, Instant};

use crate::class::{self, contains};
use crate::parse;
use crate::{EnumeratedGroup, Node, ParseError, Parsed};

/// One successful `Group` from `Match.Groups`.
///
/// `index` is the UTF-16 index `Group.Index` reports. `units` are the UTF-16
/// units of `Group.Value`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub index: i32,
    pub units: Vec<u16>,
}

/// Why a match could not be produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchError {
    /// The text `RegexParseException.Message` carries.
    Invalid { message: String },
    /// A Ferroan bound. This is not a .NET message.
    Limit { id: &'static str },
    /// `Regex.Match` rejected `startat`. The text is .NET's message.
    Argument { message: String },
    /// `RegexMatchTimeoutException.Message`.
    Timeout { message: String },
    /// The pattern parses, and this row does not execute it.
    Unsupported,
}

impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MatchError::Invalid { message }
            | MatchError::Argument { message }
            | MatchError::Timeout { message } => f.write_str(message),
            MatchError::Limit { id } => write!(f, "limit {id}"),
            MatchError::Unsupported => f.write_str("regex construct is not matched"),
        }
    }
}

impl std::error::Error for MatchError {}

pub(crate) const START_MESSAGE: &str =
    "Start index cannot be less than 0 or greater than input length. (Parameter 'startat')";

/// `ScriptRegex.MatchTimeout`. Each timed `Match` and `NextMatch` gets this long.
/// [`is_match_timeout`] uses it once. `replace_timeout` uses one interval for
/// the whole call.
pub const MATCH_TIMEOUT: Duration = Duration::from_millis(250);

const MATCH_TIMEOUT_MS: u64 = 250;

const TIME_STEPS: u32 = 1024;

const TIMEOUT_MESSAGE: &str = "The Regex engine has timed out while trying to match a pattern to an input string. This can occur for many reasons, including very large inputs or excessive backtracking caused by nested quantifiers, back-references and other factors.";

/// Every successful group of every match, in `osMatchString` order.
///
/// `start` is a UTF-16 index, the same index `Regex.Match(input, startat)`
/// uses. The script wrapper's negative-start adjustment is not applied here.
/// A pattern and a subject are outside input. This call uses the same 250 ms
/// deadline as [`captures_timeout`]: each `Match` and `NextMatch` gets its own,
/// and a timeout ends the loop.
///
/// # Errors
///
/// Returns [`MatchError::Invalid`] or [`MatchError::Limit`] when `pattern`
/// does not parse, [`MatchError::Limit`] when the subject, the copied
/// captures or the stored record count pass their caps,
/// [`MatchError::Argument`] when `start` is past the subject,
/// [`MatchError::Unsupported`] when the pattern contains a balancing group,
/// and [`MatchError::Timeout`] with `RegexMatchTimeoutException.Message`
/// when a search passes 250 ms. An invalid pattern is reported before the
/// subject length.
pub fn captures(pattern: &str, subject: &str, start: usize) -> Result<Vec<Capture>, MatchError> {
    captures_timeout(pattern, subject, start)
}

/// Every successful group of every match, stopped at [`MATCH_TIMEOUT`].
///
/// Each `Regex.Match` and `Match.NextMatch` starts its own 250 ms. The clock
/// is [`Instant`], not the script clock. The script shout stays outside this
/// function.
///
/// # Errors
///
/// Returns the same errors as [`captures`].
pub fn captures_timeout(
    pattern: &str,
    subject: &str,
    start: usize,
) -> Result<Vec<Capture>, MatchError> {
    collect(pattern, subject, start, Some(MATCH_TIMEOUT))
}

/// Whether the first match succeeds, stopped at [`MATCH_TIMEOUT`].
///
/// This is `Regex.IsMatch`. It does not call `NextMatch`. `osRegexIsMatch`
/// and `iwMatchString` use that call, so a later search that would pass the
/// deadline does not run.
///
/// # Errors
///
/// Returns the same errors as [`captures`], and [`MatchError::Timeout`] with
/// `RegexMatchTimeoutException.Message` when the first search passes 250 ms.
pub fn is_match_timeout(pattern: &str, subject: &str, start: usize) -> Result<bool, MatchError> {
    let (parsed, slots) = prepare(pattern)?;
    let units = encode_subject(subject)?;
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    let mut clock = SharedDeadline::start(Some(MATCH_TIMEOUT));
    Ok(next_span(&parsed, &units, slots, start, start, &mut clock)?.is_some())
}

/// The first match `Regex.Match` finds, stopped at [`MATCH_TIMEOUT`].
///
/// One search. `Regex.Match` returns the first match and never calls
/// `NextMatch`, so a search after it that would pass the deadline does not
/// run. That is what `iwMatchString` type 2 reads: `IwMatchStringCore` 15666
/// takes `"^" + pattern + "$"` and answers `(r.Match(str).Length != 0) ? 1 : 0`,
/// so a pattern whose first match is quick and whose next search is not
/// answers the first match there, and a wrap with no grouping can put the two
/// in that order.
///
/// The result is the first match's successful groups in [`captures`]' order,
/// and an empty list means the search found nothing. Group 0 is first, so its
/// units are the match's length, which is what the pin's `!= 0` reads: a
/// zero-length first match answers nothing there, and [`is_match_timeout`]'s
/// boolean would answer true for it.
///
/// # Errors
///
/// Returns the same errors as [`captures_timeout`], and [`MatchError::Timeout`]
/// with `RegexMatchTimeoutException.Message` when the one search passes 250 ms.
pub fn first_match_timeout(
    pattern: &str,
    subject: &str,
    start: usize,
) -> Result<Vec<Capture>, MatchError> {
    let (parsed, slots) = prepare(pattern)?;
    let units = encode_subject(subject)?;
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    let mut clock = SharedDeadline::start(Some(MATCH_TIMEOUT));
    let Some(span) = next_span(&parsed, &units, slots, start, start, &mut clock)? else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    let mut kept = 0u64;
    push_groups(&mut found, &parsed, &span.caps, &units, &mut kept)?;
    Ok(found)
}

/// The count `Regex.Matches(input).Count` gives, each match inside its own
/// [`MATCH_TIMEOUT`].
///
/// `MatchCollection.GetMatch` runs `RunSingleMatch` once per match and every
/// run re-reads the deadline (`RegexRunner.InitializeTimeout`), so the
/// enumeration has no total cap: a count of fast matches never times out on
/// their total, and one slow match raises [`MatchError::Timeout`] where it
/// stands. This is what `iwMatchString` types 3 and 4 count. The walk is the
/// `NextMatch` walk [`captures_timeout`] makes — a search from the previous
/// match's end, one unit past an empty match, and a stop at the subject's
/// end — and `Regex.Matches` of `iwMatchString` carries no start index, so
/// the count starts at 0.
///
/// The open total is deliberate: D178 records the decision to keep the pin's
/// per-match shape rather than bound the enumeration, and `docs/found/Q347.md`
/// carries the measurement behind it: .NET budgets that timeout per match
/// operation, so a count of fast matches never times out on their total.
///
/// # Errors
///
/// Returns the same errors as [`captures`] except [`MatchError::Argument`]
/// (the start is always 0), and [`MatchError::Timeout`] with
/// `RegexMatchTimeoutException.Message` when one search passes 250 ms.
pub fn match_count(pattern: &str, subject: &str) -> Result<usize, MatchError> {
    let (parsed, slots) = prepare(pattern)?;
    let units = encode_subject(subject)?;
    let mut count = 0usize;
    let mut pos = 0usize;
    // `\G` is the end of the previous match, as in the `captures` walk.
    let mut anchor = 0usize;
    loop {
        let (deadline, started) = clock(Some(MATCH_TIMEOUT));
        let mut run = Run {
            input: &units,
            numbers: parsed.group_numbers(),
            caps: vec![None; slots],
            slots: HashMap::new(),
            origin: anchor,
            fault: None,
            rtl: false,
            deadline,
            started,
            steps: 0,
        };
        match run.search(&parsed.tree, pos)? {
            None => break,
            Some(hit) => {
                count += 1;
                if hit.end == hit.start {
                    anchor = hit.end;
                    if hit.end >= units.len() {
                        break;
                    }
                    pos = hit.end.saturating_add(1);
                } else {
                    anchor = hit.end;
                    pos = hit.end;
                }
            }
        }
    }
    Ok(count)
}

fn collect(
    pattern: &str,
    subject: &str,
    start: usize,
    timeout: Option<Duration>,
) -> Result<Vec<Capture>, MatchError> {
    let parsed = parse(pattern).map_err(match_parse)?;
    let units = encode_subject(subject)?;
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    let slots = slot_len(&parsed)?;
    if has_balance(parsed.tree()) {
        return Err(MatchError::Unsupported);
    }
    let mut found = Vec::new();
    let mut kept = 0u64;
    let mut pos = start;
    // `\G` is the end of the previous match. An empty match still ends there;
    // the next attempt starts one unit later so the search cannot loop.
    // A timeout from this search ends the loop. Later matches are not run.
    let mut anchor = start;
    loop {
        let (deadline, started) = clock(timeout);
        let mut run = Run {
            input: &units,
            numbers: parsed.group_numbers(),
            caps: vec![None; slots],
            slots: HashMap::new(),
            origin: anchor,
            fault: None,
            rtl: false,
            deadline,
            started,
            steps: 0,
        };
        match run.search(&parsed.tree, pos)? {
            None => break,
            Some(hit) => {
                push_groups(&mut found, &parsed, &hit.caps, &units, &mut kept)?;
                if hit.end == hit.start {
                    anchor = hit.end;
                    if hit.end >= units.len() {
                        break;
                    }
                    pos = hit.end.saturating_add(1);
                } else {
                    anchor = hit.end;
                    pos = hit.end;
                }
            }
        }
    }
    Ok(found)
}

fn has_balance(node: &Node) -> bool {
    match node {
        Node::Balance(_) => true,
        Node::Concat(children) | Node::Alternate(children) => children.iter().any(has_balance),
        Node::Quant { child, .. }
        | Node::Capture { child, .. }
        | Node::Hold(child)
        | Node::Atomic(child)
        | Node::Look { child, .. } => has_balance(child),
        Node::Cond { yes, no, .. } => {
            has_balance(yes) || no.as_ref().is_some_and(|no| has_balance(no))
        }
        Node::Empty
        | Node::Text(_)
        | Node::Char(_)
        | Node::Not(_)
        | Node::Class(_)
        | Node::Anchor(_)
        | Node::Backref { .. } => false,
    }
}

fn match_parse(error: ParseError) -> MatchError {
    match error {
        ParseError::Invalid { message } => MatchError::Invalid { message },
        ParseError::Limit { id } => MatchError::Limit { id },
        ParseError::Internal => MatchError::Unsupported,
    }
}

fn slot_len(parsed: &Parsed) -> Result<usize, MatchError> {
    // One slot per declared group. `regex.pattern-chars` already bounds how
    // many groups a pattern can declare, so the old ceiling on the highest
    // group number is not a second cap.
    Ok(parsed.group_numbers().len())
}

/// First slot for each group number. Built once per search.
fn slot_map(numbers: &[i32]) -> HashMap<i32, usize> {
    let mut map = HashMap::with_capacity(numbers.len());
    for (index, number) in numbers.iter().enumerate() {
        map.entry(*number).or_insert(index);
    }
    map
}

type Slots = Vec<Option<(usize, usize)>>;

struct Hit {
    start: usize,
    end: usize,
    caps: Slots,
}

pub(crate) struct MatchSpan {
    pub start: usize,
    pub end: usize,
    pub caps: Vec<Option<(usize, usize)>>,
}

pub(crate) fn prepare(pattern: &str) -> Result<(Parsed, usize), MatchError> {
    let parsed = parse(pattern).map_err(match_parse)?;
    let slots = slot_len(&parsed)?;
    if has_balance(parsed.tree()) {
        return Err(MatchError::Unsupported);
    }
    Ok((parsed, slots))
}

/// One `Regex.Replace` deadline. `steps` is carried across searches, and each
/// search reads the deadline before it runs.
pub(crate) struct SharedDeadline {
    deadline: Option<Instant>,
    started: Option<Instant>,
    steps: u32,
}

impl SharedDeadline {
    pub(crate) fn start(timeout: Option<Duration>) -> Self {
        let (deadline, started) = clock(timeout);
        Self {
            deadline,
            started,
            steps: 0,
        }
    }
}

/// One search for `Regex.Replace`.
///
/// `shared` is that call's deadline. [`crate::replace`](crate::replace::replace)
/// and `replace_timeout` both pass [`MATCH_TIMEOUT`]. The deadline is read
/// before the search and again every 1,024 steps. A timeout is returned to the
/// replace loop, which stops. No public entry point passes a missing deadline.
pub(crate) fn next_span(
    parsed: &Parsed,
    units: &[u16],
    slots: usize,
    from: usize,
    anchor: usize,
    shared: &mut SharedDeadline,
) -> Result<Option<MatchSpan>, MatchError> {
    // A search of a few steps would otherwise never reach the 1,024-step
    // clock read. `Regex.Replace` checks its one deadline across the scan.
    refuse_if_late(shared.deadline, shared.started)?;
    let mut run = Run {
        input: units,
        numbers: parsed.group_numbers(),
        caps: vec![None; slots],
        slots: HashMap::new(),
        origin: anchor,
        fault: None,
        rtl: false,
        deadline: shared.deadline,
        started: shared.started,
        steps: shared.steps,
    };
    let found = run.search(parsed.tree(), from)?;
    shared.steps = run.steps;
    match found {
        None => Ok(None),
        Some(hit) => Ok(Some(MatchSpan {
            start: hit.start,
            end: hit.end,
            caps: hit.caps,
        })),
    }
}

fn refuse_if_late(deadline: Option<Instant>, started: Option<Instant>) -> Result<(), MatchError> {
    let (Some(deadline), Some(started)) = (deadline, started) else {
        return Ok(());
    };
    let now = Instant::now();
    if now < deadline {
        return Ok(());
    }
    record_timeout(started, now);
    Err(MatchError::Timeout {
        message: TIMEOUT_MESSAGE.to_owned(),
    })
}

fn record_timeout(started: Instant, now: Instant) {
    let observed =
        u64::try_from(now.saturating_duration_since(started).as_millis()).unwrap_or(u64::MAX);
    ferroan_diag::refuse(
        ferroan_diag::REGEX_MATCH_TIMEOUT,
        ferroan_diag::Kind::Hard,
        MATCH_TIMEOUT_MS,
        observed,
        "regex.match",
    );
}

/// UTF-16 length of `text`, without allocating a second copy.
pub(crate) fn utf16_len(text: &str) -> u64 {
    let mut count = 0u64;
    for _ in text.encode_utf16() {
        count = count.saturating_add(1);
    }
    count
}

pub(crate) fn char_limit(
    id: &'static str,
    configured: u64,
    observed: u64,
    route: &str,
) -> MatchError {
    ferroan_diag::refuse(id, ferroan_diag::Kind::Hard, configured, observed, route);
    MatchError::Limit { id }
}

/// Copy `subject` only after its UTF-16 length is inside the cap.
pub(crate) fn encode_subject(subject: &str) -> Result<Vec<u16>, MatchError> {
    let observed = utf16_len(subject);
    let configured = u64::from(crate::SUBJECT_CHAR_LIMIT);
    if observed > configured {
        return Err(char_limit(
            ferroan_diag::REGEX_SUBJECT_CHARS,
            configured,
            observed,
            "regex.subject",
        ));
    }
    let mut units = Vec::new();
    if let Ok(room) = usize::try_from(observed) {
        units.reserve(room);
    }
    units.extend(subject.encode_utf16());
    Ok(units)
}

fn push_groups(
    out: &mut Vec<Capture>,
    parsed: &Parsed,
    caps: &[Option<(usize, usize)>],
    units: &[u16],
    kept: &mut u64,
) -> Result<(), MatchError> {
    let slots = slot_map(parsed.group_numbers());
    for group in parsed.enumerated_groups() {
        let EnumeratedGroup::Slot { number, .. } = group else {
            continue;
        };
        let Some(slot) = slots.get(number).copied() else {
            continue;
        };
        let Some(Some((start, end))) = caps.get(slot).copied() else {
            continue;
        };
        let Some(slice) = units.get(start..end) else {
            continue;
        };
        let Ok(index) = i32::try_from(start) else {
            continue;
        };
        let extra = u64::try_from(slice.len()).unwrap_or(u64::MAX);
        let next = kept.saturating_add(extra);
        let configured = u64::from(crate::CAPTURE_CHAR_LIMIT);
        if next > configured {
            return Err(char_limit(
                ferroan_diag::REGEX_CAPTURE_CHARS,
                configured,
                next,
                "regex.capture",
            ));
        }
        let record_cap = u64::from(crate::CAPTURE_RECORD_LIMIT);
        let records = u64::try_from(out.len()).unwrap_or(u64::MAX);
        if records >= record_cap {
            return Err(char_limit(
                ferroan_diag::REGEX_CAPTURE_RECORDS,
                record_cap,
                records.saturating_add(1),
                "regex.capture",
            ));
        }
        out.push(Capture {
            index,
            units: slice.to_vec(),
        });
        *kept = next;
    }
    Ok(())
}

struct Run<'a> {
    input: &'a [u16],
    numbers: &'a [i32],
    caps: Slots,
    /// Group number to slot, built once per search.
    slots: HashMap<i32, usize>,
    origin: usize,
    fault: Option<MatchError>,
    /// Lookbehind consumes toward the start of the subject.
    rtl: bool,
    deadline: Option<Instant>,
    started: Option<Instant>,
    steps: u32,
}

pub(crate) fn clock(timeout: Option<Duration>) -> (Option<Instant>, Option<Instant>) {
    let Some(limit) = timeout else {
        return (None, None);
    };
    let started = Instant::now();
    (started.checked_add(limit), Some(started))
}

impl<'a> Run<'a> {
    fn search(&mut self, root: &Node, from: usize) -> Result<Option<Hit>, MatchError> {
        self.slots = slot_map(self.numbers);
        let mut pos = from;
        loop {
            self.caps.fill(None);
            self.fault = None;
            self.rtl = false;
            if let Some(hit) = drive(self, root, pos)? {
                return Ok(Some(hit));
            }
            if pos >= self.input.len() {
                return Ok(None);
            }
            pos += 1;
        }
    }

    /// Checked once per queued node. The deadline is also read at the start of
    /// each search. Inside one search it is read every 1,024 steps.
    fn note_time(&mut self) -> bool {
        let (Some(deadline), Some(started)) = (self.deadline, self.started) else {
            return true;
        };
        self.steps = self.steps.wrapping_add(1);
        if self.steps & TIME_STEPS.wrapping_sub(1) != 0 {
            return true;
        }
        let now = Instant::now();
        if now < deadline {
            return true;
        }
        record_timeout(started, now);
        self.fault = Some(MatchError::Timeout {
            message: TIMEOUT_MESSAGE.to_owned(),
        });
        false
    }

    fn anchor(&self, anchor: crate::tree::Anchor, pos: usize) -> bool {
        use crate::tree::Anchor;
        match anchor {
            Anchor::Beginning => pos == 0,
            Anchor::Bol => {
                pos == 0 || self.input.get(pos.wrapping_sub(1)).copied() == Some(u16::from(b'\n'))
            }
            Anchor::Eol => {
                pos == self.input.len() || self.input.get(pos).copied() == Some(u16::from(b'\n'))
            }
            Anchor::EndZ => {
                pos == self.input.len()
                    || (pos + 1 == self.input.len()
                        && self.input.get(pos).copied() == Some(u16::from(b'\n')))
            }
            Anchor::End => pos == self.input.len(),
            Anchor::Start => pos == self.origin,
            Anchor::Boundary => self.word_edge(pos),
            Anchor::NonBoundary => !self.word_edge(pos),
        }
    }

    fn word_edge(&self, pos: usize) -> bool {
        let left = pos > 0 && self.input.get(pos - 1).copied().is_some_and(class::is_word);
        let right = self.input.get(pos).copied().is_some_and(class::is_word);
        left != right
    }
}

#[derive(Clone, Copy)]
struct Bound {
    min: usize,
    max: usize,
    lazy: bool,
}

#[derive(Clone, Copy)]
enum Todo<'n> {
    Node(&'n Node),
    CaptureEnd {
        slot: usize,
        start: usize,
    },
    /// `count` iterations are done. `start` is where the latest one began.
    Quant {
        child: &'n Node,
        bound: Bound,
        count: usize,
        start: usize,
    },
}

enum ChoiceKind<'n> {
    Alt {
        children: &'n [Node],
        index: usize,
    },
    /// Greedy quantifier: the longer attempt failed, so stop and run the rest.
    Stop,
    /// Lazy quantifier: the rest failed, so take one more iteration.
    More {
        child: &'n Node,
        bound: Bound,
        count: usize,
    },
}

/// No continuation frame.
const NO_FRAME: usize = usize::MAX;

/// One queued node. `parent` is the frame under it, so a choice keeps an index.
///
/// `roots` counts choices and assertion heads saved at this index. `live_children`
/// counts frames that still name this one as `parent` and have not been reused.
/// A frame is reused when it has left the active continuation and both counts
/// are zero.
struct Frame<'n> {
    todo: Todo<'n>,
    parent: usize,
    on_stack: bool,
    roots: u32,
    live_children: u32,
    vacant: bool,
}

/// A capture write. Undoing a choice restores `previous`.
struct Crawl {
    slot: usize,
    previous: Option<(usize, usize)>,
}

struct Choice<'n> {
    pos: usize,
    /// Continuation at the moment the choice was armed.
    head: usize,
    /// Capture-log length at that moment.
    log_len: usize,
    rtl: bool,
    kind: ChoiceKind<'n>,
}

struct Vm<'n, 'r, 'a> {
    run: &'r mut Run<'a>,
    pos: usize,
    frames: Vec<Frame<'n>>,
    /// Indices whose storage can be reused.
    free: Vec<usize>,
    /// Frames handed out during this attempt, including reused slots.
    #[cfg(test)]
    pushed: usize,
    /// Frames inspected while putting a saved continuation back on the stack.
    #[cfg(test)]
    ancestor_visits: usize,
    head: usize,
    /// Assertion heads saved by `first_match`, oldest first.
    pins: Vec<usize>,
    log: Vec<Crawl>,
    bt: Vec<Choice<'n>>,
}

fn drive(run: &mut Run<'_>, root: &Node, from: usize) -> Result<Option<Hit>, MatchError> {
    let mut vm = Vm {
        run,
        pos: from,
        frames: Vec::new(),
        free: Vec::new(),
        #[cfg(test)]
        pushed: 0,
        #[cfg(test)]
        ancestor_visits: 0,
        head: NO_FRAME,
        pins: Vec::new(),
        log: Vec::new(),
        bt: Vec::new(),
    };
    vm.push_todo(Todo::Node(root));
    let matched = vm.loop_todos();
    #[cfg(test)]
    record_frames(vm.live_frames(), vm.pushed, vm.ancestor_visits);
    if !matched? {
        return Ok(None);
    }
    let end = vm.pos;
    let caps = vm.run.caps.clone();
    Ok(Some(Hit {
        start: from,
        end,
        caps,
    }))
}

impl<'n, 'r, 'a> Vm<'n, 'r, 'a> {
    fn loop_todos(&mut self) -> Result<bool, MatchError> {
        loop {
            if self.run.fault.is_some() || !self.run.note_time() {
                let Some(error) = self.run.fault.clone() else {
                    return Err(MatchError::Unsupported);
                };
                return Err(error);
            }
            let Some(todo) = self.pop_todo() else {
                return Ok(true);
            };
            let ok = match todo {
                Todo::Node(node) => self.step(node)?,
                Todo::CaptureEnd { slot, start } => {
                    self.close_capture(slot, start);
                    true
                }
                Todo::Quant {
                    child,
                    bound,
                    count,
                    start,
                } => self.step_quant(child, bound, count, start),
            };
            if !ok && !self.undo()? {
                return Ok(false);
            }
        }
    }

    fn undo(&mut self) -> Result<bool, MatchError> {
        let Some(choice) = self.bt.pop() else {
            return Ok(false);
        };
        self.pos = choice.pos;
        self.run.rtl = choice.rtl;
        // The first already-active ancestor belongs to both continuations.
        // Keep that suffix active while releasing the abandoned prefix.
        let shared = self.restore_stack(choice.head);
        self.release_continuation(self.head, shared);
        self.release_root(choice.head);
        self.head = choice.head;
        self.undo_log(choice.log_len);
        self.apply(choice.kind);
        Ok(true)
    }

    fn push_todo(&mut self, todo: Todo<'n>) {
        #[cfg(test)]
        {
            self.pushed = self.pushed.saturating_add(1);
        }
        let parent = self.head;
        let Some(index) = self.free.pop() else {
            self.frames.push(Frame {
                todo,
                parent,
                on_stack: true,
                roots: 0,
                live_children: 0,
                vacant: false,
            });
            let index = self.frames.len().saturating_sub(1);
            self.attach(parent);
            self.head = index;
            return;
        };
        if let Some(frame) = self.frames.get_mut(index) {
            *frame = Frame {
                todo,
                parent,
                on_stack: true,
                roots: 0,
                live_children: 0,
                vacant: false,
            };
        }
        self.attach(parent);
        self.head = index;
    }

    fn attach(&mut self, parent: usize) {
        if parent == NO_FRAME {
            return;
        }
        if let Some(frame) = self.frames.get_mut(parent) {
            frame.live_children = frame.live_children.saturating_add(1);
        }
    }

    fn pop_todo(&mut self) -> Option<Todo<'n>> {
        if self.head == NO_FRAME {
            return None;
        }
        let index = self.head;
        let todo = self.frames.get(index)?.todo;
        let parent = self.frames.get(index)?.parent;
        self.head = parent;
        if let Some(frame) = self.frames.get_mut(index) {
            frame.on_stack = false;
        }
        self.try_free(index);
        Some(todo)
    }

    /// Mark `index` active, and stop at the first frame that already is.
    ///
    /// Ancestors of an active frame are active too, so a backtrack does not
    /// walk a suffix whose lifetime did not change.
    fn restore_stack(&mut self, mut index: usize) -> usize {
        while index != NO_FRAME {
            #[cfg(test)]
            {
                self.ancestor_visits = self.ancestor_visits.saturating_add(1);
            }
            let frame = &mut self.frames[index];
            if frame.on_stack {
                return index;
            }
            frame.on_stack = true;
            index = frame.parent;
        }
        NO_FRAME
    }

    /// Take `index` and its ancestors off the stack, stopping before `keep`.
    fn release_continuation(&mut self, mut index: usize, keep: usize) {
        while index != NO_FRAME && index != keep {
            let Some(frame) = self.frames.get(index) else {
                return;
            };
            let parent = frame.parent;
            if let Some(frame) = self.frames.get_mut(index) {
                frame.on_stack = false;
            }
            self.try_free(index);
            index = parent;
        }
    }

    /// Drop one choice or assertion pin that saved `head`.
    fn release_root(&mut self, head: usize) {
        if head == NO_FRAME {
            return;
        }
        let Some(frame) = self.frames.get_mut(head) else {
            return;
        };
        if frame.vacant || frame.roots == 0 {
            return;
        }
        frame.roots -= 1;
        self.try_free(head);
    }

    /// Reuse `index` and any ancestor the release just left unreachable.
    ///
    /// The walk is a loop so a deep continuation does not grow the native stack.
    fn try_free(&mut self, mut index: usize) {
        loop {
            if index == NO_FRAME {
                return;
            }
            let Some(frame) = self.frames.get(index) else {
                return;
            };
            if frame.on_stack || frame.roots > 0 || frame.live_children > 0 || frame.vacant {
                return;
            }
            let parent = frame.parent;
            if let Some(frame) = self.frames.get_mut(index) {
                frame.vacant = true;
            }
            self.free.push(index);
            if parent == NO_FRAME {
                return;
            }
            if let Some(frame) = self.frames.get_mut(parent) {
                frame.live_children = frame.live_children.saturating_sub(1);
            }
            index = parent;
        }
    }

    #[cfg(test)]
    fn live_frames(&self) -> usize {
        self.frames.len().saturating_sub(self.free.len())
    }

    /// Pin `head` and report whether this call pushed a pin.
    ///
    /// An empty head has nothing to keep, and it must not pop an outer pin.
    fn pin_head(&mut self, head: usize) -> bool {
        if head == NO_FRAME {
            return false;
        }
        if let Some(frame) = self.frames.get_mut(head) {
            frame.roots = frame.roots.saturating_add(1);
        }
        self.pins.push(head);
        true
    }

    fn unpin_head(&mut self) {
        let Some(head) = self.pins.pop() else {
            return;
        };
        self.release_root(head);
    }

    fn slot(&self, number: i32) -> Option<usize> {
        self.run.slots.get(&number).copied()
    }

    fn undo_log(&mut self, len: usize) {
        while self.log.len() > len {
            let Some(entry) = self.log.pop() else {
                break;
            };
            if let Some(cell) = self.run.caps.get_mut(entry.slot) {
                *cell = entry.previous;
            }
        }
    }

    fn apply(&mut self, kind: ChoiceKind<'n>) {
        match kind {
            ChoiceKind::Stop => {}
            ChoiceKind::Alt { children, index } => {
                self.arm_alt(children, index);
            }
            ChoiceKind::More {
                child,
                bound,
                count,
            } => {
                self.schedule(child, bound, count.saturating_add(1), self.pos);
            }
        }
    }

    fn push_choice(&mut self, kind: ChoiceKind<'n>) {
        if self.head != NO_FRAME
            && let Some(frame) = self.frames.get_mut(self.head)
        {
            frame.roots = frame.roots.saturating_add(1);
        }
        self.bt.push(Choice {
            pos: self.pos,
            head: self.head,
            log_len: self.log.len(),
            rtl: self.run.rtl,
            kind,
        });
    }

    fn arm_alt(&mut self, children: &'n [Node], index: usize) {
        let Some(node) = children.get(index) else {
            return;
        };
        if index.saturating_add(1) < children.len() {
            self.push_choice(ChoiceKind::Alt {
                children,
                index: index.saturating_add(1),
            });
        }
        self.push_todo(Todo::Node(node));
    }

    fn schedule(&mut self, child: &'n Node, bound: Bound, count: usize, start: usize) {
        self.push_todo(Todo::Quant {
            child,
            bound,
            count,
            start,
        });
        self.push_todo(Todo::Node(child));
    }

    fn close_capture(&mut self, slot: usize, start: usize) {
        let end = self.pos;
        let (lo, hi) = if end >= start {
            (start, end)
        } else {
            (end, start)
        };
        self.write_cap(slot, Some((lo, hi)));
    }

    fn write_cap(&mut self, slot: usize, value: Option<(usize, usize)>) {
        let Some(cell) = self.run.caps.get_mut(slot) else {
            return;
        };
        self.log.push(Crawl {
            slot,
            previous: *cell,
        });
        *cell = value;
    }

    fn fault(&mut self) -> Result<bool, MatchError> {
        self.run.fault = Some(MatchError::Unsupported);
        Err(MatchError::Unsupported)
    }

    fn step(&mut self, node: &'n Node) -> Result<bool, MatchError> {
        match node {
            Node::Empty => Ok(true),
            Node::Text(units) => Ok(self.eat(units, false)),
            Node::Char(ch) => Ok(self.eat_one(|unit| unit == *ch)),
            Node::Not(ch) => Ok(self.eat_one(|unit| unit != *ch)),
            Node::Class(set) => Ok(self.eat_one(|unit| contains(set, unit))),
            Node::Anchor(anchor) => Ok(self.run.anchor(*anchor, self.pos)),
            Node::Backref { slot, ignore_case } => self.backref(*slot, *ignore_case),
            Node::Concat(children) => {
                for child in children.iter().rev() {
                    self.push_todo(Todo::Node(child));
                }
                Ok(true)
            }
            Node::Alternate(children) => {
                if children.is_empty() {
                    return Ok(false);
                }
                self.arm_alt(children, 0);
                Ok(true)
            }
            Node::Quant {
                min,
                max,
                lazy,
                child,
            } => {
                let bound = Bound {
                    min: usize::try_from(*min).unwrap_or(0),
                    max: usize::try_from(*max).unwrap_or(0),
                    lazy: *lazy,
                };
                Ok(self.open_quant(child, bound, 0, self.pos))
            }
            Node::Capture { number, child } => {
                let Some(slot) = self.slot(*number) else {
                    return Ok(false);
                };
                self.push_todo(Todo::CaptureEnd {
                    slot,
                    start: self.pos,
                });
                self.push_todo(Todo::Node(child));
                Ok(true)
            }
            Node::Hold(child) => self.condition(child),
            Node::Balance(_) => self.fault(),
            Node::Look {
                behind,
                negative,
                child,
            } => {
                if *behind {
                    self.look_behind(*negative, child)
                } else {
                    self.look_ahead(*negative, child)
                }
            }
            Node::Atomic(child) => self.atomic(child),
            Node::Cond { slot, yes, no } => {
                let defined = self
                    .slot(*slot)
                    .and_then(|index| self.run.caps.get(index).copied())
                    .flatten()
                    .is_some();
                if defined {
                    self.push_todo(Todo::Node(yes));
                    Ok(true)
                } else if let Some(no) = no {
                    self.push_todo(Todo::Node(no));
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
        }
    }

    /// An empty iteration below `min` repeats. Once `min` is met, further
    /// empty iterations stop, which is what `Branchcount` does.
    fn open_quant(&mut self, child: &'n Node, bound: Bound, count: usize, start: usize) -> bool {
        let empty = count > 0 && self.pos == start;
        if empty {
            if count < bound.min && count < bound.max {
                self.schedule(child, bound, count.saturating_add(1), self.pos);
                return true;
            }
            return count >= bound.min;
        }
        if bound.lazy && count >= bound.min {
            if count < bound.max {
                self.push_choice(ChoiceKind::More {
                    child,
                    bound,
                    count,
                });
            }
            return true;
        }
        if count < bound.max {
            if !bound.lazy && count >= bound.min {
                self.push_choice(ChoiceKind::Stop);
            }
            self.schedule(child, bound, count.saturating_add(1), self.pos);
            return true;
        }
        !bound.lazy && count >= bound.min
    }

    fn step_quant(&mut self, child: &'n Node, bound: Bound, count: usize, start: usize) -> bool {
        self.open_quant(child, bound, count, start)
    }

    fn backref(&mut self, slot: i32, fold: bool) -> Result<bool, MatchError> {
        let Some(index) = self.slot(slot) else {
            return Ok(false);
        };
        let Some(Some((start, end))) = self.run.caps.get(index).copied() else {
            return Ok(false);
        };
        let Some(text) = self.run.input.get(start..end) else {
            return Ok(false);
        };
        let text = text.to_vec();
        Ok(self.eat(&text, fold))
    }

    fn eat(&mut self, units: &[u16], fold: bool) -> bool {
        if self.run.rtl {
            if self.pos < units.len() {
                return false;
            }
            let start = self.pos - units.len();
            let Some(have) = self.run.input.get(start..self.pos) else {
                return false;
            };
            if !same(have, units, fold) {
                return false;
            }
            self.pos = start;
            return true;
        }
        let Some(end) = self.pos.checked_add(units.len()) else {
            return false;
        };
        let Some(have) = self.run.input.get(self.pos..end) else {
            return false;
        };
        if !same(have, units, fold) {
            return false;
        }
        self.pos = end;
        true
    }

    fn eat_one(&mut self, pred: impl Fn(u16) -> bool) -> bool {
        if self.run.rtl {
            let Some(&unit) = self
                .pos
                .checked_sub(1)
                .and_then(|index| self.run.input.get(index))
            else {
                return false;
            };
            if !pred(unit) {
                return false;
            }
            self.pos -= 1;
            return true;
        }
        let Some(&unit) = self.run.input.get(self.pos) else {
            return false;
        };
        if !pred(unit) {
            return false;
        }
        self.pos += 1;
        true
    }

    /// First success of `child`, then the child is not tried again.
    ///
    /// The child's leftover choices are dropped. A failure undoes the captures
    /// the child wrote. A success leaves those writes in the log, so an outer
    /// choice can still undo them.
    fn first_match(&mut self, child: &'n Node) -> Result<Option<usize>, MatchError> {
        let saved_head = self.head;
        // The outer continuation stays reachable while the child runs with an
        // empty head, and while the child's choices are discarded below.
        // An empty saved head pushes no pin, so this return must not pop one.
        let pinned = self.pin_head(saved_head);
        #[cfg(test)]
        if saved_head == NO_FRAME {
            INNER_PINS_ENTER.set(self.pins.len());
        }
        // The child must not undo a choice that belongs to the caller.
        let saved_bt = std::mem::take(&mut self.bt);
        let saved_pos = self.pos;
        let saved_log = self.log.len();
        let saved_rtl = self.run.rtl;
        self.head = NO_FRAME;
        self.push_todo(Todo::Node(child));
        let found = self.loop_todos();
        let end = self.pos;
        let child_bt = std::mem::replace(&mut self.bt, saved_bt);
        self.release_continuation(self.head, NO_FRAME);
        self.head = saved_head;
        if pinned {
            self.unpin_head();
        }
        #[cfg(test)]
        if saved_head == NO_FRAME {
            INNER_PINS_LEAVE.set(self.pins.len());
        }
        for choice in child_bt {
            self.release_root(choice.head);
        }
        self.pos = saved_pos;
        self.run.rtl = saved_rtl;
        match found {
            Ok(true) => Ok(Some(end)),
            Ok(false) => {
                self.undo_log(saved_log);
                Ok(None)
            }
            Err(error) => {
                self.undo_log(saved_log);
                Err(error)
            }
        }
    }

    fn look_ahead(&mut self, negative: bool, child: &'n Node) -> Result<bool, MatchError> {
        let outer = self.run.rtl;
        let saved_log = self.log.len();
        self.run.rtl = false;
        let hit = self.first_match(child);
        self.run.rtl = outer;
        let hit = hit?;
        if negative {
            self.undo_log(saved_log);
            return Ok(hit.is_none());
        }
        Ok(hit.is_some())
    }

    fn look_behind(&mut self, negative: bool, child: &'n Node) -> Result<bool, MatchError> {
        let outer = self.run.rtl;
        let saved_log = self.log.len();
        self.run.rtl = true;
        let hit = self.first_match(child);
        self.run.rtl = outer;
        let hit = hit?;
        if negative {
            self.undo_log(saved_log);
            return Ok(hit.is_none());
        }
        Ok(hit.is_some())
    }

    fn atomic(&mut self, child: &'n Node) -> Result<bool, MatchError> {
        match self.first_match(child)? {
            Some(end) => {
                self.pos = end;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    fn condition(&mut self, child: &'n Node) -> Result<bool, MatchError> {
        let Node::Alternate(parts) = child else {
            return self.fault();
        };
        let Some(test) = parts.first() else {
            return self.fault();
        };
        let hit = self.first_match(test)?;
        if hit.is_some() {
            if let Some(yes) = parts.get(1) {
                self.push_todo(Todo::Node(yes));
            }
            return Ok(true);
        }
        if let Some(no) = parts.get(2) {
            self.push_todo(Todo::Node(no));
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

#[cfg(test)]
thread_local! {
    static LIVE_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PUSHED_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ANCESTOR_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INNER_PINS_ENTER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INNER_PINS_LEAVE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn record_frames(live: usize, pushed: usize, ancestors: usize) {
    LIVE_FRAMES.set(live);
    PUSHED_FRAMES.set(pushed);
    ANCESTOR_VISITS.set(ancestors);
}

/// One `Regex.Match` attempt, without `NextMatch`.
#[cfg(test)]
fn retention_of(pattern: &str, subject: &str) -> Result<(usize, usize, usize, bool), MatchError> {
    INNER_PINS_ENTER.set(0);
    INNER_PINS_LEAVE.set(0);
    let parsed = crate::parse(pattern).map_err(match_parse)?;
    let units: Vec<u16> = subject.encode_utf16().collect();
    let slots = slot_len(&parsed)?;
    let mut run = Run {
        input: &units,
        numbers: parsed.group_numbers(),
        caps: vec![None; slots],
        slots: slot_map(parsed.group_numbers()),
        origin: 0,
        fault: None,
        rtl: false,
        deadline: None,
        started: None,
        steps: 0,
    };
    let hit = run.search(parsed.tree(), 0)?;
    Ok((
        LIVE_FRAMES.get(),
        PUSHED_FRAMES.get(),
        ANCESTOR_VISITS.get(),
        hit.is_some(),
    ))
}

fn same(have: &[u16], need: &[u16], fold: bool) -> bool {
    if fold {
        folded_eq(have, need)
    } else {
        have == need
    }
}

fn folded_eq(have: &[u16], need: &[u16]) -> bool {
    if have.len() != need.len() {
        return false;
    }
    for (&left, &right) in have.iter().zip(need) {
        if left == right {
            continue;
        }
        let left_set = class::equivalences(left);
        let right_set = class::equivalences(right);
        let left_has = left_set.as_deref().is_some_and(|set| set.contains(&right));
        let right_has = right_set.as_deref().is_some_and(|set| set.contains(&left));
        if !left_has && !right_has {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod retained {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{captures, retention_of};

    /// Fixed-length successes used to retain `2n + 3` frames after the
    /// continuation and the choice list were both empty.
    #[test]
    fn a_fixed_length_match_reuses_every_frame() {
        for length in [8_usize, 16, 32] {
            let pattern = format!("a{{{length}}}");
            let subject = "a".repeat(length);
            let (live, pushed, _, hit) = retention_of(&pattern, &subject).expect("drive");
            assert!(hit, "length {length} did not match");
            assert_eq!(
                live, 0,
                "length {length} retained {live} after {pushed} pushes"
            );
            assert!(
                pushed > length,
                "length {length} pushed only {pushed} frames"
            );
            let found = captures(&pattern, &subject, 0).expect("match");
            let whole = found.first().expect("group");
            assert_eq!(whole.index, 0);
            assert_eq!(whole.units.len(), length);
        }
    }

    #[test]
    fn a_lookbehind_keeps_its_capture_and_reuses_frames() {
        let (live, _, _, hit) = retention_of("(?<=aaaa)b", "aaaab").expect("drive");
        assert!(hit);
        assert_eq!(live, 0);
        let found = captures("(?<=aaaa)b", "aaaab", 0).expect("match");
        let whole = found.first().expect("group");
        assert_eq!(whole.units, vec![u16::from(b'b')]);
    }

    #[test]
    fn an_alternation_that_backtracks_still_matches() {
        let found = captures("(a|b){4}", "abba", 0).expect("match");
        let whole = found.first().expect("group");
        assert_eq!(whole.units.len(), 4);
        assert_eq!(found.len(), 2);
    }

    /// The first branch fails and the fallback matches. Both lengths used to
    /// leave `2n + 1` frames live after the head, the choices and the pins
    /// were empty.
    #[test]
    fn a_failed_alternative_reuses_every_frame() {
        for length in [8_usize, 16, 32] {
            let pattern = format!("a{{{length}}}|b{{{length}}}");
            let subject = "b".repeat(length);
            let (live, _, _, hit) = retention_of(&pattern, &subject).expect("drive");
            assert!(hit, "length {length} did not match");
            assert_eq!(live, 0, "length {length} retained {live}");
            let found = captures(&pattern, &subject, 0).expect("match");
            let whole = found.first().expect("group");
            assert_eq!(whole.units.len(), length);
        }
    }

    /// Each negative lookahead fails its child and succeeds. The length used
    /// to be the number of frames still live at the end.
    #[test]
    fn a_failing_negative_lookahead_reuses_every_frame() {
        for length in [8_usize, 16, 32] {
            let pattern = format!("(?:(?!a)b){{{length}}}");
            let subject = "b".repeat(length);
            let (live, _, _, hit) = retention_of(&pattern, &subject).expect("drive");
            assert!(hit, "length {length} did not match");
            assert_eq!(live, 0, "length {length} retained {live}");
        }
    }

    /// The inner assertion saves an empty head, so it must not pop the pin the
    /// outer assertion still holds.
    #[test]
    fn a_nested_lookahead_keeps_the_outer_pin() {
        let (live, _, _, hit) = retention_of("(?=(?=a))a", "a").expect("drive");
        assert!(hit);
        assert_eq!(live, 0);
        assert_eq!(super::INNER_PINS_ENTER.get(), 1);
        assert_eq!(super::INNER_PINS_LEAVE.get(), 1);
        let found = captures("(?=(?=a))a", "a", 0).expect("match");
        let whole = found.first().expect("group");
        assert_eq!(whole.units, vec![u16::from(b'a')]);
    }

    #[test]
    fn backtracking_after_a_matched_arm_keeps_the_shared_suffix() {
        for length in [8_usize, 16, 32] {
            let pattern = "(?:a|ab)c".repeat(length);
            let subject = "abc".repeat(length);
            let (live, pushed, visits, hit) = retention_of(&pattern, &subject).expect("drive");
            assert!(hit);
            assert_eq!(live, 0);
            assert!(
                visits <= pushed,
                "{visits} restoration visits for {pushed} pushes"
            );
        }
    }

    /// Each fallback used to walk every ancestor of the saved continuation.
    /// Eight choices walked 36, sixteen walked 136, and thirty-two walked 528.
    #[test]
    fn backtracking_does_not_walk_the_saved_suffix() {
        for length in [8_usize, 16, 32] {
            let pattern = format!("(a|b){{{length}}}");
            let subject = "b".repeat(length);
            let (live, _, visits, hit) = retention_of(&pattern, &subject).expect("drive");
            assert!(hit, "length {length} did not match");
            assert_eq!(live, 0, "length {length} retained {live}");
            assert!(
                visits <= length,
                "length {length} inspected {visits} ancestors"
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod deadline_tests {
    use std::time::{Duration, Instant};

    use super::{MatchError, SharedDeadline, next_span, prepare};

    /// Pattern `a` finishes in a handful of steps, under the 1,024-step clock
    /// read. An already expired replace deadline has to stop every one of
    /// those searches.
    #[test]
    fn an_expired_deadline_stops_every_short_search() {
        let (parsed, slots) = prepare("a").expect("pattern");
        let units = vec![u16::from(b'a'); 64];
        let deadline = Instant::now() - Duration::from_millis(5);
        let started = deadline - super::MATCH_TIMEOUT;
        let mut clock = SharedDeadline {
            deadline: Some(deadline),
            started: Some(started),
            steps: 0,
        };
        for index in 0..32 {
            let error = match next_span(&parsed, &units, slots, 0, 0, &mut clock) {
                Err(error) => error,
                Ok(_) => panic!("search {index} returned a match"),
            };
            assert!(
                matches!(error, MatchError::Timeout { .. }),
                "search {index}: {error}"
            );
        }
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod first_match_tests {
    use super::{MatchError, captures_timeout, first_match_timeout, is_match_timeout};

    /// The subject is forty `b` characters behind an `a`, and the wrap
    /// `^a|(b+)+c$` has no grouping, so the first branch matches `a` at unit 0
    /// in no time and the second branch's nested quantifier is only reached by
    /// a search after it. The pin reads that first match and answers 1; a walk
    /// past it runs out of time. Measured on .NET 10.0.14 and 10.0.15, whose
    /// two recordings differ only in their timings: `Match` answers Index 0
    /// Length 1 in single-digit milliseconds where `Match` and `NextMatch` to
    /// the end raise `RegexMatchTimeoutException` past the deadline, and the
    /// crate answers the same pair here (docs/found/Q347.md).
    #[test]
    fn the_first_match_answers_where_the_walk_would_time_out() {
        let subject = format!("a{}", "b".repeat(40));
        let pattern = "^a|(b+)+c$";
        let first = first_match_timeout(pattern, &subject, 0).expect("the first match");
        assert_eq!(first.len(), 1, "the whole match is the only group");
        assert_eq!(first[0].index, 0);
        assert_eq!(
            first[0].units,
            vec![u16::from(b'a')],
            "the first branch's unit"
        );
        assert!(
            matches!(
                captures_timeout(pattern, &subject, 0),
                Err(MatchError::Timeout { .. })
            ),
            "the walk past that first match is the shape that times out"
        );
    }

    /// Where neither entry reaches the deadline the two agree, group for
    /// group, so the difference the test above measures is the deadline and not
    /// the read. The four shapes carry a plain whole match, the ungrouped wrap
    /// whose first match starts past unit 0, a pattern with groups, and a
    /// quantifier whose match is the whole subject.
    #[test]
    fn the_two_entries_agree_where_neither_times_out() {
        for (pattern, subject) in [
            ("^abc$", "abc"),
            ("^x|y$", "ay"),
            ("^(a)(b)$", "ab"),
            ("^a*$", "aaa"),
        ] {
            let first = first_match_timeout(pattern, subject, 0)
                .unwrap_or_else(|error| panic!("{pattern} on {subject:?}: {error}"));
            let walked = captures_timeout(pattern, subject, 0)
                .unwrap_or_else(|error| panic!("{pattern} on {subject:?}: {error}"));
            assert_eq!(
                walked.len(),
                first.len(),
                "{pattern} on {subject:?}: one match in both"
            );
            for (one, many) in first.iter().zip(&walked) {
                assert_eq!(one, many, "{pattern} on {subject:?}");
            }
        }
    }

    /// A zero-length first match carries no units, which is how the pin's
    /// `Length != 0` answers 0 for it. `is_match_timeout` says true here, so
    /// the boolean is not this read.
    #[test]
    fn a_zero_length_first_match_carries_no_units() {
        let first = first_match_timeout("^a*$", "\n", 0).expect("a match");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].index, 0);
        assert!(first[0].units.is_empty(), "the empty match");
        assert!(
            is_match_timeout("^a*$", "\n", 0).expect("the same search"),
            "the boolean would answer true where the length answers 0"
        );
    }

    /// No match at all carries no captures, and the search that passes the
    /// deadline raises the timeout the script shout carries.
    #[test]
    fn no_match_and_a_late_first_search() {
        assert!(
            first_match_timeout("^a*$", "b\n", 0)
                .expect("a search")
                .is_empty(),
            "no match"
        );
        assert!(matches!(
            first_match_timeout("^(a+)+b$", &"a".repeat(30), 0),
            Err(MatchError::Timeout { .. })
        ));
    }

    /// A start past the subject is the argument error the other entries raise,
    /// and an invalid pattern is the parse error, before the search.
    #[test]
    fn the_start_and_the_pattern_are_refused_as_the_others_refuse_them() {
        assert!(matches!(
            first_match_timeout("a", "ab", 3),
            Err(MatchError::Argument { .. })
        ));
        assert!(matches!(
            first_match_timeout("(a", "ab", 0),
            Err(MatchError::Invalid { .. })
        ));
    }
}
