// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.CoreLib/src/System/Globalization/DateTimeParse.cs
//   src/libraries/System.Private.CoreLib/src/System/Globalization/DateTimeFormatInfo.cs
//   dotnet/runtime v10.0.14
// The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `DateTime.TryParse(string, out DateTime)` under the en-US culture
//! (`new CultureInfo("en-us", false)`, OpenMetaverse `Utils.EnUsCulture`)
//! with the process time zone UTC, as the pinned XML and notation LLSD
//! readers call it.
//!
//! This is the lexer and state machine of `DateTimeParse.TryParse` (`Lex`,
//! the date parsing state table, the terminal states, `ParseISO8601`,
//! `ParseTimeZone`, `ProcessDateTimeSuffix`) for the Gregorian calendar and
//! the en-US token table of `DateTimeFormatInfo.CreateTokenHashTable`.
//! The table below is that hash table as .NET 10.0.14 builds it for en-US
//! with ICU (read with a C# probe), slot for slot, so tokens are found in
//! the same probe order. Not ported: Hebrew numbers (a Hebrew letter in the
//! input), and the culture-aware parts of the case-insensitive compare and
//! of `char.IsLetter` outside ASCII.
//!
//! A date without a zone is local time; the C# server runs in UTC, so it is
//! taken as UTC. A string with no date (only a time) takes today's date from
//! the system clock, as `DateTime.Now` does.

use crate::{Budget, LlsdError};

/// 100-nanosecond ticks in one second.
const TICKS_PER_SECOND: i64 = 10_000_000;
const TICKS_PER_DAY: i64 = 86_400 * TICKS_PER_SECOND;
/// `DateTime.MaxValue.Ticks`.
const MAX_TICKS: i64 = 3_155_378_975_999_999_999;
/// `DateTime.UnixEpoch.Ticks`.
const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
/// `DateTimeOffset.MaxOffset`: 14 hours.
const MAX_OFFSET: i64 = 14 * 3600 * TICKS_PER_SECOND;
/// `DateTimeParse.MaxDateTimeNumberDigits`.
const MAX_NUMBER_DIGITS: isize = 8;
/// `GregorianCalendar.TwoDigitYearMax` (probe: 2049).
const TWO_DIGIT_YEAR_MAX: i32 = 2049;

/// `DateTime.TryParse` as ticks since the Unix epoch, or `None` where it
/// returns false, outside any budget (the tests' entry point).
#[cfg(test)]
pub(crate) fn parse_date_text(text: &str) -> Option<i64> {
    let units: Vec<u16> = text.encode_utf16().collect();
    parse_date_units(&units)
}

/// `DateTime.TryParse` inside a parse: the UTF-16 copy is charged to
/// `budget` before it is allocated, and given back after.
pub(crate) fn parse_date_within(text: &str, budget: &mut Budget) -> Result<Option<i64>, LlsdError> {
    budget.with_utf16_units(text, parse_date_units)
}

/// `DateTime.TryParse` on the UTF-16 units of a .NET string a reader
/// already holds, as ticks since the Unix epoch.
pub(crate) fn parse_date_units(units: &[u16]) -> Option<i64> {
    try_parse(units, now_ticks()).map(|ticks| ticks - UNIX_EPOCH_TICKS)
}

/// The system clock in `DateTime` ticks (UTC, which is local time here).
fn now_ticks() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() / 100)
        .unwrap_or(0);
    UNIX_EPOCH_TICKS.saturating_add(i64::try_from(since).unwrap_or(0))
}

// Token types (`TokenType`). Regular tokens use the low byte, separators
// the high byte.
const NUMBER: u16 = 1;
const YEAR_NUMBER: u16 = 2;
const AM: u16 = 3;
const PM: u16 = 4;
const MONTH: u16 = 5;
const END_OF_STRING: u16 = 6;
const DAY_OF_WEEK: u16 = 7;
const TIME_ZONE: u16 = 8;
const ERA: u16 = 9;
const DATE_WORD: u16 = 10;
const UNKNOWN: u16 = 11;
const IGNORABLE: u16 = 15;
const SEP_UNK: u16 = 0x100;
const SEP_END: u16 = 0x200;
const SEP_SPACE: u16 = 0x300;
const SEP_AM: u16 = 0x400;
const SEP_PM: u16 = 0x500;
const SEP_DATE: u16 = 0x600;
const SEP_TIME: u16 = 0x700;
const SEP_YEAR_SUFF: u16 = 0x800;
const SEP_MONTH_SUFF: u16 = 0x900;
const SEP_DAY_SUFF: u16 = 0xa00;
const SEP_HOUR_SUFF: u16 = 0xb00;
const SEP_MINUTE_SUFF: u16 = 0xc00;
const SEP_SECOND_SUFF: u16 = 0xd00;
const SEP_LOCAL_TIME_MARK: u16 = 0xe00;
const SEP_DATE_OR_OFFSET: u16 = 0xf00;
const REGULAR_MASK: u16 = 0x00ff;
const SEPARATOR_MASK: u16 = 0xff00;

const HASH_SIZE: usize = 199;
const SECOND_PRIME: usize = 197;

