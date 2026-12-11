// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Services.Interfaces/IGridService.cs (GridRegion 134, the
//     dictionary constructor 326–409, ToKeyValuePairs 411–439)
//   Source/OpenSim.Server.Handlers/Grid/GridServerPostHandler.cs
//     (SuccessResult 687, FailureResult 709–739)
//   Source/OpenSim.Framework/Util.cs (DocToBytes 791,
//     ConvertAccessLevelToMaturity 2689, EscapeForLike 4537,
//     WorldToRegionLoc 443, RegionToWorldLoc 450, UIntsToLong 398)
//   Source/OpenSim.Server.Base/ServerUtils.cs (BuildXmlResponse 417, through
//     crates/ferroan-http)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `GridRegion` row and the two reply documents `POST /grid` answers.
//!
//! The dictionary constructor (`IGridService.cs` 326–409) reads one key at a
//! time and keeps the pin's failure shapes: `uuid` (328–329) and `owner_uuid`
//! (396–397) go through the OpenMetaverse `UUID(string)` constructor, which
//! refuses the bodies `UUID.TryParse` refuses — braces, a URN, an empty
//! string, a body one character short — but reads nothing past the body, so a
//! tab, a NUL or a word after a valid uuid constructs where `UUID.TryParse`
//! answers false. The two texture keys (387–391) do use `UUID.TryParse` and
//! keep the previous value when it refuses. The numbers go through
//! `Convert.ToInt32`/`Convert.ToByte`, which throw on a non-integer and on an
//! out-of-range value while a null cell reads as zero.
//! A `Token` or `owner_uuid` cell that is null throws a `NullReferenceException`
//! from `.ToString()`. All of them fail the call the same way on the wire; the
//! reason only reaches a log.
//!
//! The `sizeY` else-branch at 342–345 assigns `RegionSizeX`, not `RegionSizeY`
//! (TB303): a registration without `sizeY` stores `sizeY` 0 and forces
//! `sizeX` to 256 whatever the request said. The wire result is kept.
//!
//! `ToKeyValuePairs` writes the sixteen keys in the pin's insertion order,
//! then the conditional `flags` after `regionName` and `viewerLocalAddress`
//! last; a null cell stays a null entry, which `BuildXmlResponse` skips and
//! the stored row keeps. `serverPort` has no endpoint when the request or row
//! carries no `serverPort` key, and reading `.Port` there throws, as the pin's
//! does.

use std::collections::BTreeMap;

use ferroan_http::{Field, FieldMap, build_xml_response};
use uuid::Uuid;

// The two texture keys read with `UUID.TryParse` and the two id keys with the
// constructor below, which is a different rule and not an alias of it.
use crate::agentprefs::model::parse_uuid;
use crate::dotnet::{ConvertError, convert_i32, convert_u8, parse_i32, parse_u32, parse_uuid_ctor};
use crate::regions::RegionData;

/// `Constants.RegionSize`, the size both else-branches assign.
pub const REGION_SIZE: i32 = 256;

/// `Util.DocToBytes` of `SuccessResult` (`GridServerPostHandler.cs` 687–707).
pub const SUCCESS_XML: &[u8] =
    b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Success</Result>\n</ServerResponse>";

/// `Util.DocToBytes` of a bare `FailureResult` (709–712). The pin appends a
/// `CreateTextNode(String.Empty)` child to `<Message>`, and the indented
/// `XmlTextWriter` `DocToBytes` uses writes that empty text node as a newline
/// and the element's own indent before the closing tag, so the element is
/// `<Message>\n  </Message>` and not an empty one. The recording in
/// `fixtures/grid/service.json` carries these exact bytes.
pub const FAILURE_XML: &[u8] = b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Failure</Result>\n  <Message>\n  </Message>\n</ServerResponse>";

/// One `GridRegion`, with the pin's field defaults and the constructor's
/// failure shapes. A field the dictionary constructor never reaches keeps its
/// C# initializer: `RegionSecret` and `Token` empty, `m_serverURI` null,
/// `m_externalHostName` null until the `serverIP` branch, and both sizes zero
/// until the `sizeX`/`sizeY` branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridRegion {
    pub region_id: Uuid,
    /// Set from the row's `ScopeID` column by [`GridRegion::from_row`]; the
    /// dictionary constructor never reads it.
    pub scope_id: Uuid,
    pub region_loc_x: i32,
    pub region_loc_y: i32,
    pub region_size_x: i32,
    pub region_size_y: i32,
    /// `null` only when a row's `regionName` cell is null; the constructor's
    /// default is the empty string.
    pub region_name: Option<String>,
    /// `RegionFlags?`: null until a present, non-null `flags` cell converts.
    pub region_flags: Option<i32>,
    /// `m_externalHostName`: null when the `serverIP` cell is null,
    /// `"127.0.0.1"` when the key is absent.
    pub external_host_name: Option<String>,
    /// `m_internalEndPoint.Port`: null when no `serverPort` key, which makes
    /// [`GridRegion::to_key_value_pairs`] fail as the pin's `.Port` does.
    pub internal_end_point_port: Option<i32>,
    pub http_port: u32,
    /// `m_serverURI`: null when no `serverURI` key; the setter appends `/`
    /// unless the value already ends with one, and a null cell stores empty.
    pub server_uri: Option<String>,
    pub terrain_image: Uuid,
    pub parcel_image: Uuid,
    pub access: u8,
    pub maturity: i32,
    /// `RegionSecret`: empty by default, null when the cell is null.
    pub region_secret: Option<String>,
    pub estate_owner: Uuid,
    /// `Token`: never null after construction; a null cell throws first.
    pub token: String,
    /// Set only from a present, non-empty `viewerLocalAddress` cell.
    pub viewer_local_address: Option<String>,
}

/// The dictionary constructor's refusals. The wire answer never names them:
/// `register` answers `Error communicating with grid service` and a read
/// answer is the bare failure document, because the pin's exception reaches
/// `ProcessRequest`'s catch there too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridRegionError {
    /// What the pin threw: `FormatException`, `OverflowException` or
    /// `NullReferenceException`, for the log and the recording.
    pub kind: &'static str,
    /// The key the constructor was reading.
    pub field: &'static str,
}

impl std::fmt::Display for GridRegionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the {} cell at {} is not readable ({})",
            self.kind, self.field, self.kind
        )
    }
}

impl std::error::Error for GridRegionError {}

impl GridRegion {
    /// The field defaults a fresh C# object carries (the field initializers,
    /// which run for the dictionary constructor too).
    fn blank() -> Self {
        Self {
            region_id: Uuid::nil(),
            scope_id: Uuid::nil(),
            region_loc_x: 0,
            region_loc_y: 0,
            region_size_x: 0,
            region_size_y: 0,
            region_name: Some(String::new()),
            region_flags: None,
            external_host_name: None,
            internal_end_point_port: None,
            http_port: 0,
            server_uri: None,
            terrain_image: Uuid::nil(),
            parcel_image: Uuid::nil(),
            access: 0,
            maturity: 0,
            region_secret: Some(String::new()),
            estate_owner: Uuid::nil(),
            token: String::new(),
            viewer_local_address: None,
        }
    }

