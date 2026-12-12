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
//! ends that loop. [`is_match_timeout`] stops after the first match. A subject
//! longer than 65,536 UTF-16 code units is refused before it is copied, and
//! the copied captures stop at that same length. The list of stored records,
//! including a successful group whose value is empty, stops at 65,536.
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
use crate::{CaseMapping, EnumeratedGroup, Node, ParseError, Parsed, parse_with};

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

/// The deadline one match runs under, the limit id and route a timeout reports,
/// and the subject cap the call's subjects are measured against.
///
/// [`MatchBound::DEFAULT`] is [D131]'s 250 ms under `regex.match-timeout`, the bound
/// the `os` regex calls and `iwMatchString` use. A caller that runs the same
/// engine under a bound of its own — a linkset pattern match, which
/// [section 5 item 15](../../../docs/plans/PHASE5-REGION-FEATURES.md) bounds
/// separately — passes its own id, so the readout names the row that set it
/// instead of the script calls.
///
/// The subject cap travels with the bound for the same reason. .NET has no
/// subject cap, so the only reason to have one is Ferroan's own, and a caller
/// whose subjects are already bounded elsewhere — a linkset key, which the
/// store's own account bounds — needs a cap that does not refuse them. A cap
/// below what the caller can legitimately hold turns a bound into a divergence
/// from the pin, and in a call that deletes as it matches, into lost data.
///
/// [D131]: ../../../docs/DECISIONS.md
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchBound {
    /// The `docs/LIMITS.md` id a timeout reports.
    pub id: &'static str,
    /// The deadline in milliseconds. The readout's configured value.
    pub millis: u64,
    /// The route the readout names.
    pub route: &'static str,
    /// Most UTF-16 code units a subject may have before this bound refuses it.
    /// The readout's configured value.
    pub subject_units: u32,
    /// The `docs/LIMITS.md` id a subject refusal reports.
    pub subject_id: &'static str,
    /// The route a subject refusal's readout names.
    pub subject_route: &'static str,
}

impl MatchBound {
    /// D131's 250 ms under `regex.match-timeout`, and the 65,536-unit subject
    /// cap under `regex.subject-chars` that the script regex calls use.
    pub const DEFAULT: MatchBound = MatchBound {
        id: ferroan_diag::REGEX_MATCH_TIMEOUT,
        millis: MATCH_TIMEOUT_MS,
        route: "regex.match",
        subject_units: crate::SUBJECT_CHAR_LIMIT,
        subject_id: ferroan_diag::REGEX_SUBJECT_CHARS,
        subject_route: "regex.subject",
    };

    /// The deadline as a [`Duration`].
    pub const fn duration(self) -> Duration {
        Duration::from_millis(self.millis)
    }
}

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
    collect(
        pattern,
        subject,
        start,
        Some(MATCH_TIMEOUT),
        CaseMapping::CurrentCulture,
    )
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
    is_match_bounded(pattern, subject, start, MatchBound::DEFAULT)
}

/// `Regex.IsMatch` stopped at the caller's own [`MatchBound`].
///
/// This is [`is_match_timeout`] with a limit id, a deadline and a route of the
/// caller's choosing, for a call site that runs the same engine under a bound
/// registered under its own row. `Regex.IsMatch` semantics are otherwise
/// identical: the pattern is parsed before the subject, a balancing group is
/// refused, `startat` is checked against the subject, and the first match
/// decides the answer.
///
/// # Errors
///
/// The same errors as [`is_match_timeout`], and [`MatchError::Timeout`] carries
/// `RegexMatchTimeoutException.Message` when the first search passes the
/// caller's deadline. A timeout reports `bound.id`, and a subject past
/// `bound.subject_units` reports `bound.subject_id`.
pub fn is_match_bounded(
    pattern: &str,
    subject: &str,
    start: usize,
    bound: MatchBound,
) -> Result<bool, MatchError> {
    let prepared = prepare_match(pattern)?;
    let units = encode_subject_capped(subject, bound)?;
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    let mut clock = SharedDeadline::start(Some(bound.duration()), bound);
    Ok(next_span(
        &prepared.parsed,
        &units,
        prepared.slots,
        start,
        start,
        &mut clock,
    )?
    .is_some())
}

/// A pattern [`prepare_match`] accepted: the parse tree and the slot count.
///
/// One `Regex` in the pin is built once and asked about many subjects
/// (`LinksetData.cs` 208, 257 and 280 build one and loop). This is the same
/// shape on this side, so a caller that matches one pattern against many
/// subjects parses once instead of once per subject.
#[derive(Clone, Debug)]
pub struct PreparedMatch {
    parsed: Parsed,
    slots: usize,
}