/// The en-US token hash table: slot, text, type, value.
const TOKENS: &[(usize, &str, u16, i32)] = &[
    (2, "Dec", 0x5, 12),
    (6, "Feb", 0x5, 2),
    (8, "\u{b144}", 0x800, 0),
    (13, "Friday", 0x7, 5),
    (14, "Jan", 0x5, 1),
    (16, "\u{65e5}", 0xa00, 0),
    (17, "GMT", 0x8, 0),
    (20, "March", 0x5, 3),
    (22, "Nov", 0x5, 11),
    (24, "Oct", 0x5, 10),
    (29, "Jun", 0x5, 6),
    (32, "Sep", 0x5, 9),
    (33, "\u{65f6}", 0xb00, 0),
    (34, "Tue", 0x7, 2),
    (40, "Wed", 0x7, 3),
    (41, "May", 0x5, 5),
    (44, ",", 0xf, 0),
    (45, "-", 0xf00, 0),
    (46, ".", 0xf, 0),
    (47, "/", 0x600, 0),
    (58, ":", 0x700, 0),
    (62, "Monday", 0x7, 1),
    (65, "Sun", 0x7, 0),
    (69, "Thursday", 0x7, 4),
    (88, "A", 0x9, 1),
    (91, "Aug", 0x5, 8),
    (94, "Apr", 0x5, 4),
    (97, "AM", 0x403, 0),
    (98, "Sat", 0x7, 6),
    (100, "December", 0x5, 12),
    (101, "\u{5e74}", 0x800, 0),
    (102, "February", 0x5, 2),
    (103, "\u{5206}", 0xc00, 0),
    (104, "T", 0xe00, 0),
    (106, "January", 0x5, 1),
    (108, "\u{6708}", 0x900, 0),
    (109, "\u{6642}", 0xb00, 0),
    (110, "November", 0x5, 11),
    (111, "October", 0x5, 10),
    (112, "PM", 0x504, 1),
    (115, "September", 0x5, 9),
    (116, "Tuesday", 0x7, 2),
    (119, "Wednesday", 0x7, 3),
    (121, "June", 0x5, 6),
    (122, "Z", 0x8, 0),
    (123, "Fri", 0x7, 5),
    (124, "\u{c77c}", 0xa00, 0),
    (130, "Mar", 0x5, 3),
    (136, "July", 0x5, 7),
    (142, "\u{79d2}", 0xd00, 0),
    (148, "Sunday", 0x7, 0),
    (151, "Jul", 0x5, 7),
    (155, "\u{c6d4}", 0x900, 0),
    (172, "Mon", 0x7, 1),
    (181, "Saturday", 0x7, 6),
    (186, "Thu", 0x7, 4),
    (189, "AD", 0x9, 1),
    (192, "August", 0x5, 8),
    (195, "April", 0x5, 4),
];

fn slot(index: usize) -> Option<&'static (usize, &'static str, u16, i32)> {
    TOKENS.iter().find(|t| t.0 == index)
}

// Character classes on UTF-16 units. A surrogate is neither a letter nor
// white space, as `char.IsLetter(char)` and `char.IsWhiteSpace(char)` say.
fn unit_char(u: u16) -> Option<char> {
    char::from_u32(u32::from(u))
}
fn is_digit(u: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&u)
}
fn is_white(u: u16) -> bool {
    unit_char(u).is_some_and(char::is_whitespace)
}
fn is_letter(u: u16) -> bool {
    unit_char(u).is_some_and(|c| c.is_alphabetic() && !c.is_numeric())
}
fn lower(u: u16) -> u16 {
    match unit_char(u).and_then(|c| c.to_lowercase().next()) {
        Some(c) if (c as u32) <= 0xffff => c as u32 as u16,
        _ => u,
    }
}
fn is(u: u16, c: u8) -> bool {
    u == u16::from(c)
}

/// `__DTString`: the input, the index (which may run one or two past the
/// end, as in C#) and the current character, which is not always the one
/// at the index.
struct DtStr<'a> {
    v: &'a [u16],
    index: isize,
    cur: u16,
}