    /// `GridRegion(Dictionary<string, object>)` (`IGridService.cs` 326–409).
    /// `cells` are the row's data cells in any order; a `None` value is a null
    /// cell and a missing key is an absent one, which the constructor tells
    /// apart exactly as `ContainsKey` does.
    pub fn from_cells(cells: &BTreeMap<String, Option<String>>) -> Result<Self, GridRegionError> {
        let mut region = Self::blank();
        // Every key below tells a null cell apart from an absent one, exactly
        // as `ContainsKey` plus the cast does: the two shapes reach different
        // branches, and a null cell reads as zero, null or empty depending on
        // the key.

        if let Some(cell) = cells.get("uuid") {
            region.region_id = uuid_constructor(cell.as_deref(), "uuid")?;
        }
        if let Some(cell) = cells.get("locX") {
            region.region_loc_x = convert_cell_to_i32(cell.as_deref(), "locX")?;
        }
        if let Some(cell) = cells.get("locY") {
            region.region_loc_y = convert_cell_to_i32(cell.as_deref(), "locY")?;
        }
        if let Some(cell) = cells.get("sizeX") {
            region.region_size_x = convert_cell_to_i32(cell.as_deref(), "sizeX")?;
        } else {
            region.region_size_x = REGION_SIZE;
        }
        if let Some(cell) = cells.get("sizeY") {
            region.region_size_y = convert_cell_to_i32(cell.as_deref(), "sizeY")?;
        } else {
            // IGridService.cs 342–345 assigns RegionSizeX in the else-branch
            // (TB303). The wire result is kept: sizeY stays zero and sizeX is
            // forced to the default whatever it parsed to.
            region.region_size_x = REGION_SIZE;
        }
        if let Some(cell) = cells.get("regionName") {
            region.region_name = cell.as_deref().map(str::to_owned);
        }
        if let Some(cell) = cells.get("access") {
            let access = convert_cell_to_byte(cell.as_deref(), "access")?;
            region.access = access;
            // The pin's `ConvertAccessLevelToMaturity` answers a `uint` of
            // 0, 1 or 2 into the `int` maturity field.
            region.maturity = convert_access_level_to_maturity(access) as i32;
        }
        if let Some(Some(cell)) = cells.get("flags") {
            region.region_flags = Some(convert_to_i32(cell, "flags")?);
        }
        match cells.get("serverIP") {
            // Absent keeps the default host; a null cell stores null.
            None => region.external_host_name = Some("127.0.0.1".to_owned()),
            Some(cell) => region.external_host_name = cell.as_deref().map(str::to_owned),
        }
        if let Some(cell) = cells.get("serverPort") {
            // Int32.TryParse: a null cell and a value that does not parse are
            // both zero, and the endpoint exists either way.
            region.internal_end_point_port = Some(cell.as_deref().map(try_parse_i32).unwrap_or(0));
        }
        if let Some(cell) = cells.get("serverHttpPort") {
            region.http_port = cell.as_deref().map(try_parse_u32).unwrap_or(0);
        }
        if let Some(cell) = cells.get("serverURI") {
            // The setter turns a null cell into the empty string.
            region.server_uri = Some(server_uri_setter(cell.as_deref()));
        }
        if let Some(Some(cell)) = cells.get("regionMapTexture") {
            // UUID.TryParse leaves the previous value when it refuses.
            if let Some(parsed) = parse_uuid(cell) {
                region.terrain_image = parsed;
            }
        }
        if let Some(Some(cell)) = cells.get("parcelMapTexture")
            && let Some(parsed) = parse_uuid(cell)
        {
            region.parcel_image = parsed;
        }
        if let Some(cell) = cells.get("regionSecret") {
            region.region_secret = cell.as_deref().map(str::to_owned);
        }
        if let Some(cell) = cells.get("owner_uuid") {
            // `new UUID(kvp["owner_uuid"].ToString())`: a null cell throws
            // NullReferenceException from ToString before the constructor.
            let text = cell
                .as_deref()
                .ok_or_else(|| null_reference("owner_uuid"))?;
            region.estate_owner = uuid_constructor(Some(text), "owner_uuid")?;
        }
        if let Some(cell) = cells.get("Token") {
            let text = cell.as_deref().ok_or_else(|| null_reference("Token"))?;
            region.token = text.to_owned();
        }
        if let Some(Some(cell)) = cells.get("viewerLocalAddress")
            && !cell.is_empty()
        {
            region.viewer_local_address = Some(cell.to_owned());
        }
        Ok(region)
    }

    /// `RegionData2RegionInfo` (`GridService.cs` 760–772): the dictionary
    /// constructor over the row's data cells, then the seven column values
    /// overwrite what the cells parsed.
    pub fn from_row(row: &RegionData) -> Result<Self, GridRegionError> {
        let mut region = Self::from_cells(&row.data())?;
        let fields = row.fields();
        region.region_loc_x = fields.pos_x;
        region.region_loc_y = fields.pos_y;
        region.region_size_x = fields.size_x;
        region.region_size_y = fields.size_y;
        region.region_id = fields.region_id;
        region.region_name = Some(fields.region_name.clone());
        region.scope_id = fields.scope_id;
        drop(fields);
        Ok(region)
    }

    /// `ToKeyValuePairs` (`IGridService.cs` 411–439): the sixteen keys in the
    /// pin's insertion order, `flags` between `regionName` and `serverIP` when
    /// the row carries flags, and `viewerLocalAddress` last when it is set. A
    /// null entry stays null; the XML builder skips it and the stored row
    /// keeps it. `serverPort` fails as the pin's `InternalEndPoint.Port` does
    /// when no endpoint exists.
    pub fn to_key_value_pairs(&self) -> Result<Vec<(String, Option<String>)>, GridRegionError> {
        let mut pairs: Vec<(String, Option<String>)> = Vec::with_capacity(18);
        pairs.push(("uuid".to_owned(), Some(self.region_id.to_string())));
        pairs.push(("locX".to_owned(), Some(self.region_loc_x.to_string())));
        pairs.push(("locY".to_owned(), Some(self.region_loc_y.to_string())));
        pairs.push(("sizeX".to_owned(), Some(self.region_size_x.to_string())));
        pairs.push(("sizeY".to_owned(), Some(self.region_size_y.to_string())));
        pairs.push(("regionName".to_owned(), self.region_name.clone()));
        if let Some(flags) = self.region_flags {
            pairs.push(("flags".to_owned(), Some(flags.to_string())));
        }
        pairs.push(("serverIP".to_owned(), self.external_host_name.clone()));
        pairs.push((
            "serverHttpPort".to_owned(),
            Some(self.http_port.to_string()),
        ));
        pairs.push(("serverURI".to_owned(), Some(self.server_uri_text())));
        let port = self.internal_end_point_port.ok_or(GridRegionError {
            kind: "NullReferenceException",
            field: "serverPort",
        })?;
        pairs.push(("serverPort".to_owned(), Some(port.to_string())));
        pairs.push((
            "regionMapTexture".to_owned(),
            Some(self.terrain_image.to_string()),
        ));
        pairs.push((
            "parcelMapTexture".to_owned(),
            Some(self.parcel_image.to_string()),
        ));
        pairs.push(("access".to_owned(), Some(self.access.to_string())));
        pairs.push(("regionSecret".to_owned(), self.region_secret.clone()));
        pairs.push(("owner_uuid".to_owned(), Some(self.estate_owner.to_string())));
        pairs.push(("Token".to_owned(), Some(self.token.clone())));
        if let Some(address) = &self.viewer_local_address
            && !address.is_empty()
        {
            pairs.push(("viewerLocalAddress".to_owned(), Some(address.clone())));
        }
        Ok(pairs)
    }

