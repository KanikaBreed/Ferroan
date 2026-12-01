// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexNode.cs
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexParser.cs
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Concatenation, alternation, quantifiers, captures and atoms.
//!
//! The shape follows `RegexParser.ScanRegex` before `Reduce` and before
//! `FinalOptimize`. A literal run is one `Text` node, which [`Node::structure`]
//! still prints as `unit`. A class stores the `ToStringClass` units. An
//! escape is one character, a backreference stores its slot, and lookaround
//! and an atomic group keep their child. [`Node::cover`] prints the atoms
//! `Reduce` leaves in the interpreter: a singleton class is `one` or `not`,
//! and a quantified character is omitted the way `Oneloop` omits it. Matching
//! is a later row.

use std::fmt;

use crate::class::{is_singleton, is_singleton_inverse};

/// `^`, `$` and the backslash anchors. The names are the interpreter opcodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    /// `^` when multiline is off, and `\A`.
    Beginning,
    /// `^` when multiline is on.
    Bol,
    /// `$` when multiline is on.
    Eol,
    /// `$` when multiline is off, and `\Z`.
    EndZ,
    /// `\z`.
    End,
    /// `\G`.
    Start,
    /// `\b`.
    Boundary,
    /// `\B`.
    NonBoundary,
}

/// One node of a parsed pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// A concatenation or quantifier that matches nothing.
    Empty,
    /// A literal run. One character is still a run. Printed as `unit`.
    Text(Vec<u16>),
    /// One escaped character that did not fold into a class.
    Char(u16),
    /// `.` when single-line is off. The unit is the excluded character.
    Not(u16),
    /// A class, a shorthand or a case-folded character. The units are `ToStringClass`.
    Class(Vec<u16>),
    /// An anchor.
    Anchor(Anchor),
    /// A backreference. The number is the capture slot.
    Backref(i32),
    /// Pieces in order. Two or more, after empty pieces are dropped.
    Concat(Vec<Node>),
    /// Branches in order. Two or more, including an empty branch.
    Alternate(Vec<Node>),
    /// `*`, `+`, `?` or `{n,m}`, greedy unless `lazy` is set.
    Quant {
        min: i32,
        max: i32,
        lazy: bool,
        child: Box<Node>,
    },
    /// A capturing group. `number` is the declared slot.
    Capture { number: i32, child: Box<Node> },
    /// An expression conditional or a balancing group. The inside is kept.
    Hold(Box<Node>),
    /// Lookahead or lookbehind. The tag in [`Node::cover`] follows the child.
    Look {
        behind: bool,
        negative: bool,
        child: Box<Node>,
    },
    /// An atomic group. The tag in [`Node::cover`] follows the child.
    Atomic(Box<Node>),
    /// `(?(slot)yes|no)`. The `cond` tag in [`Node::cover`] precedes the child.
    Cond { slot: i32, child: Box<Node> },
}

impl Node {
    /// Nodes on the deepest path, counting this node.
    ///
    /// [`crate::parse`] refuses a tree whose depth would pass
    /// [`crate::TREE_DEPTH_LIMIT`], so a tree it returns stays within the
    /// bound this walk uses.
    #[must_use]
    pub fn depth(&self) -> u32 {
        match self {
            Node::Empty
            | Node::Text(_)
            | Node::Char(_)
            | Node::Not(_)
            | Node::Class(_)
            | Node::Anchor(_)
            | Node::Backref(_) => 1,
            Node::Concat(children) | Node::Alternate(children) => {
                let mut deepest = 0;
                for child in children {
                    deepest = deepest.max(child.depth());
                }
                deepest.saturating_add(1)
            }
            Node::Quant { child, .. }
            | Node::Capture { child, .. }
            | Node::Hold(child)
            | Node::Look { child, .. }
            | Node::Atomic(child)
            | Node::Cond { child, .. } => child.depth().saturating_add(1),
        }
    }

    /// One line, with no spaces, that compares trees in the group fixture.
    #[must_use]
    pub fn structure(&self) -> String {
        let mut out = String::new();
        self.write_structure(&mut out);
        out
    }

    /// Atoms in interpreter order, joined by commas.
    ///
    /// A quantified character or singleton class adds nothing. A quantified
    /// set adds the set and not the quantifier. Capture and [`Node::Hold`]
    /// add nothing of their own.
    #[must_use]
    pub fn cover(&self) -> String {
        let mut tags = Vec::new();
        self.collect_cover(&mut tags);
        tags.join(",")
    }