impl DtStr<'_> {
    fn len(&self) -> isize {
        self.v.len() as isize
    }
    fn at(&self, i: isize) -> u16 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.v.get(i))
            .copied()
            .unwrap_or(0)
    }
    fn get_next(&mut self) -> bool {
        self.index += 1;
        if self.index < self.len() {
            self.cur = self.at(self.index);
            return true;
        }
        false
    }
    fn advance(&mut self, count: isize) {
        self.index += count;
        if self.index < self.len() {
            self.cur = self.at(self.index);
        }
    }
    fn get_next_digit(&mut self) -> bool {
        self.index += 1;
        self.index < self.len() && is_digit(self.at(self.index))
    }
    fn skip_white_spaces(&mut self) {
        while self.index + 1 < self.len() && is_white(self.at(self.index + 1)) {
            self.index += 1;
        }
    }
    fn skip_white_and_rtl(&mut self) -> bool {
        if self.index >= self.len() {
            return false;
        }
        if !is_white(self.cur) && self.cur != 0x200f {
            return true;
        }
        loop {
            self.index += 1;
            if self.index >= self.len() {
                return false;
            }
            self.cur = self.at(self.index);
            if !is_white(self.cur) && self.cur != 0x200f {
                return true;
            }
        }
    }
    /// `Match(char)`: a failed match at the end leaves the index past it.
    fn match_char(&mut self, ch: u8) -> bool {
        self.index += 1;
        if self.index >= self.len() {
            return false;
        }
        let u = self.at(self.index);
        if is(u, ch) || (ch == b' ' && (u == 0xa0 || u == 0x202f)) {
            self.cur = u16::from(ch);
            return true;
        }
        self.index -= 1;
        false
    }

    /// `GetSubString`: a run of digits (at most eight) or one other unit.
    fn sub_string(&self) -> Sub {
        let mut sub = Sub {
            index: self.index,
            length: 0,
            kind: SubKind::End,
            value: 0,
        };
        while self.index + sub.length < self.len() {
            let ch = self.at(self.index + sub.length);
            let kind = if is_digit(ch) {
                SubKind::Number
            } else {
                SubKind::Other
            };
            if sub.length == 0 {
                sub.kind = kind;
            } else if sub.kind != kind {
                break;
            }
            sub.length += 1;
            if kind == SubKind::Number {
                if sub.length > MAX_NUMBER_DIGITS {
                    sub.kind = SubKind::Invalid;
                    return sub;
                }
                sub.value = sub.value * 10 + i32::from(ch - u16::from(b'0'));
            } else {
                break;
            }
        }
        sub
    }
    fn consume(&mut self, sub: &Sub) {
        self.index = sub.index + sub.length;
        if self.index < self.len() {
            self.cur = self.at(self.index);
        }
    }

    /// `DateTimeFormatInfo.Tokenize` over the en-US table.
    fn tokenize(&mut self, mask: u16) -> Option<(u16, i32)> {
        let letter = is_letter(self.cur);
        let ch = if letter { lower(self.cur) } else { self.cur };
        let mut hash = usize::from(ch) % HASH_SIZE;
        let probe = 1 + usize::from(ch) % SECOND_PRIME;
        let remaining = self.len() - self.index;
        for _ in 0..HASH_SIZE {
            let &(_, text, kind, value) = slot(hash)?;
            let token: Vec<u16> = text.encode_utf16().collect();
            let tlen = token.len() as isize;
            if kind & mask > 0 && tlen <= remaining {
                let next = self.index + tlen;
                let boundary = !letter || next >= self.len() || !is_letter(self.at(next));
                let same = boundary
                    && token.iter().enumerate().all(|(k, &t)| {
                        let u = self.at(self.index + k as isize);
                        u == t || lower(u) == lower(t)
                    });
                if same {
                    self.advance(tlen);
                    return Some((kind & mask, value));
                }
            }
            hash += probe;
            if hash >= HASH_SIZE {
                hash -= HASH_SIZE;
            }
        }
        None
    }

    /// `GetRegularToken`.
    fn regular_token(&mut self) -> (u16, i32) {
        if self.index >= self.len() {
            return (END_OF_STRING, 0);
        }
        loop {
            if is_digit(self.cur) {
                let mut value = i32::from(self.cur - u16::from(b'0'));
                let start = self.index;
                loop {
                    self.index += 1;
                    if self.index >= self.len() {
                        break;
                    }
                    self.cur = self.at(self.index);
                    if !is_digit(self.cur) {
                        break;
                    }
                    value = value
                        .wrapping_mul(10)
                        .wrapping_add(i32::from(self.cur - u16::from(b'0')));
                }
                let digits = self.index - start;
                return if digits > MAX_NUMBER_DIGITS {
                    (NUMBER, -1)
                } else if digits < 3 {
                    (NUMBER, value)
                } else {
                    (YEAR_NUMBER, value)
                };
            }
            if is_white(self.cur) {
                loop {
                    self.index += 1;
                    if self.index >= self.len() {
                        return (END_OF_STRING, 0);
                    }
                    self.cur = self.at(self.index);
                    if !is_white(self.cur) {
                        break;
                    }
                }
                continue;
            }
            return self.tokenize(REGULAR_MASK).unwrap_or((UNKNOWN, 0));
        }
    }

    /// `GetSeparatorToken`: the token, the index and current character
    /// before it.
    fn separator_token(&mut self) -> (u16, isize, u16) {
        let before = (self.index, self.cur);
        if !self.skip_white_and_rtl() {
            return (SEP_END, before.0, before.1);
        }
        let kind = if is_digit(self.cur) {
            SEP_SPACE
        } else {
            self.tokenize(SEPARATOR_MASK)
                .map_or(SEP_SPACE, |(kind, _)| kind)
        };
        (kind, before.0, before.1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SubKind {
    Invalid,
    Number,
    End,
    Other,
}

struct Sub {
    index: isize,
    length: isize,
    kind: SubKind,
    value: i32,
}

// Token kinds after lexing (`DTT`). The first 18 index the state table.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Dtt {
    End,
    NumEnd,
    NumAmpm,
    NumSpace,
    NumDatesep,
    NumTimesep,
    MonthEnd,
    MonthSpace,
    MonthDatesep,
    NumDatesuff,
    NumTimesuff,
    DayOfWeek,
    YearSpace,
    YearDateSep,
    YearEnd,
    TimeZone,
    Era,
    // 17 is `NumUTCTimeMark`, which `Lex` never produces; its column stays
    // in the table.
    Unk = 18,
    NumLocalTimeMark = 19,
}

// Parse states (`DS`). Below ERROR: working states; above: terminal ones.
const BEGIN: u8 = 0;
const N: u8 = 1;
const NN: u8 = 2;
const D_ND: u8 = 3;
const D_NN: u8 = 4;
const D_NND: u8 = 5;
const D_M: u8 = 6;
const D_MN: u8 = 7;
const D_NM: u8 = 8;
const D_MND: u8 = 9;
const D_NDS: u8 = 10;
const D_Y: u8 = 11;
const D_YN: u8 = 12;
const D_YND: u8 = 13;
const D_YM: u8 = 14;
const D_YMD: u8 = 15;
const D_S: u8 = 16;
const T_S: u8 = 17;
const T_NT: u8 = 18;
const T_NNT: u8 = 19;
const ERROR: u8 = 20;
const DX_NN: u8 = 21;
const DX_NNN: u8 = 22;
const DX_MN: u8 = 23;
const DX_NM: u8 = 24;
const DX_MNN: u8 = 25;
const DX_DS: u8 = 26;
const DX_DSN: u8 = 27;
const DX_NDS: u8 = 28;
const DX_NNDS: u8 = 29;
const DX_YNN: u8 = 30;
const DX_YMN: u8 = 31;
const DX_YN: u8 = 32;
const DX_YM: u8 = 33;
const TX_N: u8 = 34;
const TX_NN: u8 = 35;
const TX_NNN: u8 = 36;
const TX_TS: u8 = 37;
const DX_NNY: u8 = 38;
const E: u8 = ERROR;

/// The next state for each working state (rows) and token (columns
/// `End` .. `NumUtcTimeMark`).
#[rustfmt::skip]
const STATES: [[u8; 18]; 20] = [
    [BEGIN, E, TX_N, N, D_ND, T_NT, E, D_M, D_M, D_S, T_S, BEGIN, D_Y, D_Y, E, BEGIN, BEGIN, E],
    [E, DX_NN, TX_NN, NN, D_NND, E, DX_NM, D_NM, D_MND, D_NDS, E, N, D_YN, D_YND, DX_YN, N, N, E],
    [DX_NN, DX_NNN, TX_NNN, DX_NNN, E, T_NT, DX_MNN, DX_MNN, E, E, T_S, NN, DX_NNY, E, DX_NNY, NN, NN, E],
    [E, DX_NN, E, D_NN, D_NND, E, DX_NM, D_MN, D_MND, E, E, D_ND, D_YN, D_YND, DX_YN, E, D_ND, E],
    [DX_NN, DX_NNN, TX_N, DX_NNN, E, T_NT, DX_MNN, DX_MNN, E, DX_DS, T_S, D_NN, DX_NNY, E, DX_NNY, E, D_NN, E],
    [E, DX_NNN, DX_NNN, DX_NNN, E, E, DX_MNN, DX_MNN, E, DX_DS, E, D_NND, DX_NNY, E, DX_NNY, E, D_NND, E],
    [E, DX_MN, E, D_MN, D_MND, E, E, E, E, E, E, D_M, D_YM, D_YMD, DX_YM, E, D_M, E],
    [DX_MN, DX_MNN, DX_MNN, DX_MNN, E, T_NT, E, E, E, DX_DS, T_S, D_MN, DX_YMN, E, DX_YMN, E, D_MN, E],
    [DX_NM, DX_MNN, DX_MNN, DX_MNN, E, T_NT, E, E, E, DX_DS, T_S, D_NM, DX_YMN, E, DX_YMN, E, D_NM, E],
    [E, DX_MNN, E, DX_MNN, E, E, E, E, E, E, E, D_MND, DX_YMN, E, DX_YMN, E, D_MND, E],
    [DX_NDS, DX_NNDS, DX_NNDS, DX_NNDS, E, T_NT, E, E, E, D_NDS, T_S, D_NDS, E, E, E, E, D_NDS, E],
    [E, DX_YN, E, D_YN, D_YND, E, DX_YM, D_YM, D_YMD, D_YM, E, D_Y, E, E, E, E, D_Y, E],
    [DX_YN, DX_YNN, DX_YNN, DX_YNN, E, E, DX_YMN, DX_YMN, E, E, E, D_YN, E, E, E, E, D_YN, E],
    [E, DX_YNN, DX_YNN, DX_YNN, E, E, DX_YMN, DX_YMN, E, E, E, D_YN, E, E, E, E, D_YN, E],
    [DX_YM, DX_YMN, DX_YMN, DX_YMN, E, E, E, E, E, E, E, D_YM, E, E, E, E, D_YM, E],
    [E, DX_YMN, DX_YMN, DX_YMN, E, E, E, E, E, E, E, D_YM, E, E, E, E, D_YM, E],
    [DX_DS, DX_DSN, TX_N, T_NT, E, T_NT, E, E, E, D_S, T_S, D_S, E, E, E, E, D_S, E],
    [TX_TS, TX_TS, TX_TS, T_NT, D_ND, E, E, E, E, D_S, T_S, T_S, E, E, E, T_S, T_S, E],
    [E, TX_NN, TX_NN, TX_NN, E, T_NNT, DX_NM, D_NM, E, E, T_S, E, E, E, E, T_NT, T_NT, TX_NN],
    [E, TX_NNN, TX_NNN, TX_NNN, E, E, E, E, E, E, T_S, T_NNT, E, E, E, T_NNT, T_NNT, TX_NNN],
];

fn next_state(state: u8, dtt: Dtt) -> u8 {
    STATES
        .get(usize::from(state))
        .and_then(|row| row.get(dtt as usize))
        .copied()
        .unwrap_or(ERROR)
}

// `ParseFlags`.
const HAVE_YEAR: u32 = 0x1;
const HAVE_MONTH: u32 = 0x2;
const HAVE_DAY: u32 = 0x4;
const HAVE_HOUR: u32 = 0x8;
const HAVE_MINUTE: u32 = 0x10;
const HAVE_SECOND: u32 = 0x20;
const HAVE_TIME: u32 = 0x40;
const HAVE_DATE: u32 = 0x80;
const TIME_ZONE_USED: u32 = 0x100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TimeMark {
    NotSet,
    Am,
    Pm,
}

/// `DateTimeRawInfo`. The three number slots keep old values after a
/// terminal state resets the count, as the C# buffer does.
struct Raw {
    num: [i32; 3],
    count: usize,
    month: i32,
    year: i32,
    day_of_week: i32,
    time_mark: TimeMark,
    fraction: f64,
}

impl Raw {
    fn add(&mut self, value: i32) -> Option<()> {
        *self.num.get_mut(self.count)? = value;
        self.count += 1;
        Some(())
    }
    fn n(&self, i: usize) -> i32 {
        self.num.get(i).copied().unwrap_or(0)
    }
}

/// `DateTimeResult`. The time fields start at 0, the date fields at -1.
struct Res {
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
    era: i32,
    flags: u32,
    offset: i64,
    now: i64,
}

impl Res {
    fn set_date(&mut self, year: i32, month: i32, day: i32) -> bool {
        if valid_day(year, month, day) {
            self.year = year;
            self.month = month;
            self.day = day;
            true
        } else {
            false
        }
    }
    fn default_year(&mut self) {
        self.year = civil(self.now.div_euclid(TICKS_PER_DAY)).0;
    }
    fn have_date(&mut self) -> Option<()> {
        if self.flags & HAVE_DATE != 0 {
            return None;
        }
        Some(())
    }
    fn done_date(&mut self, ok: bool) -> Option<()> {
        ok.then(|| self.flags |= HAVE_DATE)
    }
}

struct Tok {
    dtt: Dtt,
    suffix: u16,
    num: i32,
}

fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `GregorianCalendar.IsValidDay` for the current era.
fn valid_day(year: i32, month: i32, day: i32) -> bool {
    (1..=9999).contains(&year)
        && (1..=12).contains(&month)
        && day >= 1
        && day <= days_in_month(year, month)
}

/// Days from 0001-01-01 to the given date.
fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    const BEFORE: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let y = i64::from(year) - 1;
    let mut days = y * 365 + y / 4 - y / 100 + y / 400;
    days += BEFORE[usize::try_from(month - 1).unwrap_or(0).min(11)];
    if month > 2 && is_leap(year) {
        days += 1;
    }
    days + i64::from(day) - 1
}

