// Lexer.cs, JsonReader.cs and ParserToken.cs (LitJson):
//   The authors disclaim copyright to this source code. For more details, see
//   the COPYING file included with this distribution.
//
// OSDJson.cs and StructuredData.cs (OpenMetaverse.StructuredData):
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// BaseHttpServer.cs (Tranquillity):
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
// Redistribution and use in source and binary forms, with or without
// modification, are permitted under the BSD-3-Clause terms carried in
// crates/ferroan-client/src/caps.rs.
//
// Ported from OpenMetaverse.StructuredData/JSON/{Lexer,JsonReader,ParserToken,
// JsonMapper,OSDJson}.cs at OpenSim-NGC/libopenmetaverse @
// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b, and HandleJsonRpcRequests and
// HandleRequest in Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs
// at KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// (unchanged at OpenSim-NGC/OpenSim-Tranquillity @
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a).
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Status of a JSON-RPC POST to `/`.
//!
//! `HandleJsonRpcRequests` casts `OSDParser.DeserializeJson(body)` to
//! `OSDMap`. A LitJson `JsonException` is caught and the reply is 200. A
//! value that is not a map fails the cast, `HandleRequest` catches that and
//! answers 500. Only the LitJson lexer and parse automaton are ported here,
//! to tell those apart; no value is built.
//!
//! LitJson's quirks decide the status:
//! - A body that is empty, whitespace or comments, or whose first token runs
//!   into the end of the body (a number, an open string or comment), reads as
//!   no value: 500.
//! - The top level must open with `[` or `{`; any other first token throws.
//! - A top-level array that parses is 500, but only if the one token the
//!   reader lexes after its `]` does not throw. Anything after that token is
//!   never read.
//! - A top-level object is 200 whether it parses or throws.
//! - A number that only `ulong` holds (2^63 to 2^64 - 1, no fraction or
//!   exponent) is read as a boxed `ulong`, and `JsonMapper.ReadValue`'s
//!   `(long)reader.Value` throws `InvalidCastException`: 500, at any depth.
//!   That happens after the reader lexes the token that follows the number,
//!   so a lexer error there, or the end of the body, still throws first.

use axum::http::StatusCode;

/// The status `BaseHttpServer` sends for a JSON-RPC POST to `/` when no
/// JSON-RPC method is registered.
pub(crate) fn status(body: &[u8]) -> StatusCode {
    match top_level(body) {
        // `(OSDMap)new OSD()`, `(OSDMap)OSDArray` and `(long)(object)ulong`
        // throw InvalidCastException.
        Ok(Top::Nothing | Top::Array | Top::UnsignedCast) => StatusCode::INTERNAL_SERVER_ERROR,
        Ok(Top::Object) | Err(Thrown) => StatusCode::OK,
    }
}

/// A LitJson `JsonException`.
#[derive(Debug, PartialEq, Eq)]
struct Thrown;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Top {
    /// `JsonReader.Read` returned false before any token.
    Nothing,
    Array,
    Object,
    /// `ReadValue` cast a `ulong` number to `long` before the value ended.
    UnsignedCast,
}

