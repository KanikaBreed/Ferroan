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
// Written for Ferroan from the C# sources
//   OpenMetaverse/ProtocolManager.cs (LoadMapFile: the template grammar)
//   OpenMetaverse/_Packets_.cs (block order, Single/Multiple/Variable layout,
//     ValidIDs and NeedValidateIDs)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// This file is a clean rewrite for the MIT relicense (Q406) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Generates `$OUT_DIR/messages.rs` from `message_template.msg`.
//!
//! For every template message the output holds a module of block structs, a
//! message struct, its [`Msg`] implementation and one row of the dispatch
//! table that `lib.rs` uses for the by-number functions. Blocks and fields
//! keep template order, as `_Packets_.cs` writes them.

use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;

type BuildResult<T> = Result<T, Box<dyn Error>>;

const TEMPLATE: &str = "message_template.msg";

/// Blocks the pinned Second Life viewer template appends to a libopenmetaverse
/// layout (docs/PROTOCOL.md, "Appended viewer blocks"). They end the message,
/// in this order, and may be absent on the wire.
const APPENDED: &[(&str, &[&str])] = &[
    ("AlertMessage", &["AgentInfo"]),
    ("AvatarAppearance", &["AttachmentBlock"]),
    ("ChildAgentUpdate", &["AgentInventoryHost"]),
    ("ImprovedInstantMessage", &["EstateBlock", "MetaData"]),
    ("InviteGroupResponse", &["GroupData"]),
    ("RegionInfo", &["RegionInfo5", "CombatSettings"]),
    ("SimStatus", &["SimFlags"]),
    ("TransferInventory", &["ValidationBlock"]),
];

/// Appended blocks that a default message still writes. Tranquillity's
/// `LLClientView.SendInstantMessage` always writes `EstateID = 0`.
const WRITTEN_BY_DEFAULT: &[(&str, &str)] = &[("ImprovedInstantMessage", "EstateBlock")];

/// Variable fields the capture scrub replaces, by exact template name.
const SCRUBBED_TEXT: &[&str] = &[
    "Name",
    "FromName",
    "FromAgentName",
    "FirstName",
    "LastName",
    "UserName",
    "NameValue",
    "ObjectOwner",
];

/// Variable fields the capture scrub replaces when the lower-cased name
/// contains one of these.
const SCRUBBED_TEXT_PARTS: &[&str] = &["password", "passwd", "secret", "token", "email"];

/// UUID fields that name an agent: an `...ID` (or `...Id`) name containing
/// one of these.
/// `SimOwner`, `PreyAgent`, `AgentRelated` and `OwnerRole` do not end in
/// `ID` and stay.
const AGENT_UUID_PARTS: &[&str] = &["Agent", "User", "Owner", "Creator", "Abuser", "Reporter"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    U8,
    U16,
    U32,
    U64,
    S8,
    S16,
    S32,
    F32,
    F64,
    Uuid,
    Bool,
    Vector3,
    Vector3d,
    Vector4,
    Quaternion,
    IpAddr,
    IpPort,
    Variable1,
    Variable2,
    Fixed(usize),
}

impl Kind {
    fn parse(name: &str, size: Option<&str>) -> BuildResult<Kind> {
        let size = |what: &str| -> BuildResult<usize> {
            let text = size.ok_or_else(|| format!("{what} field without a size"))?;
            Ok(text.parse::<usize>()?)
        };
        Ok(match name {
            "U8" => Kind::U8,
            "U16" => Kind::U16,
            "U32" => Kind::U32,
            "U64" => Kind::U64,
            "S8" => Kind::S8,
            "S16" => Kind::S16,
            "S32" => Kind::S32,
            "F32" => Kind::F32,
            "F64" => Kind::F64,
            "LLUUID" => Kind::Uuid,
            "BOOL" => Kind::Bool,
            "LLVector3" => Kind::Vector3,
            "LLVector3d" => Kind::Vector3d,
            "LLVector4" => Kind::Vector4,
            "LLQuaternion" => Kind::Quaternion,
            "IPADDR" => Kind::IpAddr,
            "IPPORT" => Kind::IpPort,
            "Variable" => match size("Variable")? {
                1 => Kind::Variable1,
                2 => Kind::Variable2,
                other => return Err(format!("Variable size {other}").into()),
            },
            "Fixed" => Kind::Fixed(size("Fixed")?),
            other => return Err(format!("unknown field type {other}").into()),
        })
    }