/// The (year, month, day) of a day count from 0001-01-01.
fn civil(days: i64) -> (i32, i32, i32) {
    // Shift to a 1 March based era count (Howard Hinnant's algorithm).
    let z = days + 306;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year as i32, month as i32, day as i32)
}

/// `Calendar.TryToDateTime` with no milliseconds.
fn to_ticks(year: i32, month: i32, day: i32, hour: i32, minute: i32, second: i32) -> Option<i64> {
    if !valid_day(year, month, day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return None;
    }
    let seconds = i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    Some(days_from_civil(year, month, day) * TICKS_PER_DAY + seconds * TICKS_PER_SECOND)
}

/// `DateTime.TryAddTicks`.
fn add_ticks(ticks: i64, add: i64) -> Option<i64> {
    ticks
        .checked_add(add)
        .filter(|t| (0..=MAX_TICKS).contains(t))
}

/// `Calendar.ToFourDigitYear` for a year below 100.
fn adjust_year(year: i32) -> Option<i32> {
    if year < 0 {
        return None;
    }
    if year < 100 {
        let century = TWO_DIGIT_YEAR_MAX / 100 - i32::from(year > TWO_DIGIT_YEAR_MAX % 100);
        return Some(century * 100 + year);
    }
    Some(year)
}

/// `ParseFraction`: digits after the current unit, summed as doubles.
fn parse_fraction(s: &mut DtStr) -> (bool, f64) {
    let mut result = 0.0f64;
    let mut base = 0.1f64;
    let mut digits = 0;
    while s.get_next() && is_digit(s.cur) {
        result += f64::from(s.cur - u16::from(b'0')) * base;
        base *= 0.1;
        digits += 1;
    }
    (digits > 0, result)
}