/// `StreamReader(stream)`: UTF-8 unless a byte order mark names UTF-16 or
/// UTF-32. Undecodable input becomes U+FFFD. The lexer compares only ASCII,
/// so whole characters stand in for UTF-16 code units.
fn decode(body: &[u8]) -> Box<dyn Iterator<Item = char> + Send + '_> {
    const BAD: char = char::REPLACEMENT_CHARACTER;
    fn units16(rest: &[u8], big: bool) -> impl Iterator<Item = char> + Send + '_ {
        let pairs = rest.as_chunks::<2>().0.iter().map(move |pair| {
            if big {
                u16::from_be_bytes(*pair)
            } else {
                u16::from_le_bytes(*pair)
            }
        });
        let odd = (!rest.len().is_multiple_of(2)).then_some(BAD);
        char::decode_utf16(pairs)
            .map(|unit| unit.unwrap_or(BAD))
            .chain(odd)
    }
    fn units32(rest: &[u8], big: bool) -> impl Iterator<Item = char> + Send + '_ {
        let tail = (!rest.len().is_multiple_of(4)).then_some(BAD);
        rest.as_chunks::<4>()
            .0
            .iter()
            .map(move |quad| {
                let value = if big {
                    u32::from_be_bytes(*quad)
                } else {
                    u32::from_le_bytes(*quad)
                };
                char::from_u32(value).unwrap_or(BAD)
            })
            .chain(tail)
    }
    match body {
        [0x00, 0x00, 0xFE, 0xFF, rest @ ..] => Box::new(units32(rest, true)),
        [0xFF, 0xFE, 0x00, 0x00, rest @ ..] => Box::new(units32(rest, false)),
        [0xFE, 0xFF, rest @ ..] => Box::new(units16(rest, true)),
        [0xFF, 0xFE, rest @ ..] => Box::new(units16(rest, false)),
        [0xEF, 0xBB, 0xBF, rest @ ..] => Box::new(utf8(rest)),
        _ => Box::new(utf8(body)),
    }
}

fn utf8(bytes: &[u8]) -> impl Iterator<Item = char> + Send + '_ {
    bytes.utf8_chunks().flat_map(|chunk| {
        chunk
            .valid()
            .chars()
            .chain((!chunk.invalid().is_empty()).then_some(char::REPLACEMENT_CHARACTER))
    })
}

/// A lexer token. `Char` is one of `"` `,` `:` `[` `]` `{` `}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Char(char),
    /// `unsigned` is `JsonReader.ProcessNumber` taking its `ulong` branch.
    Number {
        unsigned: bool,
    },
    True,
    False,
    Null,
    CharSeq,
}

/// `LitJson.Lexer` with comments and single-quoted strings allowed, its
/// defaults. Values are not kept.
struct Lexer<I> {
    input: std::iter::Fuse<I>,
    /// `input_buffer`. C# uses 0 as empty; nothing ever puts NUL back.
    unget: Option<char>,
    /// `input_char`; `None` is C#'s -1.
    current: Option<char>,
    end_of_input: bool,
    state: u8,
    /// `FsmContext.StateStack`.
    resume: u8,
    next: u8,
    ret: bool,
    /// The number being lexed while it is digits only and fits `u64`; any
    /// sign, fraction, exponent or overflow makes it `None`.
    digits: Option<u64>,
}

impl<I: Iterator<Item = char>> Lexer<I> {
    fn new(input: I) -> Self {
        Self {
            input: input.fuse(),
            unget: None,
            current: None,
            end_of_input: false,
            state: 1,
            resume: 0,
            next: 1,
            ret: false,
            digits: None,
        }
    }

    fn get_char(&mut self) -> bool {
        self.current = self.unget.take().or_else(|| self.input.next());
        if self.current.is_none() {
            self.end_of_input = true;
            return false;
        }
        true
    }

    fn unget_char(&mut self) {
        self.unget = self.current;
    }

    fn is_space(c: char) -> bool {
        c == ' ' || ('\t'..='\r').contains(&c)
    }

    /// Goes to `state` and succeeds.
    fn go(&mut self, state: u8) -> bool {
        self.next = state;
        true
    }

    /// Returns a token and goes to `state`.
    fn emit(&mut self, state: u8) -> bool {
        self.ret = true;
        self.next = state;
        true
    }

    /// The tail shared by states 3, 4, 6 and 8 after a number's digits.
    fn number_end(&mut self, c: char, exponent: bool, fraction: bool) -> bool {
        if Self::is_space(c) {
            return self.emit(1);
        }
        match c {
            ',' | ']' | '}' => {
                self.unget_char();
                self.emit(1)
            }
            '.' if fraction => {
                self.digits = None;
                self.go(5)
            }
            'e' | 'E' if exponent => {
                self.digits = None;
                self.go(7)
            }
            _ => false,
        }
    }