/// Parse `pattern` the way `new Regex(pattern)` does under `RegexOptions.None`,
/// without matching anything.
///
/// That is [`CaseMapping::CurrentCulture`]. A linkset pattern method, which the
/// pin builds with `RegexOptions.CultureInvariant`, uses [`prepare_match_with`].
///
/// A pattern the runtime refuses is refused here, before any subject is read,
/// which is where the pin's constructor throws.
///
/// # Errors
///
/// The same errors [`is_match_bounded`] raises for its pattern:
/// [`MatchError::Invalid`] with `RegexParseException.Message`,
/// [`MatchError::Limit`] for a Ferroan bound, and [`MatchError::Unsupported`]
/// for a balancing group.
pub fn prepare_match(pattern: &str) -> Result<PreparedMatch, MatchError> {
    prepare_match_with(pattern, CaseMapping::CurrentCulture)
}

/// Parse `pattern` under `mapping`, the case mapping its `(?i)` folds with.
///
/// [`CaseMapping::Invariant`] is `RegexOptions.CultureInvariant`, which
/// `LinksetData.cs` 208, 257 and 280 build with, and [`CaseMapping::CurrentCulture`]
/// is `RegexOptions.None`, which `ScriptRegex.cs` 25–26 gives the script regex
/// calls.
///
/// # Errors
///
/// The same as [`prepare_match`].
pub fn prepare_match_with(
    pattern: &str,
    mapping: CaseMapping,
) -> Result<PreparedMatch, MatchError> {
    let (parsed, slots) = prepare_with(pattern, mapping)?;
    Ok(PreparedMatch { parsed, slots })
}

/// One deadline for a whole call, shared by every subject it matches.
///
/// [`is_match_bounded`] and [`is_match_timeout`] give each search its own
/// 250 ms, which is right for one match. A call that matches one pattern
/// against many subjects — a linkset key search — wants one deadline for the
/// whole call, as [`crate::replace_timeout`] gives one to a replacement: a
/// pattern that backtracks past it stops the call instead of restarting the
/// clock on every subject. The clock is read before the first search and again
/// every 1,024 steps inside one.
///
/// # Errors
///
/// [`MatchError::Limit`] when a subject passes the bound's `subject_units`,
/// reporting that bound's `subject_id`, and [`MatchError::Timeout`] with
/// `RegexMatchTimeoutException.Message` once the call's deadline passes. A
/// timeout reports the [`MatchBound`] the clock was built with.
pub struct MatchClock {
    inner: SharedDeadline,
}

impl MatchClock {
    /// A clock with `bound`'s deadline, started now.
    pub fn new(bound: MatchBound) -> Self {
        Self {
            inner: SharedDeadline::start(Some(bound.duration()), bound),
        }
    }

    /// `Regex.IsMatch` of one subject, under this call's deadline. `startat` is
    /// 0, which is what a search of a key list uses. The subject is measured
    /// against the bound this clock was built with, so a caller whose subjects
    /// are bounded elsewhere sets that cap here.
    pub fn is_match(
        &mut self,
        prepared: &PreparedMatch,
        subject: &str,
    ) -> Result<bool, MatchError> {
        let units = encode_subject_capped(subject, self.inner.bound)?;
        let span = next_span(
            &prepared.parsed,
            &units,
            prepared.slots,
            0,
            0,
            &mut self.inner,
        )?;
        Ok(span.is_some())
    }
}