/// `ParseTimeZone`: `+8`, `+08`, `+8:00`, `+0800`, as ticks.
fn parse_time_zone(s: &mut DtStr) -> Option<i64> {
    let sub = s.sub_string();
    if sub.length != 1 {
        return None;
    }
    let sign = s.at(sub.index);
    if !is(sign, b'+') && !is(sign, b'-') {
        return None;
    }
    s.consume(&sub);
    let sub = s.sub_string();
    if sub.kind != SubKind::Number {
        return None;
    }
    let (hours, minutes);
    if sub.length == 1 || sub.length == 2 {
        hours = sub.value;
        s.consume(&sub);
        let sub = s.sub_string();
        if sub.length == 1 && is(s.at(sub.index), b':') {
            s.consume(&sub);
            let sub = s.sub_string();
            if sub.kind != SubKind::Number || sub.length < 1 || sub.length > 2 {
                return None;
            }
            minutes = sub.value;
            s.consume(&sub);
        } else {
            minutes = 0;
        }
    } else if sub.length == 3 || sub.length == 4 {
        hours = sub.value / 100;
        minutes = sub.value % 100;
        s.consume(&sub);
    } else {
        return None;
    }
    if !(0..60).contains(&minutes) {
        return None;
    }
    let ticks = (i64::from(hours) * 3600 + i64::from(minutes) * 60) * TICKS_PER_SECOND;
    Some(if is(sign, b'-') { -ticks } else { ticks })
}

/// `HandleTimeZone`: an offset after a time, past white space.
fn handle_time_zone(s: &mut DtStr, r: &mut Res) -> Option<()> {
    if s.index < s.len() - 1 {
        let mut next = s.at(s.index);
        let mut white = 0;
        while is_white(next) && s.index + white < s.len() - 1 {
            white += 1;
            next = s.at(s.index + white);
        }
        if is(next, b'+') || is(next, b'-') {
            s.index += white;
            if r.flags & TIME_ZONE_USED != 0 {
                return None;
            }
            r.flags |= TIME_ZONE_USED;
            r.offset = parse_time_zone(s)?;
        }
    }
    Some(())
}

/// `VerifyValidPunctuation`: surrounding `#` and trailing NULs.
fn valid_punctuation(s: &mut DtStr) -> bool {
    let ch = s.at(s.index);
    if is(ch, b'#') {
        let (mut start, mut end) = (false, false);
        for &u in s.v {
            if is(u, b'#') {
                if start {
                    if end {
                        return false;
                    }
                    end = true;
                } else {
                    start = true;
                }
            } else if u == 0 {
                if !end {
                    return false;
                }
            } else if !is_white(u) && (!start || end) {
                return false;
            }
        }
        if !end {
            return false;
        }
        s.get_next();
        return true;
    }
    if ch == 0 {
        let from = usize::try_from(s.index + 1).unwrap_or(0);
        if s.v.get(from..).unwrap_or(&[]).iter().any(|&u| u != 0) {
            return false;
        }
        s.index = s.len();
        return true;
    }
    false
}

/// What `Lex` adds after a number for each separator.
fn number_separator(
    s: &mut DtStr,
    dps: u8,
    tok: &mut Tok,
    raw: &mut Raw,
    r: &mut Res,
) -> Option<()> {
    let (sep, before_index, before_cur) = s.separator_token();
    match sep {
        SEP_END => {
            tok.dtt = Dtt::NumEnd;
            raw.add(tok.num)?;
        }
        SEP_AM | SEP_PM => {
            if raw.time_mark == TimeMark::NotSet {
                raw.time_mark = if sep == SEP_AM {
                    TimeMark::Am
                } else {
                    TimeMark::Pm
                };
                tok.dtt = Dtt::NumAmpm;
                // "1/10 5 AM": the two numbers before are a month and day.
                if dps == D_NN {
                    terminal(DX_NN, r, raw)?;
                }
                raw.add(tok.num)?;
            } else {
                // C# records the failure but goes on with an unknown token.
                return Some(());
            }
            if dps == T_NNT || dps == T_NT {
                handle_time_zone(s, r)?;
            }
        }
        SEP_SPACE => {
            tok.dtt = Dtt::NumSpace;
            raw.add(tok.num)?;
        }
        SEP_DATE => {
            tok.dtt = Dtt::NumDatesep;
            raw.add(tok.num)?;
        }
        SEP_DATE_OR_OFFSET => {
            if next_state(dps, Dtt::NumDatesep) == ERROR && next_state(dps, Dtt::NumSpace) > ERROR {
                s.index = before_index;
                s.cur = before_cur;
                tok.dtt = Dtt::NumSpace;
            } else {
                tok.dtt = Dtt::NumDatesep;
            }
            raw.add(tok.num)?;
        }
        SEP_TIME => {
            tok.dtt = Dtt::NumTimesep;
            raw.add(tok.num)?;
        }
        SEP_YEAR_SUFF => {
            tok.num = adjust_year(tok.num).filter(|&y| y <= 9999)?;
            tok.dtt = Dtt::NumDatesuff;
            tok.suffix = sep;
        }
        SEP_MONTH_SUFF | SEP_DAY_SUFF => {
            tok.dtt = Dtt::NumDatesuff;
            tok.suffix = sep;
        }
        SEP_HOUR_SUFF | SEP_MINUTE_SUFF | SEP_SECOND_SUFF => {
            tok.dtt = Dtt::NumTimesuff;
            tok.suffix = sep;
        }
        SEP_LOCAL_TIME_MARK => {
            tok.dtt = Dtt::NumLocalTimeMark;
            raw.add(tok.num)?;
        }
        _ => return None,
    }
    Some(())
}

