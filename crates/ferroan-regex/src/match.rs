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
//!
//! The backtrack stack and the list of nodes still to match live on the heap.
//! A long subject or a wide pattern does not grow the native stack. Lookbehind
//! runs right to left from the current position. Capture slots are one per
//! declared group, in `group_numbers` order, so a sparse number does not size
//! the vector.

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
            numbers: parsed.group_numbers(),
            caps: vec![None; slots],
            origin: anchor,
            fault: None,
            rtl: false,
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

fn slot_index(numbers: &[i32], number: i32) -> Option<usize> {
    numbers.iter().position(|&slot| slot == number)
}

type Slots = Vec<Option<(usize, usize)>>;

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
        let Some(slot) = slot_index(parsed.group_numbers(), *number) else {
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
    numbers: &'a [i32],
    caps: Slots,
    origin: usize,
    fault: Option<MatchError>,
    /// Lookbehind consumes toward the start of the subject.
    rtl: bool,
}

impl<'a> Run<'a> {
    fn search(&mut self, root: &Node, from: usize) -> Result<Option<Hit>, MatchError> {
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

    /// The timeout row checks the deadline here. This row has no clock.
    fn note_time(&mut self) -> bool {
        true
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

struct Choice<'n> {
    pos: usize,
    caps: Slots,
    /// Work still queued when this choice was armed. A later choice may pop
    /// those frames before this one is undone, so the length alone cannot
    /// rebuild them.
    todos: Vec<Todo<'n>>,
    rtl: bool,
    kind: ChoiceKind<'n>,
}

struct Vm<'n, 'r, 'a> {
    run: &'r mut Run<'a>,
    pos: usize,
    todos: Vec<Todo<'n>>,
    bt: Vec<Choice<'n>>,
}

fn drive(run: &mut Run<'_>, root: &Node, from: usize) -> Result<Option<Hit>, MatchError> {
    let mut vm = Vm {
        run,
        pos: from,
        todos: vec![Todo::Node(root)],
        bt: Vec::new(),
    };
    if !vm.loop_todos()? {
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
            let Some(todo) = self.todos.pop() else {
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
        self.run.caps = choice.caps;
        self.run.rtl = choice.rtl;
        self.todos = choice.todos;
        self.apply(choice.kind);
        Ok(true)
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
        self.bt.push(Choice {
            pos: self.pos,
            caps: self.run.caps.clone(),
            todos: self.todos.clone(),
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
        self.todos.push(Todo::Node(node));
    }

    fn schedule(&mut self, child: &'n Node, bound: Bound, count: usize, start: usize) {
        self.todos.push(Todo::Quant {
            child,
            bound,
            count,
            start,
        });
        self.todos.push(Todo::Node(child));
    }

    fn close_capture(&mut self, slot: usize, start: usize) {
        let end = self.pos;
        let (lo, hi) = if end >= start {
            (start, end)
        } else {
            (end, start)
        };
        if let Some(cell) = self.run.caps.get_mut(slot) {
            *cell = Some((lo, hi));
        }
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
                    self.todos.push(Todo::Node(child));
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
                let Some(slot) = slot_index(self.run.numbers, *number) else {
                    return Ok(false);
                };
                self.todos.push(Todo::CaptureEnd {
                    slot,
                    start: self.pos,
                });
                self.todos.push(Todo::Node(child));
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
                let defined = slot_index(self.run.numbers, *slot)
                    .and_then(|index| self.run.caps.get(index).copied())
                    .flatten()
                    .is_some();
                if defined {
                    self.todos.push(Todo::Node(yes));
                    Ok(true)
                } else if let Some(no) = no {
                    self.todos.push(Todo::Node(no));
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
        let Some(index) = slot_index(self.run.numbers, slot) else {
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
    fn first_match(&mut self, child: &'n Node) -> Result<Option<(usize, Slots)>, MatchError> {
        let saved_todos = std::mem::take(&mut self.todos);
        let saved_bt = std::mem::take(&mut self.bt);
        let saved_pos = self.pos;
        let saved_caps = self.run.caps.clone();
        let saved_rtl = self.run.rtl;
        self.todos.push(Todo::Node(child));
        let found = self.loop_todos();
        let end = self.pos;
        let caps = self.run.caps.clone();
        self.todos = saved_todos;
        self.bt = saved_bt;
        self.pos = saved_pos;
        self.run.rtl = saved_rtl;
        match found {
            Ok(true) => Ok(Some((end, caps))),
            Ok(false) => {
                self.run.caps = saved_caps;
                Ok(None)
            }
            Err(error) => {
                self.run.caps = saved_caps;
                Err(error)
            }
        }
    }

    fn look_ahead(&mut self, negative: bool, child: &'n Node) -> Result<bool, MatchError> {
        let outer = self.run.rtl;
        let saved = self.run.caps.clone();
        self.run.rtl = false;
        let hit = self.first_match(child);
        self.run.rtl = outer;
        let hit = hit?;
        if negative {
            self.run.caps = saved;
            return Ok(hit.is_none());
        }
        match hit {
            Some((_, caps)) => {
                self.run.caps = caps;
                Ok(true)
            }
            None => {
                self.run.caps = saved;
                Ok(false)
            }
        }
    }

    fn look_behind(&mut self, negative: bool, child: &'n Node) -> Result<bool, MatchError> {
        let outer = self.run.rtl;
        let saved = self.run.caps.clone();
        self.run.rtl = true;
        let hit = self.first_match(child);
        self.run.rtl = outer;
        let hit = hit?;
        if negative {
            self.run.caps = saved;
            return Ok(hit.is_none());
        }
        match hit {
            Some((_, caps)) => {
                self.run.caps = caps;
                Ok(true)
            }
            None => {
                self.run.caps = saved;
                Ok(false)
            }
        }
    }

    fn atomic(&mut self, child: &'n Node) -> Result<bool, MatchError> {
        let saved = self.run.caps.clone();
        match self.first_match(child)? {
            Some((end, caps)) => {
                self.run.caps = caps;
                self.pos = end;
                Ok(true)
            }
            None => {
                self.run.caps = saved;
                Ok(false)
            }
        }
    }

    fn condition(&mut self, child: &'n Node) -> Result<bool, MatchError> {
        let Node::Alternate(parts) = child else {
            return self.fault();
        };
        let Some(test) = parts.first() else {
            return self.fault();
        };
        let saved = self.run.caps.clone();
        let hit = self.first_match(test)?;
        if let Some((_, caps)) = hit {
            self.run.caps = caps;
            if let Some(yes) = parts.get(1) {
                self.todos.push(Todo::Node(yes));
            }
            return Ok(true);
        }
        self.run.caps = saved;
        if let Some(no) = parts.get(2) {
            self.todos.push(Todo::Node(no));
            Ok(true)
        } else {
            Ok(false)
        }
    }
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