    fn write_structure(&self, out: &mut String) {
        match self {
            Node::Empty => out.push_str("empty"),
            Node::Text(_) => out.push_str("unit"),
            Node::Char(ch) => {
                out.push_str("char(");
                out.push_str(&ch.to_string());
                out.push(')');
            }
            Node::Not(ch) => {
                out.push_str("not(");
                out.push_str(&ch.to_string());
                out.push(')');
            }
            Node::Class(set) => {
                out.push_str("class(");
                push_hex(out, set);
                out.push(')');
            }
            Node::Anchor(anchor) => {
                out.push_str("anchor(");
                out.push_str(anchor.structure_name());
                out.push(')');
            }
            Node::Backref(slot) => {
                out.push_str("ref(");
                out.push_str(&slot.to_string());
                out.push(')');
            }
            Node::Concat(children) => write_list(out, "concat", children),
            Node::Alternate(children) => write_list(out, "alt", children),
            Node::Quant {
                min,
                max,
                lazy,
                child,
            } => {
                out.push_str("quant(");
                out.push_str(&min.to_string());
                out.push(',');
                out.push_str(&max.to_string());
                out.push(',');
                out.push_str(if *lazy { "lazy" } else { "greedy" });
                out.push(',');
                child.write_structure(out);
                out.push(')');
            }
            Node::Capture { number, child } => {
                out.push_str("cap(");
                out.push_str(&number.to_string());
                out.push(',');
                child.write_structure(out);
                out.push(')');
            }
            Node::Hold(child) => write_wrapped(out, "hold", child),
            Node::Look {
                behind,
                negative,
                child,
            } => {
                let name = look_name(*behind, *negative);
                write_wrapped(out, name, child);
            }
            Node::Atomic(child) => write_wrapped(out, "atomic", child),
            Node::Cond { slot, child } => {
                out.push_str("cond(");
                out.push_str(&slot.to_string());
                out.push(',');
                child.write_structure(out);
                out.push(')');
            }
        }
    }

    fn collect_cover(&self, tags: &mut Vec<String>) {
        match self {
            Node::Empty => {}
            Node::Text(units) => push_text(tags, units),
            Node::Char(ch) => tags.push(format!("one:{ch}")),
            Node::Not(ch) => tags.push(format!("not:{ch}")),
            Node::Class(set) => push_class(tags, set),
            Node::Anchor(anchor) => tags.push(anchor.cover_tag().to_owned()),
            Node::Backref(slot) => tags.push(format!("ref:{slot}")),
            Node::Concat(children) | Node::Alternate(children) => {
                for child in children {
                    child.collect_cover(tags);
                }
            }
            Node::Quant { child, .. } => child.collect_quantified(tags),
            Node::Capture { child, .. } | Node::Hold(child) => child.collect_cover(tags),
            Node::Look {
                behind,
                negative,
                child,
            } => {
                child.collect_cover(tags);
                tags.push(look_name(*behind, *negative).to_owned());
            }
            Node::Atomic(child) => {
                child.collect_cover(tags);
                tags.push("atomic".to_owned());
            }
            Node::Cond { slot, child } => {
                tags.push(format!("cond:{slot}"));
                child.collect_cover(tags);
            }
        }
    }

    fn collect_quantified(&self, tags: &mut Vec<String>) {
        match self {
            Node::Text(_) | Node::Char(_) | Node::Not(_) => {}
            Node::Class(set) if is_singleton(set) || is_singleton_inverse(set) => {}
            Node::Class(set) => push_class(tags, set),
            other => other.collect_cover(tags),
        }
    }
}

impl Anchor {
    fn structure_name(self) -> &'static str {
        match self {
            Anchor::Beginning => "beginning",
            Anchor::Bol => "bol",
            Anchor::Eol => "eol",
            Anchor::EndZ => "endz",
            Anchor::End => "end",
            Anchor::Start => "start",
            Anchor::Boundary => "boundary",
            Anchor::NonBoundary => "nonboundary",
        }
    }

    fn cover_tag(self) -> &'static str {
        match self {
            Anchor::Beginning => "A",
            Anchor::Bol => "bol",
            Anchor::Eol => "eol",
            Anchor::EndZ => "Z",
            Anchor::End => "z",
            Anchor::Start => "G",
            Anchor::Boundary => "b",
            Anchor::NonBoundary => "B",
        }
    }
}

fn look_name(behind: bool, negative: bool) -> &'static str {
    match (behind, negative) {
        (false, false) => "ahead",
        (true, false) => "behind",
        (false, true) => "notahead",
        (true, true) => "notbehind",
    }
}

fn write_wrapped(out: &mut String, name: &str, child: &Node) {
    out.push_str(name);
    out.push('(');
    child.write_structure(out);
    out.push(')');
}

fn write_list(out: &mut String, name: &str, children: &[Node]) {
    out.push_str(name);
    out.push('(');
    for (index, child) in children.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        child.write_structure(out);
    }
    out.push(')');
}

fn push_text(tags: &mut Vec<String>, units: &[u16]) {
    if units.len() == 1 {
        tags.push(format!("one:{}", units[0]));
    } else if units.len() > 1 {
        let mut tag = String::from("multi:");
        push_hex(&mut tag, units);
        tags.push(tag);
    }
}

fn push_class(tags: &mut Vec<String>, set: &[u16]) {
    if is_singleton(set) {
        if let Some(ch) = set.get(3) {
            tags.push(format!("one:{ch}"));
        }
        return;
    }
    if is_singleton_inverse(set) {
        if let Some(ch) = set.get(3) {
            tags.push(format!("not:{ch}"));
        }
        return;
    }
    let mut tag = String::from("set:");
    push_hex(&mut tag, set);
    tags.push(tag);
}

fn push_hex(out: &mut String, units: &[u16]) {
    for unit in units {
        out.push_str(&format!("{unit:04x}"));
    }
}

impl fmt::Display for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.structure())
    }
}