/// `Lex`: read one token. `None` is a parse failure.
fn lex(dps: u8, s: &mut DtStr, tok: &mut Tok, raw: &mut Raw, r: &mut Res) -> Option<()> {
    tok.dtt = Dtt::Unk;
    let (kind, value) = s.regular_token();
    match kind {
        NUMBER | YEAR_NUMBER => {
            if raw.count == 3 || value == -1 {
                return None;
            }
            if dps == T_NNT && s.index < s.len() - 1 {
                let next = s.at(s.index);
                if is(next, b'.') || is(next, b',') {
                    // No digits after the dot just drops the dot.
                    let (_, fraction) = parse_fraction(s);
                    raw.fraction = fraction;
                }
            }
            if (dps == T_NNT || dps == T_NT) && s.index < s.len() - 1 {
                handle_time_zone(s, r)?;
            }
            tok.num = value;
            if kind == YEAR_NUMBER {
                if raw.year != -1 {
                    return None;
                }
                raw.year = value;
                let (sep, before_index, before_cur) = s.separator_token();
                match sep {
                    SEP_END => tok.dtt = Dtt::YearEnd,
                    SEP_AM | SEP_PM => {
                        if raw.time_mark == TimeMark::NotSet {
                            raw.time_mark = if sep == SEP_AM {
                                TimeMark::Am
                            } else {
                                TimeMark::Pm
                            };
                            tok.dtt = Dtt::YearSpace;
                        }
                    }
                    SEP_SPACE => tok.dtt = Dtt::YearSpace,
                    SEP_DATE => tok.dtt = Dtt::YearDateSep,
                    SEP_DATE_OR_OFFSET => {
                        if next_state(dps, Dtt::YearDateSep) == ERROR
                            && next_state(dps, Dtt::YearSpace) > ERROR
                        {
                            s.index = before_index;
                            s.cur = before_cur;
                            tok.dtt = Dtt::YearSpace;
                        } else {
                            tok.dtt = Dtt::YearDateSep;
                        }
                    }
                    SEP_YEAR_SUFF | SEP_MONTH_SUFF | SEP_DAY_SUFF => {
                        tok.dtt = Dtt::NumDatesuff;
                        tok.suffix = sep;
                    }
                    SEP_HOUR_SUFF | SEP_MINUTE_SUFF | SEP_SECOND_SUFF => {
                        tok.dtt = Dtt::NumTimesuff;
                        tok.suffix = sep;
                    }
                    // A time separator after a year: the en-US date and
                    // time separators differ.
                    _ => return None,
                }
                return Some(());
            }
            number_separator(s, dps, tok, raw, r)?;
        }
        DAY_OF_WEEK => {
            if raw.day_of_week != -1 {
                return None;
            }
            raw.day_of_week = value;
            tok.dtt = Dtt::DayOfWeek;
        }
        MONTH => {
            if raw.month != -1 {
                return None;
            }
            let (sep, before_index, before_cur) = s.separator_token();
            tok.dtt = match sep {
                SEP_END => Dtt::MonthEnd,
                SEP_SPACE => Dtt::MonthSpace,
                SEP_DATE => Dtt::MonthDatesep,
                SEP_DATE_OR_OFFSET => {
                    if next_state(dps, Dtt::MonthDatesep) == ERROR
                        && next_state(dps, Dtt::MonthSpace) > ERROR
                    {
                        s.index = before_index;
                        s.cur = before_cur;
                        Dtt::MonthSpace
                    } else {
                        Dtt::MonthDatesep
                    }
                }
                _ => return None,
            };
            raw.month = value;
        }
        ERA => {
            if r.era == -1 {
                return None;
            }
            r.era = value;
            tok.dtt = Dtt::Era;
        }
        TIME_ZONE => {
            if r.flags & TIME_ZONE_USED != 0 {
                return None;
            }
            tok.dtt = Dtt::TimeZone;
            r.flags |= TIME_ZONE_USED;
            r.offset = 0;
        }
        END_OF_STRING => tok.dtt = Dtt::End,
        DATE_WORD | IGNORABLE => {}
        AM | PM => {
            if raw.time_mark != TimeMark::NotSet {
                return None;
            }
            raw.time_mark = if value == 0 {
                TimeMark::Am
            } else {
                TimeMark::Pm
            };
        }
        _ => {
            // An unknown token.
            if is_letter(s.cur) {
                return None;
            }
            let ch = s.cur;
            if (is(ch, b'-') || is(ch, b'+')) && r.flags & TIME_ZONE_USED == 0 {
                let original = s.index;
                if let Some(offset) = parse_time_zone(s) {
                    r.offset = offset;
                    r.flags |= TIME_ZONE_USED;
                    return Some(());
                }
                s.index = original;
            }
            if valid_punctuation(s) {
                return Some(());
            }
            return None;
        }
    }
    Some(())
}

/// `ProcessDateTimeSuffix`.
fn suffix(r: &mut Res, raw: &mut Raw, tok: &Tok) -> Option<()> {
    let (flag, value) = match tok.suffix {
        SEP_YEAR_SUFF => (HAVE_YEAR, &mut r.year),
        SEP_MONTH_SUFF => (HAVE_MONTH, &mut r.month),
        SEP_DAY_SUFF => (HAVE_DAY, &mut r.day),
        SEP_HOUR_SUFF => (HAVE_HOUR, &mut r.hour),
        SEP_MINUTE_SUFF => (HAVE_MINUTE, &mut r.minute),
        SEP_SECOND_SUFF => (HAVE_SECOND, &mut r.second),
        _ => return Some(()),
    };
    if r.flags & flag != 0 {
        return None;
    }
    *value = tok.num;
    r.flags |= flag;
    match tok.suffix {
        SEP_YEAR_SUFF => raw.year = tok.num,
        SEP_MONTH_SUFF => raw.month = tok.num,
        _ => {}
    }
    Some(())
}