fn collect(
    pattern: &str,
    subject: &str,
    start: usize,
    timeout: Option<Duration>,
    mapping: CaseMapping,
) -> Result<Vec<Capture>, MatchError> {
    let parsed = parse_with(pattern, mapping).map_err(match_parse)?;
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
            bound: MatchBound::DEFAULT,
            case: mapping,
        };
        match run.search(&parsed.tree, pos)? {
            None => break,
            Some(hit) => {
                push_groups(&mut found, &parsed, &hit, &units, &mut kept)?;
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
    prepare_with(pattern, CaseMapping::CurrentCulture)
}

pub(crate) fn prepare_with(
    pattern: &str,
    mapping: CaseMapping,
) -> Result<(Parsed, usize), MatchError> {
    let parsed = parse_with(pattern, mapping).map_err(match_parse)?;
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
    bound: MatchBound,
}

impl SharedDeadline {
    pub(crate) fn start(timeout: Option<Duration>, bound: MatchBound) -> Self {
        let (deadline, started) = clock(timeout);
        Self {
            deadline,
            started,
            steps: 0,
            bound,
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
    refuse_if_late(shared.deadline, shared.started, shared.bound)?;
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
        bound: shared.bound,
        case: parsed.case_mapping(),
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

fn refuse_if_late(
    deadline: Option<Instant>,
    started: Option<Instant>,
    bound: MatchBound,
) -> Result<(), MatchError> {
    let (Some(deadline), Some(started)) = (deadline, started) else {
        return Ok(());
    };
    let now = Instant::now();
    if now < deadline {
        return Ok(());
    }
    record_timeout(started, now, bound);
    Err(MatchError::Timeout {
        message: TIMEOUT_MESSAGE.to_owned(),
    })
}

/// Report a stop at `bound`'s deadline: the id, the configured milliseconds and
/// the route the caller chose, and the elapsed milliseconds as the observed
/// value.
fn record_timeout(started: Instant, now: Instant, bound: MatchBound) {
    let observed =
        u64::try_from(now.saturating_duration_since(started).as_millis()).unwrap_or(u64::MAX);
    ferroan_diag::refuse(
        bound.id,
        ferroan_diag::Kind::Hard,
        bound.millis,
        observed,
        bound.route,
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

/// Copy `subject` only after its UTF-16 length is inside the default cap.
pub(crate) fn encode_subject(subject: &str) -> Result<Vec<u16>, MatchError> {
    encode_subject_capped(subject, MatchBound::DEFAULT)
}

/// Copy `subject` only after its UTF-16 length is inside `bound`'s subject cap,
/// and report a longer one under the id and route that bound names.
///
/// The cap is measured before the copy, so a subject past it is never stored.
pub(crate) fn encode_subject_capped(
    subject: &str,
    bound: MatchBound,
) -> Result<Vec<u16>, MatchError> {
    let observed = utf16_len(subject);
    let configured = u64::from(bound.subject_units);
    if observed > configured {
        return Err(char_limit(
            bound.subject_id,
            configured,
            observed,
            bound.subject_route,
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
    hit: &Hit,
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
        let Some(Some((start, end))) = hit.caps.get(slot).copied() else {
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
    bound: MatchBound,
    /// The case mapping the pattern being matched was folded with. A
    /// backreference that ignores case compares at run time, so the mapping
    /// the tree was parsed under has to reach that comparison.
    case: CaseMapping,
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
        record_timeout(started, now, self.bound);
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
            if !same(have, units, fold, self.run.case) {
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
        if !same(have, units, fold, self.run.case) {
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
        bound: MatchBound::DEFAULT,
        case: parsed.case_mapping(),
    };
    let hit = run.search(parsed.tree(), 0)?;
    Ok((
        LIVE_FRAMES.get(),
        PUSHED_FRAMES.get(),
        ANCESTOR_VISITS.get(),
        hit.is_some(),
    ))
}

fn same(have: &[u16], need: &[u16], fold: bool, case: CaseMapping) -> bool {
    if fold {
        folded_eq(have, need, case)
    } else {
        have == need
    }
}

fn folded_eq(have: &[u16], need: &[u16], case: CaseMapping) -> bool {
    if have.len() != need.len() {
        return false;
    }
    for (&left, &right) in have.iter().zip(need) {
        if left == right {
            continue;
        }
        let left_set = class::equivalences(left, case);
        let right_set = class::equivalences(right, case);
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

    use super::{MatchBound, MatchError, SharedDeadline, is_match_bounded, next_span, prepare};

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
            bound: super::MatchBound::DEFAULT,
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

    /// `is_match_bounded` runs the caller's own bound, not D131's: a bound
    /// whose id and deadline are neither `MatchBound::DEFAULT`'s nor
    /// `MATCH_TIMEOUT`'s must stop the search at its own deadline and report
    /// its own id. A body that hardcoded `MATCH_TIMEOUT` or `MatchBound::DEFAULT`
    /// in place of `bound.duration()` and `bound` would answer D131's 250 ms and
    /// report `regex.match-timeout`, and every other test in the crate would
    /// still pass, because `DEFAULT`'s milliseconds are `MATCH_TIMEOUT_MS` and
    /// its id is the one the default-bound tests already expect.
    ///
    /// The id is a test-only string no production code reports, so it has no
    /// `docs/LIMITS.md` row; `ferroan-diag`'s own `a_hit_is_counted_from_its_id`
    /// uses a non-catalog id the same way.
    #[test]
    fn a_callers_own_bound_stops_the_search_and_names_its_own_id() {
        fn hits(id: &str) -> u64 {
            ferroan_diag::metrics()
                .lines()
                .find(|line| {
                    line.contains(&format!("limit=\"{id}\"")) && line.contains("action=\"refuse\"")
                })
                .and_then(|line| line.rsplit_once(' '))
                .and_then(|(_, count)| count.parse().ok())
                .unwrap_or(0)
        }

        // A private id and a 120 ms deadline: neither is `regex.match-timeout`
        // nor 250 ms, so the readout and the elapsed time both name this bound
        // and not the default one.
        const BOUND: MatchBound = MatchBound {
            id: "test.match-bound",
            millis: 120,
            route: "test.match-bound",
            // The default subject cap: this bound is about the deadline, and
            // the 40-unit subject is nowhere near any cap.
            subject_units: crate::SUBJECT_CHAR_LIMIT,
            subject_id: ferroan_diag::REGEX_SUBJECT_CHARS,
            subject_route: "regex.subject",
        };
        // 40 `a`s and no `b`: `(a+)+b` backtracks over every split of the run
        // and never answers, so the search runs until the deadline.
        let subject = "a".repeat(40);
        let before = hits(BOUND.id);
        let started = Instant::now();
        let error = is_match_bounded("(a+)+b", &subject, 0, BOUND)
            .expect_err("the caller's deadline must stop this");
        let elapsed = started.elapsed();
        assert!(
            matches!(&error, MatchError::Timeout { message } if message.starts_with("The Regex engine has timed out")),
            "{error:?} is not a timeout"
        );
        assert!(
            elapsed.as_millis() >= 120,
            "the call returned in {elapsed:?}, inside the caller's 120 ms bound"
        );
        assert!(
            hits(BOUND.id) > before,
            "the timeout did not report {}",
            BOUND.id
        );
    }

    /// One deadline for a whole call: [`MatchClock`] shares it across every
    /// subject it is asked about, so a subject that exhausts it leaves the next
    /// one no time and that one refuses without being searched.
    ///
    /// The difference is in the answer and not only in the elapsed time, which
    /// is what makes this safe to run on a loaded host. `"ab"` matches
    /// `(a+)+b` in a handful of steps, so a clock that started a fresh deadline
    /// per subject gives it 120 ms and answers `true`; one shared deadline has
    /// already passed and `refuse_if_late` answers a timeout before the search
    /// starts. A per-subject clock is therefore red here and green nowhere
    /// else, because every caller in the tree abandons a call at the first
    /// error it meets — `clock.is_match(...)?` in `find_keys`,
    /// `count_matches` and `multi_delete` — so no store-level test can reach a
    /// second subject after the deadline has gone.
    ///
    /// The id is a test-only string no production code reports, so it has no
    /// `docs/LIMITS.md` row; `a_callers_own_bound_stops_the_search_and_names_its_own_id`
    /// uses a private id the same way, and no assertion here reads the counter,
    /// so a parallel test raising this id cannot move the result.
    #[test]
    fn a_shared_clock_leaves_the_next_subject_no_time() {
        const BOUND: MatchBound = MatchBound {
            id: "test.match-clock-shared",
            millis: 120,
            route: "test.match-clock-shared",
            subject_units: crate::SUBJECT_CHAR_LIMIT,
            subject_id: ferroan_diag::REGEX_SUBJECT_CHARS,
            subject_route: "regex.subject",
        };
        // 40 `a`s and no `b`: `(a+)+b` backtracks over every split of the run
        // and never answers, so the first subject runs until the call's
        // deadline and takes it with it.
        let prepared = super::prepare_match("(a+)+b").expect("the pattern parses");
        let mut clock = super::MatchClock::new(BOUND);
        let error = clock
            .is_match(&prepared, &"a".repeat(40))
            .expect_err("the caller's deadline must stop the first subject");
        assert!(
            matches!(&error, MatchError::Timeout { message }
                if message.starts_with("The Regex engine has timed out")),
            "{error:?} is not a timeout"
        );
        // The second subject matches in microseconds. Under one shared deadline
        // it is refused before the search; under a per-subject deadline it would
        // be answered.
        let second = clock.is_match(&prepared, "ab");
        assert!(
            matches!(second, Err(MatchError::Timeout { .. })),
            "the second subject answered {second:?}: a per-subject deadline would answer it"
        );
    }
}