    /// The same pairs as the ordered field map `BuildXmlResponse` reads. A
    /// null entry becomes `Field::Null`, which the builder skips as the pin's
    /// `kvp.Value is null` check does.
    pub fn to_field_map(&self) -> Result<FieldMap, GridRegionError> {
        let mut fields = FieldMap::new();
        for (key, value) in self.to_key_value_pairs()? {
            fields.insert(
                key,
                match value {
                    Some(text) => Field::Str(text),
                    None => Field::Null,
                },
            );
        }
        Ok(fields)
    }

    /// The `ServerURI` getter (`IGridService.cs` 150–161): the stored value
    /// when it is non-empty, else the generated form. A null host concatenates
    /// as the empty string, as C# string concatenation does.
    pub fn server_uri_text(&self) -> String {
        match &self.server_uri {
            Some(uri) if !uri.is_empty() => uri.clone(),
            _ => {
                let host = self.external_host_name.as_deref().unwrap_or("");
                if self.http_port == 0 {
                    format!("http://{host}/")
                } else {
                    format!("http://{host}:{}/", self.http_port)
                }
            }
        }
    }

    /// `RegionCoordX`/`RegionCoordY`: the position cast to `uint` first, so a
    /// negative position wraps, then shifted down by eight.
    pub fn coord_x(&self) -> i32 {
        (self.region_loc_x as u32 >> 8) as i32
    }

    pub fn coord_y(&self) -> i32 {
        (self.region_loc_y as u32 >> 8) as i32
    }
}

/// The data map a stored row carries: the pairs as a map, which is what
/// `RegionInfo2RegionData` hands `RegionData`.
pub fn region_fields(
    region: &GridRegion,
) -> Result<BTreeMap<String, Option<String>>, GridRegionError> {
    let mut data = BTreeMap::new();
    for (key, value) in region.to_key_value_pairs()? {
        data.insert(key, value);
    }
    Ok(data)
}

/// `Util.DocToBytes` of `FailureResult(msg)`: the indented document with the
/// message element. The messages the pin sends are fixed ASCII strings, and
/// the escaping is what `XmlTextWriter` applies to a text node.
pub fn failure_xml(message: &str) -> Vec<u8> {
    let mut out = String::with_capacity(FAILURE_XML.len() + message.len());
    out.push_str(
        "<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Failure</Result>\n  <Message>",
    );
    push_escaped_text(&mut out, message);
    out.push_str("</Message>\n</ServerResponse>");
    out.into_bytes()
}

/// The text-node escaping `XmlTextWriter` applies, measured rather than
/// assumed. A probe that builds the pin's `FailureResult(msg)` document
/// (`GridServerPostHandler.cs` 714–740) and serializes it the way
/// `Util.DocToBytes` does (`Util.cs` 791–800: an `XmlTextWriter` with
/// `Formatting.Indented`) on the .NET 10 the pin ships answers
/// `a & b < c > d` as `a &amp; b &lt; c &gt; d`, and writes a tab, a line feed
/// and a carriage return through **raw** — `09`, `0a` and `0d` in the bytes —
/// where this function had been writing `&#9;`, `&#10;` and `&#13;`. All three
/// are permitted XML 1.0 character content, so the writer keeps them; the
/// comment that claimed otherwise was wrong and the probe corrected it. The
/// divergence was unreachable in production — every refusal is a fixed ASCII
/// string and the one `format!` interpolates a constant (`GridService.cs` 243)
/// — and no fixture records an escape, so neither the documents nor the
/// fixtures move.
fn push_escaped_text(out: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            // A tab, a line feed and a carriage return are XML 1.0 character
            // content, so the writer passes them through as themselves; no
            // other control character can appear in a document at all.
            other => out.push(other),
        }
    }
}

/// The `get_region_by_uuid` and `get_region_by_position` document: the row's
/// pairs under `result`, or the string `null` when there is no row.
pub fn region_document(region: Option<&GridRegion>) -> Result<Vec<u8>, GridRegionError> {
    let mut outer = FieldMap::new();
    match region {
        None => {
            outer.insert("result".to_owned(), Field::Str("null".to_owned()));
        }
        Some(region) => {
            outer.insert("result".to_owned(), Field::Map(region.to_field_map()?));
        }
    }
    document(&outer)
}

/// The `get_neighbours` document: `region0`, `region1`, … in the store's
/// answer order, or the string `null` for an empty list
/// (`GridServerPostHandler.cs` 241–253).
///
/// One key per row and no bound of its own, because the slice cannot outgrow
/// what the store answers. `regions.results` is 1,024 rows per lookup
/// (`docs/LIMITS.md`), `MAX_RESULTS` is that at `regions/mod.rs` 94, and each
/// provider refuses past it reporting `REGIONS_RESULTS`: `get_range` at
/// `regions/mod.rs` 721 on Null, `rows` at `regions/mysql.rs` 311 and 314 on
/// MySQL, `read` at `regions/pgsql.rs` 327 and 331 on PostgreSQL. A second
/// bound here could not fire and would report a limit the store has already
/// refused. It is tested where it is enforced, at `regions/mysql_tests.rs`
/// 754 and 774 and `regions/pgsql_tests.rs` 1002.
pub fn neighbours_document(regions: &[GridRegion]) -> Result<Vec<u8>, GridRegionError> {
    let mut outer = FieldMap::new();
    if regions.is_empty() {
        outer.insert("result".to_owned(), Field::Str("null".to_owned()));
    } else {
        for (index, region) in regions.iter().enumerate() {
            outer.insert(format!("region{index}"), Field::Map(region.to_field_map()?));
        }
    }
    document(&outer)
}

/// `ServerUtils.BuildXmlResponse` (`ServerUtils.cs` 417) through the shared
/// port: the compact document, UTF-8 bytes without a BOM.
fn document(fields: &FieldMap) -> Result<Vec<u8>, GridRegionError> {
    match build_xml_response(fields) {
        Ok(text) => Ok(text.into_bytes()),
        // A text the XML writer refuses is the pin's exception inside
        // `doc.InnerXml`, which ProcessRequest's catch turns into the bare
        // failure.
        Err(_) => Err(GridRegionError {
            kind: "XmlException",
            field: "response",
        }),
    }
}