    /// Bytes on the wire, or `None` for a length-prefixed field.
    fn width(self) -> Option<usize> {
        Some(match self {
            Kind::U8 | Kind::S8 | Kind::Bool => 1,
            Kind::U16 | Kind::S16 | Kind::IpPort => 2,
            Kind::U32 | Kind::S32 | Kind::F32 | Kind::IpAddr => 4,
            Kind::U64 | Kind::F64 => 8,
            Kind::Vector3 | Kind::Quaternion => 12,
            Kind::Uuid | Kind::Vector4 => 16,
            Kind::Vector3d => 24,
            Kind::Fixed(n) => n,
            Kind::Variable1 | Kind::Variable2 => return None,
        })
    }

    fn rust_type(self) -> &'static str {
        match self {
            Kind::U8 => "u8",
            Kind::U16 | Kind::IpPort => "u16",
            Kind::U32 => "u32",
            Kind::U64 => "u64",
            Kind::S8 => "i8",
            Kind::S16 => "i16",
            Kind::S32 => "i32",
            Kind::F32 => "f32",
            Kind::F64 => "f64",
            Kind::Uuid => "uuid::Uuid",
            Kind::Bool => "bool",
            Kind::Vector3 => "glam::Vec3",
            Kind::Vector3d => "glam::DVec3",
            Kind::Vector4 => "glam::Vec4",
            Kind::Quaternion => "glam::Quat",
            Kind::IpAddr => "[u8; 4]",
            Kind::Variable1 | Kind::Variable2 | Kind::Fixed(_) => "Vec<u8>",
        }
    }

    /// The `Reader` call that reads this field.
    fn read(self) -> String {
        match self {
            Kind::U8 => "r.u8()?".into(),
            Kind::U16 => "r.u16()?".into(),
            Kind::U32 => "r.u32()?".into(),
            Kind::U64 => "r.u64()?".into(),
            Kind::S8 => "r.i8()?".into(),
            Kind::S16 => "r.i16()?".into(),
            Kind::S32 => "r.i32()?".into(),
            Kind::F32 => "r.f32()?".into(),
            Kind::F64 => "r.f64()?".into(),
            Kind::Uuid => "r.uuid()?".into(),
            Kind::Bool => "r.bool()?".into(),
            Kind::Vector3 => "r.vec3()?".into(),
            Kind::Vector3d => "r.dvec3()?".into(),
            Kind::Vector4 => "r.vec4()?".into(),
            Kind::Quaternion => "r.quat()?".into(),
            Kind::IpAddr => "r.ipaddr()?".into(),
            Kind::IpPort => "r.ipport()?".into(),
            Kind::Variable1 => "r.var1()?".into(),
            Kind::Variable2 => "r.var2()?".into(),
            Kind::Fixed(n) => format!("r.fixed({n})?"),
        }
    }

    /// The `Writer` call that writes `value`.
    fn write(self, value: &str) -> String {
        match self {
            Kind::U8 => format!("w.u8({value})"),
            Kind::U16 => format!("w.u16({value})"),
            Kind::U32 => format!("w.u32({value})"),
            Kind::U64 => format!("w.u64({value})"),
            Kind::S8 => format!("w.i8({value})"),
            Kind::S16 => format!("w.i16({value})"),
            Kind::S32 => format!("w.i32({value})"),
            Kind::F32 => format!("w.f32({value})"),
            Kind::F64 => format!("w.f64({value})"),
            Kind::Uuid => format!("w.uuid({value})"),
            Kind::Bool => format!("w.bool({value})"),
            Kind::Vector3 => format!("w.vec3({value})"),
            Kind::Vector3d => format!("w.dvec3({value})"),
            Kind::Vector4 => format!("w.vec4({value})"),
            Kind::Quaternion => format!("w.quat({value})"),
            Kind::IpAddr => format!("w.ipaddr({value})"),
            Kind::IpPort => format!("w.ipport({value})"),
            Kind::Variable1 => format!("w.var1(&{value})"),
            Kind::Variable2 => format!("w.var2(&{value})"),
            Kind::Fixed(n) => format!("w.fixed(&{value}, {n})"),
        }
    }
}