/// `ProcessTerminalState` with the en-US orders: short date M/d/yyyy
/// (MDY), month and day "MMMM d" (MD), year and month "MMMM yyyy" (MY).
fn terminal(dps: u8, r: &mut Res, raw: &mut Raw) -> Option<()> {
    let (n1, n2, n3) = (raw.n(0), raw.n(1), raw.n(2));
    match dps {
        DX_NN => {
            r.have_date()?;
            r.default_year();
            let ok = r.set_date(r.year, n1, n2);
            r.done_date(ok)?;
        }
        DX_NNN => {
            r.have_date()?;
            let ok = adjust_year(n3).is_some_and(|y| r.set_date(y, n1, n2));
            r.done_date(ok)?;
        }
        DX_MN | DX_NM => {
            r.have_date()?;
            r.default_year();
            if !r.set_date(r.year, raw.month, n1) {
                return None;
            }
        }
        DX_MNN => {
            r.have_date()?;
            let ok = adjust_year(n2).is_some_and(|y| r.set_date(y, raw.month, n1))
                || adjust_year(n1).is_some_and(|y| r.set_date(y, raw.month, n2));
            r.done_date(ok)?;
        }
        DX_DS | TX_TS => {}
        DX_YNN | DX_NNY => {
            r.have_date()?;
            let ok = r.set_date(raw.year, n1, n2);
            r.done_date(ok)?;
        }
        DX_YMN => {
            r.have_date()?;
            let ok = r.set_date(raw.year, raw.month, n1);
            r.done_date(ok)?;
        }
        DX_YN => {
            r.have_date()?;
            let ok = r.set_date(raw.year, n1, 1);
            r.done_date(ok)?;
        }
        DX_YM => {
            r.have_date()?;
            let ok = r.set_date(raw.year, raw.month, 1);
            r.done_date(ok)?;
        }
        TX_N | TX_NN | TX_NNN => {
            if r.flags & HAVE_TIME != 0 {
                return None;
            }
            if dps == TX_N && raw.time_mark == TimeMark::NotSet {
                return None;
            }
            r.hour = n1;
            if dps != TX_N {
                r.minute = n2;
            }
            if dps == TX_NNN {
                r.second = n3;
            }
            r.flags |= HAVE_TIME;
        }
        DX_DSN => {
            if raw.count != 1 || r.day != -1 {
                return None;
            }
            r.day = n1;
        }
        DX_NDS => {
            if r.month == -1 || r.year != -1 {
                return None;
            }
            r.year = adjust_year(n1)?;
            r.day = 1;
        }
        DX_NNDS => {
            let ok = if r.flags & HAVE_YEAR != 0 {
                r.flags & (HAVE_MONTH | HAVE_DAY) == 0
                    && adjust_year(raw.year).is_some_and(|y| {
                        r.year = y;
                        r.set_date(y, n1, n2)
                    })
            } else if r.flags & HAVE_MONTH != 0 {
                // Not YMD, so the day comes first.
                r.flags & (HAVE_YEAR | HAVE_DAY) == 0
                    && adjust_year(n2).is_some_and(|y| r.set_date(y, r.month, n1))
            } else {
                false
            };
            if !ok {
                return None;
            }
        }
        _ => {}
    }
    if dps > ERROR {
        raw.count = 0;
    }
    Some(())
}

/// `DetermineTimeZoneAdjustments` and `AdjustTimeZoneToLocal` with no
/// styles and a UTC local zone.
fn adjust_zone(ticks: i64, r: &Res) -> Option<i64> {
    if !(-MAX_OFFSET..=MAX_OFFSET).contains(&r.offset) {
        return None;
    }
    if r.flags & TIME_ZONE_USED == 0 {
        return Some(ticks);
    }
    let mut out = ticks - r.offset;
    if ticks < TICKS_PER_DAY && out < 0 {
        out += TICKS_PER_DAY;
    }
    (0..=MAX_TICKS).contains(&out).then_some(out)
}

/// `ParseISO8601`: the time after `yyyy-MM-ddT`.
fn iso8601(s: &mut DtStr, raw: &Raw, r: &mut Res) -> Option<i64> {
    s.index -= 1;
    let mut second = 0;
    let mut part = 0.0f64;
    s.skip_white_spaces();
    let hour = parse_two_digits(s)?;
    s.skip_white_spaces();
    if !s.match_char(b':') {
        return None;
    }
    s.skip_white_spaces();
    let minute = parse_two_digits(s)?;
    s.skip_white_spaces();
    if s.match_char(b':') {
        s.skip_white_spaces();
        second = parse_two_digits(s)?;
        if s.match_char(b'.') || s.match_char(b',') {
            let (ok, fraction) = parse_fraction(s);
            if !ok {
                return None;
            }
            part = fraction;
            s.index -= 1;
        }
        s.skip_white_spaces();
    }
    if s.get_next() {
        let ch = s.at(s.index);
        if is(ch, b'+') || is(ch, b'-') {
            r.flags |= TIME_ZONE_USED;
            r.offset = parse_time_zone(s)?;
            s.index -= 1;
        } else if is(ch, b'Z') || is(ch, b'z') {
            r.flags |= TIME_ZONE_USED;
            r.offset = 0;
        } else {
            s.index -= 1;
        }
        s.skip_white_spaces();
        if s.match_char(b'#') {
            if !valid_punctuation(s) {
                return None;
            }
            s.skip_white_spaces();
        }
        if s.match_char(0) && !valid_punctuation(s) {
            return None;
        }
        if s.get_next() {
            return None;
        }
    }
    let ticks = to_ticks(raw.year, raw.n(0), raw.n(1), hour, minute, second)?;
    let ticks = add_ticks(ticks, round_ticks(part))?;
    adjust_zone(ticks, r)
}

/// `ParseDigits(str, 2)`: exactly two digits.
fn parse_two_digits(s: &mut DtStr) -> Option<i32> {
    let start = s.index;
    let mut value = 0;
    for _ in 0..2 {
        if !s.get_next_digit() {
            s.index = start;
            return None;
        }
        value = value * 10 + i32::from(s.at(s.index) - u16::from(b'0'));
    }
    Some(value)
}

/// `(long)Math.Round(fraction * TimeSpan.TicksPerSecond)`.
fn round_ticks(fraction: f64) -> i64 {
    (fraction * TICKS_PER_SECOND as f64).round_ties_even() as i64
}

/// `DateTimeParse.TryParse` with no styles, as `DateTime` ticks.
fn try_parse(v: &[u16], now: i64) -> Option<i64> {
    if v.is_empty() {
        return None;
    }
    let mut s = DtStr {
        v,
        index: -1,
        cur: 0,
    };
    let mut r = Res {
        year: -1,
        month: -1,
        day: -1,
        hour: 0,
        minute: 0,
        second: 0,
        era: 0,
        flags: 0,
        offset: 0,
        now,
    };
    let mut raw = Raw {
        num: [0; 3],
        count: 0,
        month: -1,
        year: -1,
        day_of_week: -1,
        time_mark: TimeMark::NotSet,
        fraction: -1.0,
    };
    let mut tok = Tok {
        dtt: Dtt::Unk,
        suffix: SEP_UNK,
        num: 0,
    };
    let mut dps = BEGIN;
    let mut reached = false;
    s.get_next();
    // Every token moves the index forward; the bound is only a guard.
    for _ in 0..=v.len() + 2 {
        lex(dps, &mut s, &mut tok, &mut raw, &mut r)?;
        if tok.dtt != Dtt::Unk {
            if tok.suffix != SEP_UNK {
                suffix(&mut r, &mut raw, &tok)?;
                tok.suffix = SEP_UNK;
            }
            if tok.dtt == Dtt::NumLocalTimeMark {
                if dps == D_YND || dps == D_YN {
                    return iso8601(&mut s, &raw, &mut r);
                }
                return None;
            }
            dps = next_state(dps, tok.dtt);
            if dps == ERROR {
                return None;
            }
            if dps > ERROR {
                terminal(dps, &mut r, &mut raw)?;
                reached = true;
                dps = BEGIN;
            }
        }
        if matches!(tok.dtt, Dtt::End | Dtt::NumEnd | Dtt::MonthEnd) {
            return finish(&mut r, &raw, reached);
        }
    }
    None
}

