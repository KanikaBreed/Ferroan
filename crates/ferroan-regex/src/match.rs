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
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backtracking match for a parsed pattern.
//!
//! [`captures`] follows `Regex.Match` and `Match.NextMatch`. Each successful
//! entry of `Match.Groups` is emitted in that order, as `Value` then `Index`.
//! That is the sequence `osMatchString` pushes. A hole in the group walk is
//! never successful. A balancing group is refused. The match timeout is a
//! later row.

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
    /// A Ferroan parse bound.
    Limit { id: &'static str },
    /// `Regex.Match` rejected `startat`. The text is .NET's message.
    Argument { message: String },
    /// The pattern parses, and this row does not execute it.
    Unsupported,
}

impl std::fmt::Display for MatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MatchError::Invalid { message } | MatchError::Argument { message } => {
                f.write_str(message)
            }
            MatchError::Limit { id } => write!(f, "limit {id}"),
            MatchError::Unsupported => f.write_str("regex construct is not matched"),
        }
    }
}

impl std::error::Error for MatchError {}

const START_MESSAGE: &str =
    "Start index cannot be less than 0 or greater than input length. (Parameter 'startat')";

/// Every successful group of every match, in `osMatchString` order.
///
/// `start` is a UTF-16 index, the same index `Regex.Match(input, startat)`
/// uses. The script wrapper's negative-start adjustment is not applied here.
///
/// # Errors
///
/// Returns [`MatchError::Invalid`] or [`MatchError::Limit`] when `pattern`
/// does not parse, [`MatchError::Argument`] when `start` is past the subject,
/// and [`MatchError::Unsupported`] when the pattern contains a balancing group.
pub fn captures(pattern: &str, subject: &str, start: usize) -> Result<Vec<Capture>, MatchError> {
    let parsed = parse(pattern).map_err(match_parse)?;
    let units: Vec<u16> = subject.encode_utf16().collect();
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
    let mut pos = start;
    // `\G` is the end of the previous match. An empty match still ends there;
    // the next attempt starts one unit later so the search cannot loop.
    let mut anchor = start;
    loop {
        let mut run = Run {
            input: &units,
            caps: vec![None; slots],
            origin: anchor,
            fault: None,
        };
        match run.search(&parsed.tree, pos)? {
            None => break,
            Some(hit) => {
                push_groups(&mut found, &parsed, &hit, &units);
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
        | Node::Look { child, .. }
        | Node::Cond { child, .. } => has_balance(child),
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
    let mut max = parsed.enumerated_groups().len().saturating_sub(1);
    max_slot(parsed.tree(), &mut max);
    let len = max.saturating_add(1);
    if len > 8_192 {
        return Err(MatchError::Unsupported);
    }
    Ok(len)
}

fn max_slot(node: &Node, max: &mut usize) {
    let note = |slot: i32, max: &mut usize| {
        let Ok(slot) = usize::try_from(slot) else {
            return;
        };
        if slot > *max {
            *max = slot;
        }
    };
    match node {
        Node::Empty
        | Node::Text(_)
        | Node::Char(_)
        | Node::Not(_)
        | Node::Class(_)
        | Node::Anchor(_) => {}
        Node::Backref { slot, .. } => note(*slot, max),
        Node::Concat(children) | Node::Alternate(children) => {
            for child in children {
                max_slot(child, max);
            }
        }
        Node::Quant { child, .. }
        | Node::Hold(child)
        | Node::Balance(child)
        | Node::Atomic(child)
        | Node::Look { child, .. } => max_slot(child, max),
        Node::Capture { number, child } => {
            note(*number, max);
            max_slot(child, max);
        }
        Node::Cond { slot, child } => {
            note(*slot, max);
            max_slot(child, max);
        }
    }
}

type Slots = Vec<Option<(usize, usize)>>;
type Mark = (usize, Slots);

struct Hit {
    start: usize,
    end: usize,
    caps: Slots,
}

fn push_groups(out: &mut Vec<Capture>, parsed: &Parsed, hit: &Hit, units: &[u16]) {
    for group in parsed.enumerated_groups() {
        let EnumeratedGroup::Slot { number, .. } = group else {
            continue;
        };
        let Ok(slot) = usize::try_from(*number) else {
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
        out.push(Capture {
            index,
            units: slice.to_vec(),
        });
    }
}

struct Run<'a> {
    input: &'a [u16],
    caps: Slots,
    origin: usize,
    fault: Option<MatchError>,
}

impl<'a> Run<'a> {
    fn search(&mut self, root: &Node, from: usize) -> Result<Option<Hit>, MatchError> {
        let mut pos = from;
        loop {
            self.caps.fill(None);
            self.fault = None;
            let mut end = None;
            let matched = self.exec(root, pos, &mut |me, at| {
                end = Some((pos, at, me.caps.clone()));
                true
            });
            if let Some(error) = self.fault.take() {
                return Err(error);
            }
            if matched && let Some((start, at, caps)) = end {
                return Ok(Some(Hit {
                    start,
                    end: at,
                    caps,
                }));
            }
            if pos >= self.input.len() {
                return Ok(None);
            }
            pos += 1;
        }
    }

    fn exec(
        &mut self,
        node: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let saved = self.caps.clone();
        let ok = self.dispatch(node, pos, then);
        if !ok {
            self.caps = saved;
        }
        ok
    }

    fn dispatch(
        &mut self,
        node: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        match node {
            Node::Empty => then(self, pos),
            Node::Text(units) => self.consume(pos, units, false, then),
            Node::Char(ch) => self.consume(pos, &[*ch], false, then),
            Node::Not(ch) => self.consume_one(pos, |unit| unit != *ch, then),
            Node::Class(set) => self.consume_one(pos, |unit| contains(set, unit), then),
            Node::Anchor(anchor) => {
                if self.anchor(*anchor, pos) {
                    then(self, pos)
                } else {
                    false
                }
            }
            Node::Backref { slot, case_fold } => self.backref(*slot, *case_fold, pos, then),
            Node::Concat(children) => self.sequence(children, 0, pos, then),
            Node::Alternate(children) => {
                for child in children {
                    if self.exec(child, pos, then) {
                        return true;
                    }
                }
                false
            }
            Node::Quant {
                min,
                max,
                lazy,
                child,
            } => self.quantify(child, *min, *max, *lazy, pos, then),
            Node::Capture { number, child } => self.capture(*number, child, pos, then),
            Node::Hold(child) => self.condition(child, pos, then),
            Node::Balance(_) => {
                self.fault = Some(MatchError::Unsupported);
                false
            }
            Node::Look {
                behind,
                negative,
                child,
            } => self.look(*behind, *negative, child, pos, then),
            Node::Atomic(child) => self.atomic(child, pos, then),
            Node::Cond { slot, child } => self.cond(*slot, child, pos, then),
        }
    }

    fn consume(
        &mut self,
        pos: usize,
        units: &[u16],
        fold: bool,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let end = pos.saturating_add(units.len());
        let Some(have) = self.input.get(pos..end) else {
            return false;
        };
        if fold {
            if !folded_eq(have, units) {
                return false;
            }
        } else if have != units {
            return false;
        }
        then(self, end)
    }

    fn consume_one(
        &mut self,
        pos: usize,
        pred: impl Fn(u16) -> bool,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Some(&unit) = self.input.get(pos) else {
            return false;
        };
        if !pred(unit) {
            return false;
        }
        then(self, pos + 1)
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

    fn backref(
        &mut self,
        slot: i32,
        fold: bool,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        let Some(Some((start, end))) = self.caps.get(slot).copied() else {
            return false;
        };
        let Some(text) = self.input.get(start..end) else {
            return false;
        };
        let text = text.to_vec();
        self.consume(pos, &text, fold, then)
    }

    fn sequence(
        &mut self,
        nodes: &[Node],
        index: usize,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Some(node) = nodes.get(index) else {
            return then(self, pos);
        };
        self.exec(node, pos, &mut |me, end| {
            me.sequence(nodes, index + 1, end, then)
        })
    }

    fn capture(
        &mut self,
        number: i32,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Ok(slot) = usize::try_from(number) else {
            return false;
        };
        let old = self.caps.get(slot).copied().flatten();
        let ok = self.exec(child, pos, &mut |me, end| {
            if let Some(cell) = me.caps.get_mut(slot) {
                *cell = Some((pos, end));
            }
            if then(me, end) {
                return true;
            }
            if let Some(cell) = me.caps.get_mut(slot) {
                *cell = old;
            }
            false
        });
        if !ok && let Some(cell) = self.caps.get_mut(slot) {
            *cell = old;
        }
        ok
    }

    fn atomic(
        &mut self,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let mut chosen = None;
        self.exec(child, pos, &mut |me, end| {
            chosen = Some((end, me.caps.clone()));
            true
        });
        let Some((end, caps)) = chosen else {
            return false;
        };
        self.caps = caps;
        then(self, end)
    }

    fn look(
        &mut self,
        behind: bool,
        negative: bool,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        if behind {
            self.look_behind(negative, child, pos, then)
        } else if negative {
            self.look_negative(child, pos, then)
        } else {
            self.look_ahead(child, pos, then)
        }
    }

    fn look_ahead(
        &mut self,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        self.exec(child, pos, &mut |me, _end| then(me, pos))
    }

    fn look_negative(
        &mut self,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let saved = self.caps.clone();
        let mut any = false;
        self.exec(child, pos, &mut |_me, _end| {
            any = true;
            true
        });
        self.caps = saved;
        if any { false } else { then(self, pos) }
    }

    fn look_behind(
        &mut self,
        negative: bool,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let mut start = 0;
        while start <= pos {
            let saved = self.caps.clone();
            let mut hit = false;
            let ok = self.exec(child, start, &mut |me, end| {
                if end != pos {
                    return false;
                }
                hit = true;
                if negative { true } else { then(me, pos) }
            });
            if negative && hit {
                self.caps = saved;
                return false;
            }
            if !negative && ok {
                return true;
            }
            self.caps = saved;
            if start == pos {
                break;
            }
            start += 1;
        }
        if negative { then(self, pos) } else { false }
    }

    fn cond(
        &mut self,
        slot: i32,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let defined = usize::try_from(slot)
            .ok()
            .and_then(|index| self.caps.get(index).copied())
            .flatten()
            .is_some();
        let (yes, no) = branches(child);
        if defined {
            let Some(yes) = yes else {
                return false;
            };
            self.exec(yes, pos, then)
        } else if let Some(no) = no {
            self.exec(no, pos, then)
        } else {
            false
        }
    }

    fn condition(
        &mut self,
        child: &Node,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Node::Alternate(parts) = child else {
            self.fault = Some(MatchError::Unsupported);
            return false;
        };
        let Some(test) = parts.first() else {
            self.fault = Some(MatchError::Unsupported);
            return false;
        };
        let yes = parts.get(1);
        let no = parts.get(2);
        let saved = self.caps.clone();
        let mut saw = false;
        let passed = self.exec(test, pos, &mut |me, _end| {
            saw = true;
            let kept = me.caps.clone();
            let yes_ok = if let Some(yes) = yes {
                me.exec(yes, pos, then)
            } else {
                then(me, pos)
            };
            if yes_ok {
                return true;
            }
            me.caps = kept;
            false
        });
        if passed {
            return true;
        }
        self.caps = saved;
        // A condition that matched owns the yes branch. The no branch runs
        // only when the condition never matched.
        if saw {
            return false;
        }
        if let Some(no) = no {
            self.exec(no, pos, then)
        } else {
            false
        }
    }

    fn quantify(
        &mut self,
        child: &Node,
        min: i32,
        max: i32,
        lazy: bool,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let min = usize::try_from(min).unwrap_or(0);
        let max = usize::try_from(max).unwrap_or(0);
        if deterministic(child) {
            self.quant_one(child, min, max, lazy, pos, then)
        } else {
            self.quant_back(child, Bound { min, max, lazy }, 0, pos, then)
        }
    }

    fn quant_one(
        &mut self,
        child: &Node,
        min: usize,
        max: usize,
        lazy: bool,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let room = max.min(self.input.len().saturating_add(1));
        let mut marks = Vec::new();
        marks.push((pos, self.caps.clone()));
        while marks.len() - 1 < room {
            let Some(&(start, _)) = marks.last() else {
                break;
            };
            if let Some((_, caps)) = marks.last() {
                self.caps = caps.clone();
            }
            let Some(end) = self.first(child, start) else {
                break;
            };
            marks.push((end, self.caps.clone()));
            if end == start {
                break;
            }
        }
        let taken = marks.len() - 1;
        if taken < min {
            return false;
        }
        if lazy {
            self.try_counts(&marks, min, taken, then)
        } else {
            self.try_counts_down(&marks, min, taken, then)
        }
    }

    fn try_counts(
        &mut self,
        marks: &[Mark],
        min: usize,
        taken: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let mut count = min;
        while count <= taken {
            if self.at_count(marks, count, then) {
                return true;
            }
            count += 1;
        }
        false
    }

    fn try_counts_down(
        &mut self,
        marks: &[Mark],
        min: usize,
        taken: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let mut count = taken;
        loop {
            if self.at_count(marks, count, then) {
                return true;
            }
            if count == min {
                return false;
            }
            count -= 1;
        }
    }

    fn at_count(
        &mut self,
        marks: &[Mark],
        count: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        let Some((end, caps)) = marks.get(count) else {
            return false;
        };
        self.caps = caps.clone();
        then(self, *end)
    }

    fn first(&mut self, node: &Node, pos: usize) -> Option<usize> {
        let mut found = None;
        let ok = self.exec(node, pos, &mut |me, end| {
            if found.is_none() {
                found = Some((end, me.caps.clone()));
            }
            true
        });
        if !ok {
            return None;
        }
        let (end, caps) = found?;
        self.caps = caps;
        Some(end)
    }

    fn quant_back(
        &mut self,
        child: &Node,
        bound: Bound,
        count: usize,
        pos: usize,
        then: &mut dyn FnMut(&mut Self, usize) -> bool,
    ) -> bool {
        if bound.lazy && count >= bound.min && then(self, pos) {
            return true;
        }
        if count < bound.max {
            let saved = self.caps.clone();
            let ok = self.exec(child, pos, &mut |me, end| {
                if end == pos {
                    if count + 1 >= bound.min {
                        return then(me, end);
                    }
                    return false;
                }
                me.quant_back(child, bound, count + 1, end, then)
            });
            if ok {
                return true;
            }
            self.caps = saved;
        }
        if !bound.lazy && count >= bound.min {
            return then(self, pos);
        }
        false
    }
}

#[derive(Clone, Copy)]
struct Bound {
    min: usize,
    max: usize,
    lazy: bool,
}

fn branches(node: &Node) -> (Option<&Node>, Option<&Node>) {
    match node {
        Node::Alternate(parts) => (parts.first(), parts.get(1)),
        other => (Some(other), None),
    }
}

fn deterministic(node: &Node) -> bool {
    match node {
        Node::Empty
        | Node::Text(_)
        | Node::Char(_)
        | Node::Not(_)
        | Node::Class(_)
        | Node::Anchor(_)
        | Node::Backref { .. } => true,
        Node::Concat(children) => children.iter().all(deterministic),
        Node::Capture { child, .. } | Node::Atomic(child) => deterministic(child),
        Node::Quant { .. }
        | Node::Alternate(_)
        | Node::Hold(_)
        | Node::Balance(_)
        | Node::Look { .. }
        | Node::Cond { .. } => false,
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