struct Field {
    name: String,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Count {
    Single,
    Multiple(usize),
    Variable,
}

struct Block {
    name: String,
    count: Count,
    fields: Vec<Field>,
}

impl Block {
    /// Bytes one copy of the block takes, when no field is length-prefixed.
    fn width(&self) -> Option<usize> {
        self.fields.iter().map(|f| f.kind.width()).sum()
    }
}

struct Message {
    name: String,
    /// `crate::MsgId` expression, also usable as a match pattern.
    id: String,
    trusted: bool,
    zerocoded: bool,
    deprecated: bool,
    blocks: Vec<Block>,
    /// Blocks appended from the viewer template (always the last ones).
    appended: usize,
    /// Length of the block suffix that may be absent: Variable blocks and
    /// appended blocks, counted back from the end.
    optional: usize,
    /// `omitted_trailing_blocks` of the default message.
    default_omitted: usize,
}

fn main() -> BuildResult<()> {
    println!("cargo:rerun-if-changed={TEMPLATE}");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let text = std::fs::read_to_string(manifest.join(TEMPLATE))?;
    let messages = parse(&text)?;
    let code = generate(&messages)?;
    let out = PathBuf::from(std::env::var("OUT_DIR")?).join("messages.rs");
    std::fs::write(out, code)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Template reading
// ---------------------------------------------------------------------------

/// Words and braces, with `//` comments removed. `LoadMapFile` reads the
/// template line by line; the layout is the same once braces are tokens.
fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or_default();
        let mut word = String::new();
        for ch in code.chars() {
            if ch == '{' || ch == '}' || ch.is_whitespace() {
                if !word.is_empty() {
                    tokens.push(std::mem::take(&mut word));
                }
                if !ch.is_whitespace() {
                    tokens.push(ch.to_string());
                }
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            tokens.push(word);
        }
    }
    tokens
}

struct Tokens {
    items: Vec<String>,
    at: usize,
}

impl Tokens {
    fn peek(&self) -> Option<&str> {
        self.items.get(self.at).map(String::as_str)
    }

    fn next(&mut self) -> BuildResult<String> {
        let token = self
            .items
            .get(self.at)
            .cloned()
            .ok_or("template ends inside a message")?;
        self.at += 1;
        Ok(token)
    }