/// `new UUID(string)` (`IGridService.cs` 329 and 397): the two bodies
/// `UUID.TryParse` accepts and a `FormatException` on anything else, null
/// included, but the text past the body is not read at all. Probed on .NET 10
/// against UtopiaSkye.OpenMetaverse.Types 1.2.9, `"<uuid>\0"`, `"<uuid>\t"`,
/// `"<uuid>\0 "` and `"<uuid> garbage"` all construct the body, where
/// `UUID.TryParse` answers false for the first three; a leading NUL, a NUL
/// inside the body and a body one character short throw for both. The
/// fixture's `register a tailed uuid` and `register a tailed owner_uuid`
/// steps record the tail never reaching the stored row.
fn uuid_constructor(cell: Option<&str>, field: &'static str) -> Result<Uuid, GridRegionError> {
    match cell.and_then(parse_uuid_ctor) {
        Some(id) => Ok(id),
        None => Err(GridRegionError {
            kind: "FormatException",
            field,
        }),
    }
}

fn null_reference(field: &'static str) -> GridRegionError {
    GridRegionError {
        kind: "NullReferenceException",
        field,
    }
}

/// `Convert.ToInt32(string)`, measured on .NET 10: a null cell is zero, and
/// the text parses as whitespace, a sign and digits only — no thousands
/// separator, no decimal point, no hex — with `FormatException` on anything
/// else and `OverflowException` past the range. The edges are `dotnet.rs`'s
/// probed ones, not Rust's: `str::trim` strips the Unicode whitespace the
/// parsers refuse (a leading U+00A0 is a `FormatException` there and reads
/// 256 nowhere) and keeps the trailing NUL they accept (`"5\0"` parses), so
/// the conversion runs through the helper instead of `trim().parse()`.
fn convert_to_i32(cell: &str, field: &'static str) -> Result<i32, GridRegionError> {
    convert_i32(cell).map_err(|error| convert_error(error, field))
}

/// The same conversion for a cell that may be null: `Convert.ToInt32((string)
/// null)` is zero.
fn convert_cell_to_i32(cell: Option<&str>, field: &'static str) -> Result<i32, GridRegionError> {
    match cell {
        None => Ok(0),
        Some(text) => convert_to_i32(text, field),
    }
}

fn convert_error(error: ConvertError, field: &'static str) -> GridRegionError {
    let kind = match error {
        ConvertError::Format => "FormatException",
        ConvertError::Overflow => "OverflowException",
    };
    GridRegionError { kind, field }
}

/// `Int32.TryParse`: the same acceptance, and a refusal is zero. The edges
/// are `dotnet.rs`'s probed ones: a cell carrying whitespace the parser
/// refuses reads as zero here exactly as it does on the pin, and `"5\0"`
/// reads as 5 because the pin's parser accepts the trailing NUL.
pub fn try_parse_i32(text: &str) -> i32 {
    parse_i32(text).unwrap_or(0)
}

/// `UInt32.TryParse` for `serverHttpPort`: a refusal is zero, and `-1` and a
/// value past the range refuse — `-0` answers, as the pin's does, zero.
fn try_parse_u32(text: &str) -> u32 {
    parse_u32(text).unwrap_or(0)
}

/// `Convert.ToByte(string)`: null is zero, and the value must fit `u8`. The
/// edges are `dotnet.rs`'s probed ones; out of range is .NET's
/// `OverflowException` (`"-1"` and `"300"` both throw it, `"255"` converts).
fn convert_to_byte(cell: &str, field: &'static str) -> Result<u8, GridRegionError> {
    convert_u8(cell).map_err(|error| convert_error(error, field))
}

/// The same conversion for a possibly null cell.
fn convert_cell_to_byte(cell: Option<&str>, field: &'static str) -> Result<u8, GridRegionError> {
    match cell {
        None => Ok(0),
        Some(text) => convert_to_byte(text, field),
    }
}

/// `Util.ConvertAccessLevelToMaturity` (`Util.cs` 2689–2697).
fn convert_access_level_to_maturity(access: u8) -> u32 {
    if access <= 13 {
        0
    } else if access <= 21 {
        1
    } else {
        2
    }
}

/// The `ServerURI` setter (`IGridService.cs` 162–178): a null cell stores the
/// empty string, and a value that does not end with `/` gains one.
fn server_uri_setter(cell: Option<&str>) -> String {
    match cell {
        None => String::new(),
        Some(text) if text.ends_with('/') => text.to_owned(),
        Some(text) => format!("{text}/"),
    }
}

/// `Util.EscapeForLike` (`Util.cs` 4537–4541): a backslash doubles, and `_`
/// and `%` gain one.
pub fn escape_for_like(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('_', "\\_")
        .replace('%', "\\%")
}

/// `Util.WorldToRegionLoc` (`Util.cs` 443): the `uint` cast comes first, so a
/// negative position wraps.
pub fn world_to_region_loc(value: i32) -> u32 {
    (value as u32) >> 8
}

/// `Util.RegionToWorldLoc` (`Util.cs` 450).
pub fn region_to_world_loc(value: u32) -> u32 {
    value.wrapping_shl(8)
}

/// `Util.UIntsToLong` (`Util.cs` 398–401), the `regionHandle` cell.
pub fn uints_to_long(x: i32, y: i32) -> u64 {
    ((x as u32 as u64) << 32) | (y as u32 as u64)
}

/// `GridService.GetRegionByHandle` (`GridService.cs` 492–497): the two halves
/// of the handle, each truncated to `int` as C#'s cast does.
pub fn handle_to_position(handle: u64) -> (i32, i32) {
    let x = (handle >> 32) as i32;
    let y = (handle & 0xffff_ffff) as i32;
    (x, y)
}

/// `GridService.ParseFlags` (`GridService.cs` 1074–1112) over the
/// `RegionFlags` names. A part gains a `+`, clears with a `-`, or assigns with
/// the bare form, which the pin parses case-sensitively; `parse_flag_name`
/// carries the probed `Enum.Parse` edges of each part — the leading-whitespace
/// skip, the signed number path and the name path's trailing-whitespace skip.
/// A part that is not a name or a number is refused, and the pin writes the
/// refusal to the console and keeps going. Ferroan logs it (the console text
/// is not on the wire, and the oracle process has no console for the pin to
/// write to).
pub fn parse_flags(previous: i32, spec: &str, warn: &mut dyn FnMut(&str)) -> i32 {
    let mut flags = previous;
    if spec.is_empty() {
        return flags;
    }
    for part in spec.split([',', ' ']).filter(|part| !part.is_empty()) {
        // `GridService.cs` 1085–1101: the `+` and `-` forms parse
        // case-insensitively, the bare form case-sensitively.
        let (clear, ignore_case, name) = match part.as_bytes().first() {
            Some(b'+') => (false, true, &part[1..]),
            Some(b'-') => (true, true, &part[1..]),
            _ => (false, false, part),
        };
        let Some(value) = parse_flag_name(name, ignore_case) else {
            warn(part);
            continue;
        };
        if clear {
            flags &= !value;
        } else {
            flags |= value;
        }
    }
    flags
}