/// The end of `TryParse`: the time mark, the missing date parts, the
/// fraction, the day of week and the zone.
fn finish(r: &mut Res, raw: &Raw, reached: bool) -> Option<i64> {
    if !reached {
        return None;
    }
    match raw.time_mark {
        TimeMark::NotSet => {}
        TimeMark::Am => {
            if !(0..=12).contains(&r.hour) {
                return None;
            }
            if r.hour == 12 {
                r.hour = 0;
            }
        }
        TimeMark::Pm => {
            if !(0..=23).contains(&r.hour) {
                return None;
            }
            if r.hour < 12 {
                r.hour += 12;
            }
        }
    }
    // CheckDefaultDateTime.
    if r.year == -1 || r.month == -1 || r.day == -1 {
        let (year, month, day) = civil(r.now.div_euclid(TICKS_PER_DAY));
        if r.month == -1 && r.day == -1 {
            if r.year == -1 {
                (r.year, r.month, r.day) = (year, month, day);
            } else {
                (r.month, r.day) = (1, 1);
            }
        } else {
            if r.year == -1 {
                r.year = year;
            }
            if r.month == -1 {
                r.month = 1;
            }
            if r.day == -1 {
                r.day = 1;
            }
        }
    }
    let mut ticks = to_ticks(r.year, r.month, r.day, r.hour, r.minute, r.second)?;
    if raw.fraction > 0.0 {
        ticks = add_ticks(ticks, round_ticks(raw.fraction))?;
    }
    if raw.day_of_week != -1 {
        let weekday = (ticks / TICKS_PER_DAY + 1) % 7;
        if i64::from(raw.day_of_week) != weekday {
            return None;
        }
    }
    adjust_zone(ticks, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `DateTime.TryParse` results from the C# probe (.NET 10.0.14,
    /// `CultureInfo("en-us", false)`, TZ=UTC), as ticks since the epoch.
    #[test]
    fn matches_the_csharp_probe() {
        let cases: &[(&str, Option<i64>)] = &[
            ("1/2/2020", Some(15_779_232_000_000_000)),
            ("1/2/50", Some(-6_310_656_000_000_000)),
            ("2/29/2019", None),
            ("1/2/2020 3:04 PM", Some(15_779_774_400_000_000)),
            (
                "Thursday, January 2, 2020 3:04:05 PM",
                Some(15_779_774_450_000_000),
            ),
            (
                "Thu, 02 Jan 2020 03:04:05 GMT",
                Some(15_779_342_450_000_000),
            ),
            ("Wed, 02 Jan 2020 03:04:05 GMT", None),
            ("January 2020", Some(15_778_368_000_000_000)),
            ("02-Jan-2020", Some(15_779_232_000_000_000)),
            ("1999 Feb 3 AM", Some(9_180_000_000_000_000)),
            ("Jan 2 2020 AM", Some(15_779_232_000_000_000)),
            ("2 Jan 2020 AD", Some(15_779_232_000_000_000)),
            (
                "2020\u{5e74}1\u{6708}2\u{65e5}",
                Some(15_779_232_000_000_000),
            ),
            ("#1/2/2020#", Some(15_779_232_000_000_000)),
            ("1/2/2020\0", Some(15_779_232_000_000_000)),
            ("20200102", None),
            (
                "2024-05-06T12:34:56.123456789012345678901234567890123Z",
                Some(17_149_988_961_234_568),
            ),
            (
                "2024-05-06T12:34:56.999999999999999999999999999999999999999999999Z",
                Some(17_149_988_970_000_000),
            ),
            ("9999-12-31T23:59:59.99999999Z", None),
            ("0001-01-01T00:00:00+01:00", Some(-621_355_140_000_000_000)),
            ("2020-01-02T03:04:05-14:00", Some(15_779_846_450_000_000)),
            ("2020-01-02T03:04:05+15:00", None),
            ("2020-01-02T03:04:05.5+02:00", Some(15_779_270_455_000_000)),
            ("2020/01/02 03:04:05.5", Some(15_779_342_455_000_000)),
            (" 2020-01-02 03:04:05 ", Some(15_779_342_450_000_000)),
            ("2020-01-02 3:4", Some(15_779_342_400_000_000)),
            ("2020-01-02T3:04:05", None),
            ("2010-04-16T21:34:02+00:00Z", None),
            ("1/2/2020 3:04 a.m.", None),
            ("", None),
        ];
        for &(text, ticks) in cases {
            assert_eq!(parse_date_text(text), ticks, "{text:?}");
        }
    }

    #[test]
    fn a_time_alone_is_today() {
        let now = now_ticks();
        let today = now - now.rem_euclid(TICKS_PER_DAY) - UNIX_EPOCH_TICKS;
        let got = parse_date_text("03:04").unwrap();
        // The day can turn over between the two clock reads.
        let expect = today + (3 * 3600 + 4 * 60) * TICKS_PER_SECOND;
        assert!(got == expect || got == expect + TICKS_PER_DAY, "{got}");
    }

    #[test]
    fn days_round_trip() {
        for days in [0, 1, 58, 59, 365, 719_162, 730_119, 3_652_058] {
            let (y, m, d) = civil(days);
            assert_eq!(days_from_civil(y, m, d), days, "{days}");
        }
        assert_eq!(civil(719_162), (1970, 1, 1));
        assert_eq!(
            days_from_civil(1970, 1, 1) * TICKS_PER_DAY,
            UNIX_EPOCH_TICKS
        );
    }
}