    fn expect(&mut self, want: &str) -> BuildResult<()> {
        let got = self.next()?;
        if got == want {
            Ok(())
        } else {
            Err(format!("template: expected `{want}`, found `{got}`").into())
        }
    }
}

fn parse(text: &str) -> BuildResult<Vec<Message>> {
    let mut tokens = Tokens {
        items: tokenize(text),
        at: 0,
    };
    if tokens.peek() == Some("version") {
        tokens.next()?;
        tokens.next()?;
    }
    let mut messages = Vec::new();
    while tokens.peek().is_some() {
        messages.push(parse_message(&mut tokens)?);
    }
    check_appended(&mut messages)?;
    Ok(messages)
}

fn parse_message(tokens: &mut Tokens) -> BuildResult<Message> {
    tokens.expect("{")?;
    let name = tokens.next()?;
    let frequency = tokens.next()?;
    let number = tokens.next()?;
    let id = match frequency.as_str() {
        "High" => format!("crate::MsgId::High({})", number.parse::<u8>()?),
        "Medium" => format!("crate::MsgId::Medium({})", number.parse::<u8>()?),
        "Low" => format!("crate::MsgId::Low({})", number.parse::<u16>()?),
        // `LoadMapFile` keeps the low 16 bits of a fixed number and files it
        // with the Low messages; the wire bytes are the same.
        "Fixed" => {
            let hex = number.trim_start_matches("0x").trim_start_matches("0X");
            let full = u32::from_str_radix(hex, 16)?;
            if full >> 16 != 0xFFFF {
                return Err(format!("{name}: fixed number {number} is not 0xFFFFxxxx").into());
            }
            format!("crate::MsgId::Low({})", full & 0xFFFF)
        }
        other => return Err(format!("{name}: unknown frequency {other}").into()),
    };
    let trusted = match tokens.next()?.as_str() {
        "Trusted" => true,
        "NotTrusted" => false,
        other => return Err(format!("{name}: unknown trust {other}").into()),
    };
    let zerocoded = match tokens.next()?.as_str() {
        "Zerocoded" => true,
        "Unencoded" => false,
        other => return Err(format!("{name}: unknown encoding {other}").into()),
    };
    let mut deprecated = false;
    while let Some(flag) = tokens.peek() {
        if flag == "{" || flag == "}" {
            break;
        }
        match flag {
            "Deprecated" => deprecated = true,
            "UDPDeprecated" | "UDPBlackListed" => {}
            other => return Err(format!("{name}: unknown flag {other}").into()),
        }
        tokens.next()?;
    }
    let mut blocks = Vec::new();
    while tokens.peek() == Some("{") {
        blocks.push(parse_block(tokens, &name)?);
    }
    tokens.expect("}")?;
    Ok(Message {
        name,
        id,
        trusted,
        zerocoded,
        deprecated,
        blocks,
        appended: 0,
        optional: 0,
        default_omitted: 0,
    })
}

fn parse_block(tokens: &mut Tokens, message: &str) -> BuildResult<Block> {
    tokens.expect("{")?;
    let name = tokens.next()?;
    let count = match tokens.next()?.as_str() {
        "Single" => Count::Single,
        "Variable" => Count::Variable,
        "Multiple" => Count::Multiple(tokens.next()?.parse::<usize>()?),
        other => return Err(format!("{message}.{name}: unknown block kind {other}").into()),
    };
    let mut fields = Vec::new();
    while tokens.peek() == Some("{") {
        tokens.expect("{")?;
        let field = tokens.next()?;
        let kind = tokens.next()?;
        let size = if tokens.peek() == Some("}") {
            None
        } else {
            Some(tokens.next()?)
        };
        tokens.expect("}")?;
        fields.push(Field {
            kind: Kind::parse(&kind, size.as_deref())
                .map_err(|e| format!("{message}.{name}.{field}: {e}"))?,
            name: field,
        });
    }
    tokens.expect("}")?;
    Ok(Block {
        name,
        count,
        fields,
    })
}

/// Mark the appended blocks, check they end their message, and work out
/// the optional suffix of every message.
fn check_appended(messages: &mut [Message]) -> BuildResult<()> {
    for (name, blocks) in APPENDED {
        let message = messages
            .iter_mut()
            .find(|m| m.name == *name)
            .ok_or_else(|| format!("appended message {name} is not in the template"))?;
        let start = message
            .blocks
            .len()
            .checked_sub(blocks.len())
            .ok_or_else(|| format!("{name} is shorter than its appended blocks"))?;
        for (block, want) in message.blocks[start..].iter().zip(blocks.iter()) {
            if block.name != *want {
                return Err(format!(
                    "{name}: expected appended block {want}, found {}",
                    block.name
                )
                .into());
            }
            // A partly present appended Single is treated as absent, which
            // needs a fixed width to decide.
            if block.count != Count::Variable && block.width().is_none() {
                return Err(
                    format!("{name}.{want}: an appended Single needs a fixed width").into(),
                );
            }
        }
        message.appended = blocks.len();
    }
    for message in messages.iter_mut() {
        let first_appended = message.blocks.len() - message.appended;
        message.optional = message
            .blocks
            .iter()
            .enumerate()
            .rev()
            .take_while(|(i, b)| *i >= first_appended || b.count == Count::Variable)
            .count();
        message.default_omitted = message.blocks[first_appended..]
            .iter()
            .filter(|b| {
                !WRITTEN_BY_DEFAULT
                    .iter()
                    .any(|(m, kept)| *m == message.name && *kept == b.name)
            })
            .count();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Names
// ---------------------------------------------------------------------------

/// `UUIDNameReply` -> `uuid_name_reply`, `PingID` -> `ping_id`.
fn snake(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            if let Some(&prev) = i.checked_sub(1).and_then(|p| chars.get(p)) {
                let next_lower = chars.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
                if prev.is_ascii_lowercase()
                    || prev.is_ascii_digit()
                    || (prev.is_ascii_uppercase() && next_lower)
                {
                    out.push('_');
                }
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Strict and reserved Rust keywords.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// A field or member name: snake case, with a trailing `_` on a keyword.
fn member(name: &str) -> String {
    let snake = snake(name);
    if KEYWORDS.contains(&snake.as_str()) {
        snake + "_"
    } else {
        snake
    }
}

// ---------------------------------------------------------------------------
// Code
// ---------------------------------------------------------------------------

fn generate(messages: &[Message]) -> BuildResult<String> {
    let mut s = String::with_capacity(4 << 20);
    writeln!(s, "// Generated by build.rs from {TEMPLATE}. Do not edit.")?;
    for message in messages {
        message_code(&mut s, message)?;
    }
    dispatch_code(&mut s, messages)?;
    Ok(s)
}

fn message_code(s: &mut String, m: &Message) -> BuildResult<()> {
    let module = snake(&m.name);
    let name = &m.name;

    writeln!(s, "pub mod {module} {{")?;
    for block in &m.blocks {
        block_code(s, block)?;
    }
    writeln!(s, "}}")?;

    // The message struct.
    let frequency = m.id.trim_start_matches("crate::MsgId::");
    writeln!(
        s,
        "/// `{name}`: {frequency}, {}, {}.",
        if m.trusted { "Trusted" } else { "NotTrusted" },
        if m.zerocoded {
            "Zerocoded"
        } else {
            "Unencoded"
        }
    )?;
    writeln!(s, "#[derive(Debug, Clone, PartialEq)]")?;
    writeln!(s, "pub struct {name} {{")?;
    for block in &m.blocks {
        let ty = match block.count {
            Count::Single => format!("{module}::{}", block.name),
            Count::Multiple(_) | Count::Variable => format!("Vec<{module}::{}>", block.name),
        };
        writeln!(s, "    pub {}: {ty},", member(&block.name))?;
    }
    if m.optional > 0 {
        writeln!(
            s,
            "    /// How many of the last {} blocks were absent from the body. A larger value counts as {}; required blocks are always written.",
            m.optional, m.optional
        )?;
        writeln!(
            s,
            "    /// Zero writes every block, an empty Variable block as a zero count. Decoding sets it, so an absent count and a zero count re-encode differently."
        )?;
        writeln!(s, "    pub omitted_trailing_blocks: usize,")?;
    }
    writeln!(s, "}}")?;

    // Default.
    writeln!(s, "impl Default for {name} {{")?;
    writeln!(s, "    fn default() -> Self {{")?;
    writeln!(s, "        Self {{")?;
    for block in &m.blocks {
        let value = match block.count {
            Count::Single => "Default::default()".to_string(),
            // An empty Multiple block is written as its template count of
            // default blocks.
            Count::Multiple(_) | Count::Variable => "Vec::new()".to_string(),
        };
        writeln!(s, "            {}: {value},", member(&block.name))?;
    }
    if m.optional > 0 {
        writeln!(
            s,
            "            omitted_trailing_blocks: {},",
            m.default_omitted
        )?;
    }
    writeln!(s, "        }}\n    }}\n}}")?;

    // Msg.
    writeln!(s, "impl crate::Msg for {name} {{")?;
    writeln!(s, "    const NAME: &'static str = \"{name}\";")?;
    writeln!(s, "    const ID: crate::MsgId = {};", m.id)?;
    writeln!(s, "    const ZEROCODED: bool = {};", m.zerocoded)?;
    writeln!(s, "    const TRUSTED: bool = {};", m.trusted)?;
    encode_body_code(s, m)?;
    decode_body_code(s, m)?;
    writeln!(s, "}}")?;

    // Scrub and the crate-private template facts.
    writeln!(s, "impl {name} {{")?;
    writeln!(
        s,
        "    /// Replace identities in place (see `scrub_datagram`)."
    )?;
    writeln!(s, "    pub fn scrub(&mut self) {{")?;
    for block in &m.blocks {
        let field = member(&block.name);
        match block.count {
            Count::Single => writeln!(s, "        self.{field}.scrub();")?,
            Count::Multiple(_) | Count::Variable => {
                writeln!(
                    s,
                    "        for block in &mut self.{field} {{ block.scrub(); }}"
                )?;
            }
        }
    }
    writeln!(s, "    }}\n}}")?;
    writeln!(s, "impl crate::Template for {name} {{")?;
    writeln!(s, "    const DEPRECATED: bool = {};", m.deprecated)?;
    match id_offsets(m) {
        Some((agent, session)) => writeln!(
            s,
            "    const ID_CHECK: Option<crate::IdCheck> = Some(crate::IdCheck {{ agent: {agent}, session: {session} }});"
        )?,
        None => writeln!(s, "    const ID_CHECK: Option<crate::IdCheck> = None;")?,
    }
    writeln!(s, "    fn redact(&mut self) {{ self.scrub(); }}")?;
    writeln!(s, "}}")?;
    Ok(())
}

fn block_code(s: &mut String, block: &Block) -> BuildResult<()> {
    let name = &block.name;
    writeln!(s, "    #[derive(Debug, Clone, Default, PartialEq)]")?;
    writeln!(s, "    pub struct {name} {{")?;
    for field in &block.fields {
        writeln!(
            s,
            "        pub {}: {},",
            member(&field.name),
            field.kind.rust_type()
        )?;
    }
    writeln!(s, "    }}")?;
    writeln!(s, "    impl {name} {{")?;

    writeln!(s, "        #[inline]")?;
    writeln!(s, "        pub fn encode(&self, w: &mut crate::Writer) {{")?;
    for field in &block.fields {
        let value = format!("self.{}", member(&field.name));
        writeln!(s, "            {};", field.kind.write(&value))?;
    }
    writeln!(s, "        }}")?;

    writeln!(s, "        #[inline]")?;
    writeln!(
        s,
        "        pub fn decode(r: &mut crate::Reader) -> Result<Self, crate::DecodeError> {{"
    )?;
    writeln!(s, "            Ok(Self {{")?;
    for field in &block.fields {
        writeln!(
            s,
            "                {}: {},",
            member(&field.name),
            field.kind.read()
        )?;
    }
    writeln!(s, "            }})")?;
    writeln!(s, "        }}")?;

    writeln!(s, "        #[inline]")?;
    writeln!(s, "        pub fn scrub(&mut self) {{")?;
    for field in &block.fields {
        if let Some(line) = scrub_line(block, field) {
            writeln!(s, "            {line}")?;
        }
    }
    writeln!(s, "        }}")?;
    writeln!(s, "    }}")?;
    Ok(())
}

/// The capture scrub for one field, as `docs/PROTOCOL.md` "Redaction" lists it.
fn scrub_line(block: &Block, field: &Field) -> Option<String> {
    let target = format!("self.{}", member(&field.name));
    let name = field.name.as_str();
    match field.kind {
        Kind::Uuid => {
            if name.contains("Session") {
                Some(format!("{target} = crate::SCRUB_SESSION;"))
            } else if (name.to_ascii_lowercase().ends_with("id")
                && AGENT_UUID_PARTS.iter().any(|part| name.contains(part)))
                || (block.name == "CircuitCode" && name == "ID")
            {
                Some(format!("{target} = crate::SCRUB_AGENT;"))
            } else {
                None
            }
        }
        Kind::U32
            if name.ends_with("CircuitCode") || (block.name == "CircuitCode" && name == "Code") =>
        {
            Some(format!("{target} = 1;"))
        }
        Kind::IpAddr => Some(format!("{target} = crate::SCRUB_IPADDR;")),
        Kind::Variable1 | Kind::Variable2 => {
            let lower = name.to_ascii_lowercase();
            if SCRUBBED_TEXT.contains(&name)
                || SCRUBBED_TEXT_PARTS.iter().any(|p| lower.contains(p))
            {
                Some(format!("{target} = crate::SCRUB_TEXT.to_vec();"))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Byte offsets of `AgentData.AgentID` and `AgentData.SessionID` in the body.
///
/// C# `ValidIDs` compares those two fields. Every template message that has
/// both puts `AgentData` first as a Single block, so the offsets are fixed.
fn id_offsets(m: &Message) -> Option<(usize, usize)> {
    let mut offset = 0;
    for block in &m.blocks {
        if block.name == "AgentData" && block.count == Count::Single {
            let mut agent = None;
            let mut session = None;
            let mut at = offset;
            for field in &block.fields {
                match field.name.as_str() {
                    "AgentID" if field.kind == Kind::Uuid => agent = Some(at),
                    "SessionID" if field.kind == Kind::Uuid => session = Some(at),
                    _ => {}
                }
                if let (Some(agent), Some(session)) = (agent, session) {
                    return Some((agent, session));
                }
                // Fields after both ids may be variable; fields before may not.
                at += field.kind.width()?;
            }
            return None;
        }
        // Blocks before AgentData must have a fixed width for a fixed offset.
        offset += match block.count {
            Count::Single => block.width()?,
            Count::Multiple(n) => block.width()? * n,
            Count::Variable => return None,
        };
    }
    None
}

fn encode_body_code(s: &mut String, m: &Message) -> BuildResult<()> {
    let module = snake(&m.name);
    writeln!(s, "    fn encode_body(&self, w: &mut crate::Writer) {{")?;
    let first_optional = m.blocks.len() - m.optional;
    if m.optional > 0 {
        // Walk back from the end, dropping empty blocks while the caller
        // asked for omissions. A block with data stops the walk.
        writeln!(
            s,
            "        let mut omit = self.omitted_trailing_blocks.min({});",
            m.optional
        )?;
        writeln!(s, "        let mut end = {};", m.blocks.len())?;
        for (index, block) in m.blocks.iter().enumerate().skip(first_optional).rev() {
            let field = member(&block.name);
            let empty = match block.count {
                Count::Single => format!("self.{field} == {module}::{}::default()", block.name),
                Count::Multiple(_) | Count::Variable => format!("self.{field}.is_empty()"),
            };
            let after = index + 1;
            writeln!(
                s,
                "        if omit > 0 && end == {after} && {empty} {{ omit -= 1; end -= 1; }}"
            )?;
        }
        writeln!(s, "        let _ = omit;")?;
    }
    for (index, block) in m.blocks.iter().enumerate() {
        let field = member(&block.name);

        let body = match block.count {
            Count::Single => format!("self.{field}.encode(w);"),
            Count::Multiple(n) => format!(
                "for i in 0..{n} {{ match self.{field}.get(i) {{ Some(b) => b.encode(w), None => {module}::{}::default().encode(w) }} }}",
                block.name
            ),
            Count::Variable => format!(
                "let count = self.{field}.len().min(255); w.u8(count as u8); for b in &self.{field}[..count] {{ b.encode(w); }}"
            ),
        };
        if index >= first_optional {
            writeln!(s, "        if end > {index} {{ {body} }}")?;
        } else {
            writeln!(s, "        {body}")?;
        }
    }
    writeln!(s, "    }}")?;
    Ok(())
}

fn decode_body_code(s: &mut String, m: &Message) -> BuildResult<()> {
    let module = snake(&m.name);
    writeln!(
        s,
        "    fn decode_body(r: &mut crate::Reader) -> Result<Self, crate::DecodeError> {{"
    )?;
    let first_optional = m.blocks.len() - m.optional;
    if m.optional > 0 {
        writeln!(s, "        let mut omitted = 0usize;")?;
    }
    for (index, block) in m.blocks.iter().enumerate() {
        let field = member(&block.name);
        let ty = format!("{module}::{}", block.name);
        if index < first_optional {
            let value = match block.count {
                Count::Single => format!("{ty}::decode(r)?"),
                Count::Multiple(n) => format!(
                    "{{ let mut v = Vec::with_capacity({n}); for _ in 0..{n} {{ v.push({ty}::decode(r)?); }} v }}"
                ),
                Count::Variable => format!(
                    "{{ let n = r.block_count()?; let mut v = Vec::with_capacity(n); for _ in 0..n {{ v.push({ty}::decode(r)?); }} v }}"
                ),
            };
            writeln!(s, "        let {field} = {value};")?;
            continue;
        }
        // Optional suffix: once one block is absent, the rest are too.
        let absent = m.blocks.len() - index;
        let (present, value, default) = match block.count {
            Count::Single => {
                let width = block.width().unwrap_or(usize::MAX);
                (
                    format!("r.remaining() >= {width}"),
                    format!("{ty}::decode(r)?"),
                    "Default::default()".to_string(),
                )
            }
            Count::Multiple(n) => {
                let width = block.width().map_or(usize::MAX, |w| w * n);
                (
                    format!("r.remaining() >= {width}"),
                    format!(
                        "{{ let mut v = Vec::with_capacity({n}); for _ in 0..{n} {{ v.push({ty}::decode(r)?); }} v }}"
                    ),
                    "Vec::new()".to_string(),
                )
            }
            Count::Variable => (
                "r.remaining() > 0".to_string(),
                format!(
                    "{{ let n = usize::from(r.u8()?); let mut v = Vec::with_capacity(n); for _ in 0..n {{ v.push({ty}::decode(r)?); }} v }}"
                ),
                "Vec::new()".to_string(),
            ),
        };
        writeln!(
            s,
            "        let {field} = if omitted == 0 && {present} {{ {value} }} else {{ if omitted == 0 {{ omitted = {absent}; }} {default} }};"
        )?;
    }
    writeln!(s, "        Ok(Self {{")?;
    for block in &m.blocks {
        writeln!(s, "            {},", member(&block.name))?;
    }
    if m.optional > 0 {
        writeln!(s, "            omitted_trailing_blocks: omitted,")?;
    }
    writeln!(s, "        }})")?;
    writeln!(s, "    }}")?;
    Ok(())
}

/// One match arm per message for `crate::Visit`.
fn dispatch_code(s: &mut String, messages: &[Message]) -> BuildResult<()> {
    writeln!(
        s,
        "/// Run `visit` with the message type that `id` names, or return `None`."
    )?;
    writeln!(
        s,
        "pub(crate) fn dispatch<V: crate::Visit>(id: crate::MsgId, visit: V) -> Option<V::Output> {{"
    )?;
    writeln!(s, "    match id {{")?;
    for m in messages {
        writeln!(s, "        {} => Some(visit.visit::<{}>()),", m.id, m.name)?;
    }
    writeln!(s, "        _ => None,")?;
    writeln!(s, "    }}\n}}")?;
    Ok(())
}