    /// One `StateN` handler. False is the handler's `return false`.
    fn step(&mut self, state: u8) -> bool {
        match state {
            1 => {
                while self.get_char() {
                    let Some(c) = self.current else { break };
                    if Self::is_space(c) {
                        continue;
                    }
                    return match c {
                        '1'..='9' => {
                            self.digits = c.to_digit(10).map(u64::from);
                            self.go(3)
                        }
                        '"' => self.emit(19),
                        ',' | ':' | '[' | ']' | '{' | '}' => self.emit(1),
                        '-' => {
                            self.digits = None;
                            self.go(2)
                        }
                        '0' => {
                            self.digits = Some(0);
                            self.go(4)
                        }
                        'f' => self.go(12),
                        'n' => self.go(16),
                        't' => self.go(9),
                        '\'' => {
                            self.current = Some('"');
                            self.emit(23)
                        }
                        '/' => self.go(25),
                        _ => false,
                    };
                }
                true
            }
            2 => {
                self.get_char();
                match self.current {
                    Some('1'..='9') => self.go(3),
                    Some('0') => self.go(4),
                    _ => false,
                }
            }
            3 | 6 | 8 => {
                while self.get_char() {
                    let Some(c) = self.current else { break };
                    if let Some(d) = c.to_digit(10) {
                        self.digits = self
                            .digits
                            .and_then(|v| v.checked_mul(10)?.checked_add(u64::from(d)));
                        continue;
                    }
                    return self.number_end(c, state != 8, state == 3);
                }
                true
            }
            4 => {
                self.get_char();
                match self.current {
                    Some(c) => self.number_end(c, true, true),
                    None => false,
                }
            }
            5 => {
                self.get_char();
                match self.current {
                    Some(c) if c.is_ascii_digit() => self.go(6),
                    _ => false,
                }
            }
            7 => {
                self.get_char();
                match self.current {
                    Some(c) if c.is_ascii_digit() => self.go(8),
                    Some('+' | '-') => self.go(8),
                    _ => false,
                }
            }
            9 => self.literal('r', 10),
            10 => self.literal('u', 11),
            11 => self.literal_end('e'),
            12 => self.literal('a', 13),
            13 => self.literal('l', 14),
            14 => self.literal('s', 15),
            15 => self.literal_end('e'),
            16 => self.literal('u', 17),
            17 => self.literal('l', 18),
            18 => self.literal_end('l'),
            19 | 23 => {
                let close = if state == 19 { '"' } else { '\'' };
                while self.get_char() {
                    match self.current {
                        Some(c) if c == close => {
                            self.unget_char();
                            return self.emit(state + 1);
                        }
                        Some('\\') => {
                            self.resume = state;
                            return self.go(21);
                        }
                        _ => {}
                    }
                }
                true
            }
            20 | 24 => {
                let close = if state == 20 { '"' } else { '\'' };
                self.get_char();
                if self.current == Some(close) {
                    self.current = Some('"');
                    return self.emit(1);
                }
                false
            }
            21 => {
                self.get_char();
                match self.current {
                    Some('u') => self.go(22),
                    Some('"' | '\'' | '/' | '\\' | 'b' | 'f' | 'n' | 'r' | 't') => {
                        self.go(self.resume)
                    }
                    _ => false,
                }
            }
            22 => {
                let mut counter = 0;
                while self.get_char() {
                    match self.current {
                        Some(c) if c.is_ascii_hexdigit() => {
                            counter += 1;
                            if counter == 4 {
                                return self.go(self.resume);
                            }
                        }
                        _ => return false,
                    }
                }
                true
            }
            25 => {
                self.get_char();
                match self.current {
                    Some('*') => self.go(27),
                    Some('/') => self.go(26),
                    _ => false,
                }
            }
            26 => {
                while self.get_char() {
                    if self.current == Some('\n') {
                        return self.go(1);
                    }
                }
                true
            }
            27 => {
                while self.get_char() {
                    if self.current == Some('*') {
                        return self.go(28);
                    }
                }
                true
            }
            28 => {
                while self.get_char() {
                    match self.current {
                        Some('*') => continue,
                        Some('/') => return self.go(1),
                        _ => return self.go(27),
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn literal(&mut self, want: char, next: u8) -> bool {
        self.get_char();
        self.current == Some(want) && self.go(next)
    }

    fn literal_end(&mut self, want: char) -> bool {
        self.get_char();
        self.current == Some(want) && self.emit(1)
    }

    /// `Lexer.NextToken`. `Ok(None)` is the end of input, which drops a token
    /// that was still open.
    fn next_token(&mut self) -> Result<Option<Token>, Thrown> {
        self.ret = false;
        loop {
            let state = self.state;
            if !self.step(state) {
                return Err(Thrown);
            }
            if self.end_of_input {
                return Ok(None);
            }
            if self.ret {
                // `fsm_return_table`; `Char` is the character itself.
                let token = match state {
                    1 | 20 | 24 => self.current.map(Token::Char).ok_or(Thrown)?,
                    // `ProcessNumber`: `long.TryParse` first, then
                    // `ulong.TryParse`; a negative number past `long` fails
                    // both and becomes `Int` 0.
                    3 | 4 | 6 | 8 => Token::Number {
                        unsigned: self.digits.is_some_and(|v| v > i64::MAX.unsigned_abs()),
                    },
                    11 => Token::True,
                    15 => Token::False,
                    18 => Token::Null,
                    19 | 23 => Token::CharSeq,
                    _ => return Err(Thrown),
                };
                self.state = self.next;
                return Ok(Some(token));
            }
            self.state = self.next;
        }
    }
}

/// `ParserToken` terminals and rules, and the characters the table uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sym {
    Quote,
    Comma,
    Colon,
    OpenArray,
    CloseArray,
    OpenObject,
    CloseObject,
    Number,
    True,
    False,
    Null,
    CharSeq,
    Text,
    Object,
    ObjectPrime,
    Pair,
    PairRest,
    Array,
    ArrayPrime,
    Value,
    ValueRest,
    String,
    End,
}

fn terminal(token: Token) -> Result<Sym, Thrown> {
    Ok(match token {
        Token::Char('"') => Sym::Quote,
        Token::Char(',') => Sym::Comma,
        Token::Char(':') => Sym::Colon,
        Token::Char('[') => Sym::OpenArray,
        Token::Char(']') => Sym::CloseArray,
        Token::Char('{') => Sym::OpenObject,
        Token::Char('}') => Sym::CloseObject,
        Token::Char(_) => return Err(Thrown),
        Token::Number { .. } => Sym::Number,
        Token::True => Sym::True,
        Token::False => Sym::False,
        Token::Null => Sym::Null,
        Token::CharSeq => Sym::CharSeq,
    })
}

/// `JsonReader.PopulateParseTable`. `Some(&[])` is `Epsilon`; `None` is the
/// missing entry that throws.
fn expand(row: Sym, input: Sym) -> Option<&'static [Sym]> {
    use Sym::*;
    const VALUE_LIST: &[Sym] = &[Value, ValueRest, CloseArray];
    Some(match (row, input) {
        (Array, OpenArray) => &[OpenArray, ArrayPrime],
        (ArrayPrime, Quote | OpenArray | OpenObject | Number | True | False | Null) => VALUE_LIST,
        (ArrayPrime, CloseArray) => &[CloseArray],
        (Object, OpenObject) => &[OpenObject, ObjectPrime],
        (ObjectPrime, Quote) => &[Pair, PairRest, CloseObject],
        (ObjectPrime, CloseObject) => &[CloseObject],
        (Pair, Quote) => &[String, Colon, Value],
        (PairRest, Comma) => &[Comma, Pair, PairRest],
        (PairRest, CloseObject) => &[],
        (String, Quote) => &[Quote, CharSeq, Quote],
        (Text, OpenArray) => &[Array],
        (Text, OpenObject) => &[Object],
        (Value, Quote) => &[String],
        (Value, OpenArray) => &[Array],
        (Value, OpenObject) => &[Object],
        (Value, Number) => &[Number],
        (Value, True) => &[True],
        (Value, False) => &[False],
        (Value, Null) => &[Null],
        (ValueRest, Comma) => &[Comma, Value, ValueRest],
        (ValueRest, CloseArray) => &[],
        _ => return None,
    })
}

/// `JsonMapper.ToObject(JsonReader)` reduced to the shape of the top-level
/// value. The automaton is iterative, so nesting costs stack entries, not
/// native stack; the body bound limits both.
fn top_level(body: &[u8]) -> Result<Top, Thrown> {
    let mut lexer = Lexer::new(decode(body));
    let Some(first) = lexer.next_token()? else {
        return Ok(Top::Nothing);
    };
    let mut input = terminal(first)?;
    let mut unsigned = matches!(first, Token::Number { unsigned: true });
    let top = match input {
        Sym::OpenArray => Top::Array,
        Sym::OpenObject => Top::Object,
        _ => return Err(Thrown),
    };
    let mut stack = vec![Sym::End, Sym::Text];
    let mut parser_return = false;
    let mut in_string = false;
    // The value the current `Read` returns is a `ulong` number.
    let mut cast_fails = false;
    loop {
        if parser_return {
            // `JsonMapper.ReadValue` takes every value `Read` returns and
            // unboxes a `Long` token with `(long)reader.Value`.
            if cast_fails {
                return Ok(Top::UnsignedCast);
            }
            if stack.last() == Some(&Sym::End) {
                return Ok(top);
            }
            // The next `Read` call starts here.
            parser_return = false;
            in_string = false;
        }
        let symbol = stack.pop().ok_or(Thrown)?;
        // `ProcessSymbol`, for the flags that end a `Read`.
        match symbol {
            Sym::Number => {
                // `ProcessNumber(lexer.StringValue)`: the symbol is popped
                // only when the input is that number.
                cast_fails = unsigned;
                parser_return = true;
            }
            Sym::OpenArray
            | Sym::CloseArray
            | Sym::OpenObject
            | Sym::CloseObject
            | Sym::True
            | Sym::False
            | Sym::Null => parser_return = true,
            Sym::Quote => {
                if in_string {
                    in_string = false;
                    parser_return = true;
                } else {
                    in_string = true;
                }
            }
            _ => {}
        }
        if symbol == input {
            match lexer.next_token()? {
                Some(token) => {
                    input = terminal(token)?;
                    unsigned = matches!(token, Token::Number { unsigned: true });
                    continue;
                }
                None => {
                    if stack.last() != Some(&Sym::End) {
                        // "Input doesn't evaluate to proper JSON text"
                        return Err(Thrown);
                    }
                    // A value is never followed directly by `End`, but C#
                    // would still return it to `ReadValue`.
                    if cast_fails {
                        return Ok(Top::UnsignedCast);
                    }
                    return Ok(top);
                }
            }
        }
        let entry = expand(symbol, input).ok_or(Thrown)?;
        stack.extend(entry.iter().rev());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deep_nesting_is_iterative() {
        let mut body = vec![b'['; 200_000];
        body.extend(std::iter::repeat_n(b']', 200_000));
        assert_eq!(status(&body), StatusCode::INTERNAL_SERVER_ERROR);
        body.pop();
        assert_eq!(status(&body), StatusCode::OK);
    }

    /// The fixture's `unsigned` cases are the C# evidence; these pin the
    /// boundaries the lexer's digit count decides.
    #[test]
    fn only_numbers_past_long_fail_the_cast() {
        let at = |n: &str| status(format!("{{\"a\":{n}}}").as_bytes());
        assert_eq!(at("9223372036854775807"), StatusCode::OK);
        assert_eq!(at("9223372036854775808"), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            at("18446744073709551615"),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(at("18446744073709551616"), StatusCode::OK);
        assert_eq!(at("-9223372036854775809"), StatusCode::OK);
        assert_eq!(at("9223372036854775808.0"), StatusCode::OK);
        assert_eq!(at("9223372036854775808e0"), StatusCode::OK);
        assert_eq!(
            at("[[9223372036854775808]]"),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }
}