/// `Enum.Parse(typeof(RegionFlags), name)`, measured on the .NET the pin
/// ships (the round-five probes and the sign-and-`i32::MIN` probe of 10 Dec,
/// `docs/found/Q29c.md`): leading Unicode whitespace skips, then either a
/// signed number or a member name. The number path takes ASCII digits whose
/// *signed* value fits `i32` — leading zeros fine, and an overflow at either
/// width refuses — so `--2147483648` is accepted as `int.MinValue` while
/// `++2147483648` and a bare `2147483648` refuse, the pin having parsed the
/// sign and the digits together. It skips trailing ASCII whitespace
/// (U+0009-U+000D and U+0020,
/// the classes measured); NBSP and NEL after digits refuse. The name path
/// skips trailing Unicode whitespace of every measured class before the case
/// rule applies. A sign before a name, a sign with a space before its digits
/// and every junk form refuse. The values are `RegionFlags.cs` 40–50.
fn parse_flag_name(name: &str, ignore_case: bool) -> Option<i32> {
    let trimmed = name.trim_start_matches(char::is_whitespace);
    let (sign, rest) = match trimmed.strip_prefix('+') {
        Some(rest) => (1, rest),
        None => match trimmed.strip_prefix('-') {
            Some(rest) => (-1, rest),
            None => (1, trimmed),
        },
    };
    let body = rest.trim_end_matches(['\t', '\n', '\u{b}', '\u{c}', '\r', ' ']);
    if !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit()) {
        // A digit string is the number path's: an overflow at either width
        // refuses here and never reaches the name table. The magnitude goes
        // through `i64` and the sign is applied there, because the pin's
        // `Enum.Parse` parses the *signed* text (GridService.cs 1096 over
        // `RegionFlags : int`, RegionFlags.cs 38): a magnitude of 2147483648
        // behind a `-` reaches `int.MinValue` and is accepted, while parsing
        // the digits as a positive `i32` first overflows at exactly that
        // magnitude and refuses a value the pin serves. Range-checking the
        // signed result also keeps `sign * value` from overflowing at
        // `i32::MIN`, which the positive-first parse could never produce.
        let Ok(magnitude) = body.parse::<i64>() else {
            return None;
        };
        return i32::try_from(i64::from(sign) * magnitude).ok();
    }
    if sign != 1 {
        // A `-` is only valid before a number, so "- 5" refuses with the
        // space. A stripped `+` leaves sign at 1 and never comes through
        // here: "+DefaultRegion" refuses at the table below, because the
        // lookup searches the trimmed span and the second sign is still in it.
        return None;
    }
    let name = trimmed.trim_end_matches(char::is_whitespace);
    let names: [(&str, i32); 11] = [
        ("DefaultRegion", 1),
        ("FallbackRegion", 2),
        ("RegionOnline", 4),
        ("NoDirectLogin", 8),
        ("Persistent", 16),
        ("LockedOut", 32),
        ("NoMove", 64),
        ("Reservation", 128),
        ("Authenticate", 256),
        ("Hyperlink", 512),
        ("DefaultHgRegion", 1024),
    ];
    if ignore_case {
        names
            .iter()
            .find(|(candidate, _)| candidate.eq_ignore_ascii_case(name))
            .map(|(_, value)| *value)
    } else {
        names
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, value)| *value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.map(str::to_owned)))
            .collect()
    }

    #[test]
    fn the_numeric_reads_carry_the_pins_parser_edges() {
        // Probed on .NET 10 (dotnet.rs's table, re-probed this round beside
        // the Nini probe): Unicode whitespace is refused, a trailing NUL
        // after digits is accepted, and no separator parses - Rust's
        // trim().parse() diverged on both edges.
        assert_eq!(convert_to_i32("256", "locX"), Ok(256));
        assert_eq!(convert_to_i32(" 256 ", "locX"), Ok(256));
        assert_eq!(
            convert_to_i32("\u{a0}256", "locX"),
            Err(GridRegionError {
                kind: "FormatException",
                field: "locX"
            })
        );
        assert_eq!(
            convert_to_i32("256\u{a0}", "locX"),
            Err(GridRegionError {
                kind: "FormatException",
                field: "locX"
            })
        );
        assert_eq!(
            convert_to_i32("2147483648", "locX"),
            Err(GridRegionError {
                kind: "OverflowException",
                field: "locX"
            })
        );
        assert_eq!(convert_cell_to_i32(None, "locX"), Ok(0));
        assert_eq!(try_parse_i32("5\0"), 5);
        assert_eq!(try_parse_i32("5\0 "), 0);
        assert_eq!(try_parse_i32("\u{a0}5"), 0);
        assert_eq!(try_parse_i32("1,024"), 0);
        assert_eq!(try_parse_u32("-0"), 0);
        assert_eq!(try_parse_u32("-1"), 0);
        assert_eq!(try_parse_u32("7\u{2000}"), 0);
        assert_eq!(convert_to_byte("255", "access"), Ok(255));
        assert_eq!(
            convert_to_byte("300", "access"),
            Err(GridRegionError {
                kind: "OverflowException",
                field: "access"
            })
        );
        assert_eq!(
            convert_to_byte("-1", "access"),
            Err(GridRegionError {
                kind: "OverflowException",
                field: "access"
            })
        );
        assert_eq!(
            convert_to_byte("\u{a0}5", "access"),
            Err(GridRegionError {
                kind: "FormatException",
                field: "access"
            })
        );
    }

    #[test]
    fn the_size_y_else_branch_forces_size_x_and_leaves_size_y_zero() {
        // TB303, IGridService.cs 342–345: a request without sizeY stores
        // sizeY 0 and sizeX 256 even when it asked for 512.
        let region = GridRegion::from_cells(&cells(&[
            ("uuid", Some("6ba7b810-9dad-11d1-80b4-00c04fd430c8")),
            ("sizeX", Some("512")),
        ]))
        .unwrap();
        assert_eq!(region.region_size_x, 256);
        assert_eq!(region.region_size_y, 0);

        // With sizeY present both parse, and without sizeX the default holds.
        let region =
            GridRegion::from_cells(&cells(&[("sizeX", Some("512")), ("sizeY", Some("384"))]))
                .unwrap();
        assert_eq!((region.region_size_x, region.region_size_y), (512, 384));
        let region = GridRegion::from_cells(&cells(&[("sizeY", Some("384"))])).unwrap();
        assert_eq!((region.region_size_x, region.region_size_y), (256, 384));
    }

    #[test]
    fn the_uuid_keys_carry_the_pins_constructor_rule() {
        // The pin's UUID(string) constructor (IGridService.cs 329, 397): dashed
        // and compact forms parse, braces, a URN, a leading tab and a short body
        // refuse, and so does a null cell.
        let good = cells(&[
            ("uuid", Some("6BA7B8109DAD11D180B400C04FD430C8")),
            ("owner_uuid", Some(" 6ba7b810-9dad-11d1-80b4-00c04fd430c8 ")),
        ]);
        let region = GridRegion::from_cells(&good).unwrap();
        assert_eq!(
            region.region_id.to_string(),
            "6ba7b810-9dad-11d1-80b4-00c04fd430c8"
        );
        assert_eq!(region.estate_owner, region.region_id);

        // The four tails the .NET 10 probe of UtopiaSkye.OpenMetaverse.Types
        // 1.2.9 measured: `UUID.TryParse` answers false for all four and the
        // constructor builds the body, so a port that reads these two keys with
        // the TryParse rule answers the communication failure for a registration
        // the pin takes. Each case asserts the parsed value and not only the
        // absence of an error, so a tail kept instead of dropped cannot pass,
        // and the first assertion below fails the case if the TryParse rule ever
        // starts accepting a tail, which would make it prove nothing.
        for tail in ["\t", "\0", "\0 ", " garbage"] {
            let text = format!("6ba7b810-9dad-11d1-80b4-00c04fd430c8{tail}");
            assert!(
                parse_uuid(&text).is_none(),
                "TryParse must refuse a {tail:?} tail for the case to mean anything"
            );
            let region = GridRegion::from_cells(&cells(&[
                ("uuid", Some(text.as_str())),
                ("owner_uuid", Some(text.as_str())),
            ]))
            .unwrap_or_else(|error| panic!("the constructor takes a {tail:?} tail: {error:?}"));
            assert_eq!(
                region.region_id.to_string(),
                "6ba7b810-9dad-11d1-80b4-00c04fd430c8"
            );
            assert_eq!(region.estate_owner, region.region_id);
        }

        for bad in [
            cells(&[("uuid", Some("{6ba7b810-9dad-11d1-80b4-00c04fd430c8}"))]),
            cells(&[(
                "uuid",
                Some("urn:uuid:6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
            )]),
            cells(&[("uuid", Some("\t6ba7b810-9dad-11d1-80b4-00c04fd430c8"))]),
            cells(&[("uuid", Some("6ba7b8109dad11d180b400c04fd430c"))]),
            cells(&[("uuid", None)]),
            cells(&[("owner_uuid", Some("not-a-uuid"))]),
            cells(&[("owner_uuid", None)]),
        ] {
            assert!(GridRegion::from_cells(&bad).is_err(), "cells {bad:?}");
        }

        // The other half of the rule: the two texture keys keep `UUID.TryParse`
        // (IGridService.cs 387–391), so the same tails refuse there and the
        // blank default stays. A port that read them with the constructor would
        // store the id instead, and no fixture step below could tell the two
        // apart from a registration alone.
        for tail in ["\t", "\0", " garbage"] {
            let text = format!("6ba7b810-9dad-11d1-80b4-00c04fd430c8{tail}");
            let region =
                GridRegion::from_cells(&cells(&[("regionMapTexture", Some(text.as_str()))]))
                    .unwrap();
            assert_eq!(region.terrain_image, Uuid::nil(), "a {tail:?} tail");
        }
    }

    #[test]
    fn the_number_keys_keep_the_convert_matrix() {
        // Convert.ToInt32/ToByte measured on .NET 10: whitespace and a sign
        // parse, a thousands separator does not, and a null cell is zero.
        let region = GridRegion::from_cells(&cells(&[
            ("locX", Some(" 256000 ")),
            ("locY", Some("-1024")),
            ("sizeX", Some("+256")),
            ("sizeY", Some("256")),
            ("access", Some(" 13 ")),
            ("serverHttpPort", Some("9000")),
            ("serverPort", Some("not-a-port")),
        ]))
        .unwrap();
        assert_eq!(region.region_loc_x, 256_000);
        assert_eq!(region.region_loc_y, -1024);
        assert_eq!(region.region_size_x, 256);
        assert_eq!(region.access, 13);
        assert_eq!(region.maturity, 0);
        assert_eq!(region.http_port, 9000);
        // Int32.TryParse refuses, and the endpoint exists with port zero.
        assert_eq!(region.internal_end_point_port, Some(0));

        for bad in [
            cells(&[("locX", Some("1,024"))]),
            cells(&[("locX", Some("0x10"))]),
            cells(&[("locX", Some("9999999999"))]),
            cells(&[("access", Some("256"))]),
            cells(&[("access", Some("-1"))]),
            cells(&[("access", Some("7.0"))]),
        ] {
            assert!(GridRegion::from_cells(&bad).is_err(), "cells {bad:?}");
        }

        // A null cell reads as zero for the numbers, and the maturity steps.
        let region =
            GridRegion::from_cells(&cells(&[("locX", None), ("access", Some("21"))])).unwrap();
        assert_eq!(region.region_loc_x, 0);
        assert_eq!(region.maturity, 1);
        let region = GridRegion::from_cells(&cells(&[("access", Some("100"))])).unwrap();
        assert_eq!(region.maturity, 2);
    }

    #[test]
    fn the_null_flags_cell_keeps_no_flags() {
        // The pin's flags branch is the one numeric-shaped cell whose
        // constructor guard carries a null conjunct (`IGridService.cs`
        // 357–358: `ContainsKey` AND non-null), and `ToKeyValuePairs` (411+)
        // omits the key while `RegionFlags` is null — so a null cell reads
        // as no flags, not as zero, while the unguarded locX branch reads it
        // as 0. A present cell converts as usual.
        let region = GridRegion::from_cells(&cells(&[
            ("locX", None),
            ("flags", None),
            ("serverPort", Some("8002")),
        ]))
        .unwrap();
        assert_eq!(region.region_flags, None);
        assert_eq!(region.region_loc_x, 0);
        let pairs = region.to_key_value_pairs().unwrap();
        assert!(!pairs.iter().any(|(key, _)| key == "flags"));
        let region = GridRegion::from_cells(&cells(&[
            ("flags", Some("5")),
            ("serverPort", Some("8002")),
        ]))
        .unwrap();
        assert_eq!(region.region_flags, Some(5));
        let pairs = region.to_key_value_pairs().unwrap();
        assert!(pairs.contains(&("flags".to_owned(), Some("5".to_owned()))));
    }

    #[test]
    fn the_token_and_secret_keys_keep_their_null_shapes() {
        // A null Token cell throws from .ToString(); regionSecret stays null
        // and drops out of the XML document.
        assert!(GridRegion::from_cells(&cells(&[("Token", None)])).is_err());
        let region = GridRegion::from_cells(&cells(&[
            ("regionSecret", None),
            ("serverPort", Some("8002")),
        ]))
        .unwrap();
        assert_eq!(region.region_secret, None);
        let pairs = region.to_key_value_pairs().unwrap();
        assert!(pairs.contains(&("regionSecret".to_owned(), None)));
        let default = GridRegion::from_cells(&BTreeMap::new()).unwrap();
        assert_eq!(default.region_secret.as_deref(), Some(""));
        assert_eq!(default.token, "");
    }

    #[test]
    fn the_server_uri_getter_and_setter_match_the_pin() {
        // The setter appends one slash; the getter generates from the host and
        // port while the stored value is null or empty, and a null host
        // concatenates as the empty string.
        let mut region =
            GridRegion::from_cells(&cells(&[("serverURI", Some("http://host"))])).unwrap();
        assert_eq!(region.server_uri.as_deref(), Some("http://host/"));
        assert_eq!(region.server_uri_text(), "http://host/");

        region = GridRegion::from_cells(&cells(&[
            ("serverIP", Some("10.0.0.1")),
            ("serverHttpPort", Some("9000")),
        ]))
        .unwrap();
        assert_eq!(region.server_uri_text(), "http://10.0.0.1:9000/");

        region = GridRegion::from_cells(&cells(&[("serverIP", Some("10.0.0.1"))])).unwrap();
        assert_eq!(region.server_uri_text(), "http://10.0.0.1/");

        // An empty value does not end with `/`, so the setter stores one.
        region = GridRegion::from_cells(&cells(&[("serverURI", Some(""))])).unwrap();
        assert_eq!(region.server_uri.as_deref(), Some("/"));
        assert_eq!(region.server_uri_text(), "/");

        region = GridRegion::from_cells(&cells(&[("serverIP", None)])).unwrap();
        assert_eq!(region.server_uri_text(), "http:///");

        region = GridRegion::from_cells(&cells(&[("serverURI", None)])).unwrap();
        assert_eq!(region.server_uri.as_deref(), Some(""));
        assert_eq!(region.server_uri_text(), "http://127.0.0.1/");
    }

    #[test]
    fn the_pair_order_is_the_pins_insertion_order() {
        let region = GridRegion::from_cells(&cells(&[
            ("uuid", Some("6ba7b810-9dad-11d1-80b4-00c04fd430c8")),
            ("locX", Some("1024")),
            ("locY", Some("2048")),
            ("sizeX", Some("256")),
            ("sizeY", Some("256")),
            ("regionName", Some("Alpha")),
            ("flags", Some("5")),
            ("serverIP", Some("10.0.0.1")),
            ("serverHttpPort", Some("9000")),
            ("serverPort", Some("8002")),
            (
                "regionMapTexture",
                Some("6ba7b810-9dad-11d1-80b4-00c04fd430c9"),
            ),
            ("parcelMapTexture", None),
            ("access", Some("13")),
            ("regionSecret", Some("secret")),
            ("owner_uuid", Some("6ba7b810-9dad-11d1-80b4-00c04fd430ca")),
            ("Token", Some("token")),
            ("viewerLocalAddress", Some("10.1.2.3")),
        ]))
        .unwrap();
        let pairs = region.to_key_value_pairs().unwrap();
        let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "uuid",
                "locX",
                "locY",
                "sizeX",
                "sizeY",
                "regionName",
                "flags",
                "serverIP",
                "serverHttpPort",
                "serverURI",
                "serverPort",
                "regionMapTexture",
                "parcelMapTexture",
                "access",
                "regionSecret",
                "owner_uuid",
                "Token",
                "viewerLocalAddress",
            ]
        );
        // A refused texture parse leaves the zero, and a null parcel cell does
        // too; the pair still exists.
        assert!(pairs.iter().any(|(key, value)| key == "parcelMapTexture"
            && value.as_deref() == Some("00000000-0000-0000-0000-000000000000")));

        // No flags cell: the key is absent, and the count is the sixteen.
        let bare = GridRegion::from_cells(&cells(&[("serverPort", Some("8002"))])).unwrap();
        let pairs = bare.to_key_value_pairs().unwrap();
        assert_eq!(pairs.len(), 16);
        assert!(!pairs.iter().any(|(key, _)| key == "flags"));
        assert!(!pairs.iter().any(|(key, _)| key == "viewerLocalAddress"));
    }

    #[test]
    fn a_missing_server_port_fails_the_document_like_the_pins_null_does() {
        let region = GridRegion::from_cells(&BTreeMap::new()).unwrap();
        assert!(region.to_key_value_pairs().is_err());
        assert!(region_document(Some(&region)).is_err());
    }

    #[test]
    fn the_failure_documents_carry_the_message_element() {
        assert_eq!(failure_xml("Duplicate region name"), b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Failure</Result>\n  <Message>Duplicate region name</Message>\n</ServerResponse>".to_vec());
        // The escaping XmlTextWriter applies to a text node, and the whole
        // document is compared rather than its constant prefix: a
        // `push_escaped_text` that emitted nothing at all still starts with
        // `<?xml`, so a prefix test cannot fail for the reason it claims. The
        // expected bytes are the ones the probe wrote from the pin's own
        // document and writer (docs/found/Q29c.md), and the three control
        // characters go through raw, which is what the probe measured and what
        // this function now does.
        const HEAD: &[u8] =
            b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Failure</Result>\n  <Message>";
        const TAIL: &[u8] = b"</Message>\n</ServerResponse>";
        for (message, middle) in [
            ("a & b < c > d", b"a &amp; b &lt; c &gt; d".as_slice()),
            ("tab\there", b"tab\there".as_slice()),
            ("nl\nhere", b"nl\nhere".as_slice()),
            ("cr\rhere", b"cr\rhere".as_slice()),
        ] {
            let mut want = HEAD.to_vec();
            want.extend_from_slice(middle);
            want.extend_from_slice(TAIL);
            assert_eq!(failure_xml(message), want, "{message:?}");
        }
    }

    #[test]
    fn the_handle_halves_truncate_as_the_cast_does() {
        let handle = uints_to_long(1024, 2048);
        assert_eq!(handle_to_position(handle), (1024, 2048));
        assert_eq!(handle, 1024u64 << 32 | 2048);
        // A negative position wraps into the handle's low half, and the cast
        // back is the two's complement.
        let handle = uints_to_long(-1, i32::MAX);
        assert_eq!(handle_to_position(handle), (-1, i32::MAX));
        // WorldToRegionLoc casts to uint first: -1 is 0xffffffff >> 8.
        assert_eq!(world_to_region_loc(-1), 0x00ff_ffff);
        // RegionToWorldLoc shifts back up, wrapping like the uint shift.
        assert_eq!(region_to_world_loc(0x00ff_ffff), 0xffff_ff00);
        assert_eq!(world_to_region_loc(256000), 1000);
        assert_eq!(region_to_world_loc(1000), 256000);
    }

    #[test]
    fn the_flag_parser_keeps_the_pins_case_rules() {
        let mut errors = Vec::new();
        // The bare form is case-sensitive; the + and - forms are not. Each
        // scope ends the closure's borrow so the assert can read `errors`.
        {
            let mut warn = |part: &str| errors.push(part.to_owned());
            assert_eq!(parse_flags(0, "DefaultRegion", &mut warn), 1);
            assert_eq!(parse_flags(0, "defaultregion", &mut warn), 0);
        }
        assert_eq!(errors, ["defaultregion"]);
        errors.clear();
        {
            let mut warn = |part: &str| errors.push(part.to_owned());
            assert_eq!(parse_flags(0, "+defaultregion", &mut warn), 1);
            assert_eq!(parse_flags(1, "-DefaultRegion", &mut warn), 0);
            assert_eq!(parse_flags(0, "5", &mut warn), 5);
            assert_eq!(parse_flags(0, "RegionOnline,FallbackRegion", &mut warn), 6);
            assert_eq!(parse_flags(0, "Hyperlink Link", &mut warn), 512);
        }
        assert_eq!(errors, ["Link"]);
        errors.clear();
        {
            let mut warn = |part: &str| errors.push(part.to_owned());
            assert_eq!(parse_flags(4, "", &mut warn), 4);
        }
    }

    #[test]
    fn the_flag_parser_mirrors_the_probed_enum_parse_edges() {
        // The round-five probes on the .NET the pin ships (the table is
        // recorded in docs/found/Q29c.md): every accepted and refused form
        // below is the pin's measured answer for that part, split on ',' and
        // ' ' as GridService.cs 1082 does.
        let mut errors = Vec::new();
        {
            let mut warn = |part: &str| errors.push(part.to_owned());
            // Leading Unicode whitespace skips before a number, a name and a
            // sign — the bare form keeps its case rule behind the prefix.
            assert_eq!(parse_flags(0, "\t5", &mut warn), 5);
            assert_eq!(parse_flags(0, "\tDefaultRegion", &mut warn), 1);
            assert_eq!(parse_flags(0, "\u{a0}5", &mut warn), 5);
            // Trailing ASCII whitespace skips after digits; trailing Unicode
            // whitespace skips after a name.
            assert_eq!(parse_flags(0, "5\t", &mut warn), 5);
            assert_eq!(parse_flags(0, "5\u{b}", &mut warn), 5);
            assert_eq!(parse_flags(0, "DefaultRegion\u{a0}", &mut warn), 1);
            assert_eq!(parse_flags(0, "DefaultRegion\u{2028}", &mut warn), 1);
            // A sign behind whitespace in the bare form answers the signed
            // number, and the stacked sign the caller's routing leaves behind
            // answers it too: the pin ORs -5, and ~(-5) keeps only bit 2.
            assert_eq!(parse_flags(0, "\t-5", &mut warn), -5);
            assert_eq!(parse_flags(7, "--5", &mut warn), 4);
            // Leading zeros parse.
            assert_eq!(parse_flags(0, "007", &mut warn), 7);
            // The sign and `i32::MIN` edges, probed on the .NET the pin ships
            // on 10 Dec 2026. The caller strips one sign, so a second `-`
            // reaches `Enum.Parse`'s signed number path, and a magnitude of
            // 2147483648 behind it is `int.MinValue` and is accepted. `prev` is
            // -1 for the clears, which `prev` 0 cannot show, and 0 for the ORs.
            assert_eq!(parse_flags(-1, "--2147483648", &mut warn), 2147483647);
            assert_eq!(parse_flags(0, "+-2147483648", &mut warn), -2147483648);
            assert_eq!(parse_flags(-1, "--02147483648", &mut warn), 2147483647);
            assert_eq!(parse_flags(0, "+-02147483648", &mut warn), -2147483648);
            assert_eq!(
                parse_flags(-1, "--00000000000000000002147483648", &mut warn),
                2147483647
            );
            // The neighbours either side of that magnitude, which already
            // agreed and stay pinned: 2147483647 fits, and the clear keeps
            // every bit but the one the signed value sets.
            assert_eq!(parse_flags(-1, "--2147483647", &mut warn), 2147483646);
            assert_eq!(parse_flags(0, "+-2147483647", &mut warn), -2147483647);
        }
        assert_eq!(errors, Vec::<String>::new());
        errors.clear();
        {
            let mut warn = |part: &str| errors.push(part.to_owned());
            // Refused, each with the pin's own answer: the case rule behind a
            // skipped prefix, NBSP and NEL after digits, the i32 overflow with
            // and without a sign, and the junk forms.
            assert_eq!(parse_flags(0, "\tdefaultregion", &mut warn), 0);
            assert_eq!(parse_flags(0, "5\u{a0}", &mut warn), 0);
            assert_eq!(parse_flags(0, "5\u{85}", &mut warn), 0);
            assert_eq!(parse_flags(0, "2147483648", &mut warn), 0);
            assert_eq!(parse_flags(0, "-9999999999", &mut warn), 0);
            assert_eq!(parse_flags(0, "0x5", &mut warn), 0);
            assert_eq!(parse_flags(0, "5.0", &mut warn), 0);
            // The same probe's refusals, and the two forms the self-review
            // named. A sign before a name refuses on both sides: the caller
            // leaves the second sign in the span, `Enum.Parse` takes a sign
            // only on its number path and throws `ArgumentException` on
            // "+DefaultRegion". A bare "-2147483648" refuses too, because the
            // caller's own `-` is the clear marker and `Enum.Parse` is left a
            // positive 2147483648, which overflows. What the probe added is
            // that the magnitude refuses in every form except the signed one
            // above, so the accepted set is exactly an inner `-` at 2147483648.
            assert_eq!(parse_flags(0, "++DefaultRegion", &mut warn), 0);
            assert_eq!(parse_flags(0, "--DefaultRegion", &mut warn), 0);
            assert_eq!(parse_flags(0, "-2147483648", &mut warn), 0);
            assert_eq!(parse_flags(0, "++2147483648", &mut warn), 0);
            assert_eq!(parse_flags(0, "+2147483648", &mut warn), 0);
            assert_eq!(parse_flags(0, "--2147483649", &mut warn), 0);
            assert_eq!(parse_flags(0, "+-2147483649", &mut warn), 0);
            assert_eq!(parse_flags(0, "--99999999999999999999", &mut warn), 0);
            assert_eq!(parse_flags(0, "++-2147483648", &mut warn), 0);
            assert_eq!(parse_flags(0, "--+2147483648", &mut warn), 0);
        }
        assert_eq!(
            errors,
            [
                "\tdefaultregion",
                "5\u{a0}",
                "5\u{85}",
                "2147483648",
                "-9999999999",
                "0x5",
                "5.0",
                "++DefaultRegion",
                "--DefaultRegion",
                "-2147483648",
                "++2147483648",
                "+2147483648",
                "--2147483649",
                "+-2147483649",
                "--99999999999999999999",
                "++-2147483648",
                "--+2147483648",
            ]
        );
    }

    #[test]
    fn the_like_escape_doubles_and_marks() {
        // Util.EscapeForLike: foo_bar%baz\ becomes foo\_bar\%baz\\.
        assert_eq!(escape_for_like("foo_bar%baz\\"), "foo\\_bar\\%baz\\\\");
        assert_eq!(escape_for_like("plain"), "plain");
        assert_eq!(escape_for_like(""), "");
    }
}
