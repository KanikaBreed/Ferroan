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
//   Source/OpenSim.Framework.Serialization/External/UserInventoryItemSerializer.cs
//     (processor table 46-69, processors 78-177, Deserialize 187-215)
//   Source/OpenSim.Framework.Serialization/External/ExternalRepresentationUtils.cs
//     (ExecuteReadProcessors 56-141)
//   Source/OpenSim.Framework/Util.cs (ReadUUID 3840-3855, ReadBoolean 3829-3838)
//   Source/OpenSim.Framework/InventoryItemBase.cs (defaults and setters 41-409)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The item XML deserializer of the IAR load: `UserInventoryItemSerializer.
//! Deserialize` over `ExternalRepresentationUtils.ExecuteReadProcessors`.
//!
//! The bytes are ASCII-decoded first, so every byte at or above 0x80 reads as
//! `?`. An element whose name is not in the processor table is skipped. A
//! processor whose content does not convert logs the element's Debug line and
//! keeps the field's default, and ten such failures abort the read with its
//! own Debug line.
//!
//! A processor element that has child elements fails where `ReadElementContentAs`
//! fails on child elements. The pin's reader then sits inside the element: its
//! own child elements still run through the table, and the read stops at the
//! element's end, so every sibling after it is dropped and the load still
//! succeeds with what was read. A tenth failure on such an element aborts
//! differently: the reader is left on a start tag, the final `ReadEndElement`
//! throws, and the load fails.
//!
//! Trailing content after the root fails the read: the pin's `ReadEndElement`
//! rejects it, so this port parses with `parse_document`, which does too.
//!
//! A document truncated inside an element is where the two readers part
//! company, and this file's first account of it was wrong. The pin's pull
//! reader sits on the text node the truncation left, its loop
//! (`ExternalRepresentationUtils.cs` 90) never reaches an `EndElement`, and
//! `ReadOuterXml` at 129 does not advance a text node, so the loop turns until
//! the 60-second guard at 132 fires — the timeout does fire on an in-memory
//! document, and `fixtures/iar/load.json`'s `item-truncated` records it. The
//! pin logs the failing element's error at 108 and
//! `Aborting ExecuteReadProcessors due to timeout` at 134, then its final
//! `ReadEndElement` throws on the text node. This port's parse fails before any
//! processor runs, so it logs neither line and does not spend the minute. The
//! divergence is recorded in `docs/found/Q682.md` and held to by the replay's
//! `NOT_REPRODUCED_CASE`, the one allowance in that compare.

use ferroan_llsd::xml::{Element, Node, parse_document};
use uuid::Uuid;

use super::{IarItem, LoadError, Notice, ascii_decode, unix_now};

/// The root element `ReadStartElement` demands.
const ROOT_ELEMENT: &str = "InventoryItem";
/// Ten processing failures abort the read, as `numErrors == 10` does.
const ERROR_LIMIT: u32 = 10;
/// The Debug line the pin's element failure logs, with its trailing space.
const ELEMENT_ERROR: &str = "[ExternalRepresentationUtils]: Error while parsing element ";
/// The Debug line the pin logs when the tenth failure aborts the read.
const ABORT_ERRORS: &str =
    "[ExternalRepresentationUtils]: Aborting ExecuteReadProcessors due to too many parsing errors";

/// `Deserialize`: the item the member's bytes describe, with the notices the
/// processor loop logged along the way.
pub(super) fn deserialize(data: &[u8], notices: &mut Vec<Notice>) -> Result<IarItem, LoadError> {
    let text = ascii_decode(data);
    let root = parse_document(&text).map_err(|error| LoadError::document(error.to_string()))?;
    if root.name != ROOT_ELEMENT {
        // The pin's message carries a line and a position its pull parser
        // computes; this port reports the failure without them.
        return Err(LoadError::document(format!(
            "Element '{ROOT_ELEMENT}' was not found."
        )));
    }
    let mut item = IarItem::blank(unix_now());
    let mut errors = 0u32;
    let mut state = Loop {
        item: &mut item,
        notices,
        errors: &mut errors,
    };
    match run_children(&root, &mut state) {
        // The tenth failure left the reader on a start tag, where the pin's
        // final `ReadEndElement` throws and the load fails.
        Abort::Structural => Err(LoadError::document(
            "The reader was left on a node type where ReadEndElement does not run.".to_string(),
        )),
        Abort::Content | Abort::None => Ok(item),
    }
}

/// Why the read stopped, when it stopped at the tenth failure.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Abort {
    None,
    /// The failed element's content was read; the item returns as parsed.
    Content,
    /// The failed element has child elements; the load fails.
    Structural,
}

/// What one element did to the read.
enum Outcome {
    /// Not in the table: skipped without a notice.
    Skip,
    /// Applied, or applied with a content failure the loop continues past.
    Done,
    /// The loop stopped at this element's end; siblings after it are dropped.
    Stopped,
    /// The tenth failure aborted the read.
    Aborted(Abort),
}

struct Loop<'a> {
    item: &'a mut IarItem,
    notices: &'a mut Vec<Notice>,
    errors: &'a mut u32,
}

/// The `while (xtr.NodeType != XmlNodeType.EndElement)` loop over one element
/// list.
fn run_children(root: &Element, state: &mut Loop) -> Abort {
    for child in root.elements() {
        match apply(child, state) {
            Outcome::Skip | Outcome::Done => {}
            Outcome::Stopped => return Abort::None,
            Outcome::Aborted(abort) => return abort,
        }
    }
    Abort::None
}

fn apply(el: &Element, state: &mut Loop) -> Outcome {
    let name = el.name.as_str();
    let Some(table) = processor(name) else {
        return Outcome::Skip;
    };
    // `Err(false)` is a content failure, `Err(true)` the child-element failure.
    match table(el, state.item) {
        Ok(()) => Outcome::Done,
        Err(structural) => {
            element_failure(state, name);
            if *state.errors == ERROR_LIMIT {
                state.notices.push(Notice::debug(ABORT_ERRORS));
                return Outcome::Aborted(if structural {
                    Abort::Structural
                } else {
                    Abort::Content
                });
            }
            if structural {
                // The pin's reader runs this element's own children through
                // the same table and stops at the element's end; a tenth
                // failure the children reach propagates out — the pin's
                // final `ReadEndElement` throws when the reader sits on the
                // failed child's start tag (a structural tenth fails the
                // load) and runs when it sits on an end tag (a content
                // tenth returns the partial item).
                return match run_children(el, state) {
                    Abort::None => Outcome::Stopped,
                    abort => Outcome::Aborted(abort),
                };
            }
            Outcome::Done
        }
    }
}

fn element_failure(state: &mut Loop, name: &str) {
    *state.errors += 1;
    state
        .notices
        .push(Notice::debug(format!("{ELEMENT_ERROR}{name} ")));
}

/// `Err(false)` is a content failure, `Err(true)` the child-element failure.
type Processor = fn(&Element, &mut IarItem) -> Result<(), bool>;

fn processor(name: &str) -> Option<Processor> {
    Some(match name {
        "Name" => process_name,
        "ID" => process_id,
        "InvType" => process_inv_type,
        "CreatorUUID" => process_creator_uuid,
        "CreatorID" => process_creator_id,
        "CreatorData" => process_creator_data,
        "CreationDate" => process_creation_date,
        "Owner" => process_owner,
        "Description" => process_description,
        "AssetType" => process_asset_type,
        "AssetID" => process_asset_id,
        "SaleType" => process_sale_type,
        "SalePrice" => process_sale_price,
        "BasePermissions" => process_base_permissions,
        "CurrentPermissions" => process_current_permissions,
        "EveryOnePermissions" => process_everyone_permissions,
        "NextPermissions" => process_next_permissions,
        "Flags" => process_flags,
        "GroupID" => process_group_id,
        "GroupOwned" => process_group_owned,
        _ => return None,
    })
}

/// `ReadElementContentAsString`: the element's direct text, untrimmed. Any
/// child element fails it.
fn string_content(el: &Element) -> Result<String, bool> {
    let mut text = String::new();
    for node in &el.children {
        match node {
            Node::Text(part) => text.push_str(part),
            Node::Element(_) => return Err(true),
        }
    }
    Ok(text)
}

/// `ReadElementContentAsInt`: the direct text parsed as an `Int32`. A child
/// element fails the read; text that is not a signed decimal in `Int32` range
/// fails it as a content error.
fn int_content(el: &Element) -> Result<i32, bool> {
    let text = string_content(el)?;
    dot_net_int(&text).ok_or(false)
}

/// `Int32.Parse` with the default styles: trimmed, an optional sign, ASCII
/// digits, and nothing else.
pub(super) fn dot_net_int(text: &str) -> Option<i32> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut value: i64 = 0;
    for byte in digits.bytes() {
        value = value * 10 + i64::from(byte - b'0');
        if value > 9_000_000_000 {
            // Past `Int32` range either way; the pin's parse overflows.
            return None;
        }
    }
    let signed = if negative { -value } else { value };
    i32::try_from(signed).ok()
}

/// `Util.ReadUUID`: the `Guid` or `UUID` child's text when that child comes
/// first, otherwise the element's own text. Any other first node, a child
/// element inside the uuid child, or content after it fails the read; garbage
/// and empties parse to the zero id instead.
fn read_uuid(el: &Element) -> Result<Uuid, bool> {
    let mut nodes = el.children.iter();
    match nodes.next() {
        Some(Node::Element(child)) => {
            if (child.name != "Guid" && child.name != "UUID")
                || child
                    .children
                    .iter()
                    .any(|node| matches!(node, Node::Element(_)))
            {
                return Err(true);
            }
            for following in nodes {
                match following {
                    Node::Text(part) if part.trim().is_empty() => {}
                    _ => return Err(true),
                }
            }
            Ok(crate::omv_uuid(&child.text()))
        }
        Some(Node::Text(_)) | None => {
            if el
                .children
                .iter()
                .any(|node| matches!(node, Node::Element(_)))
            {
                return Err(true);
            }
            Ok(crate::omv_uuid(&el.text()))
        }
    }
}

/// `Util.ReadBoolean`: the direct text lowercased, `true` or `1`.
fn read_bool(el: &Element) -> Result<bool, bool> {
    let text = string_content(el)?;
    let text = text.to_lowercase();
    Ok(text == "true" || text == "1")
}

fn process_name(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    // The `Name` setter keeps an empty string and a whitespace name as read.
    item.name = string_content(el)?;
    Ok(())
}

fn process_id(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.id = read_uuid(el)?;
    Ok(())
}

fn process_inv_type(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.inv_type = int_content(el)?;
    Ok(())
}

fn process_creator_uuid(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.creator_id = Some(string_content(el)?);
    Ok(())
}

/// `CreatorID` overrides an earlier `CreatorUUID`; both write the same field.
fn process_creator_id(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.creator_id = Some(string_content(el)?);
    Ok(())
}

fn process_creator_data(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.creator_data = string_content(el)?;
    Ok(())
}

fn process_creation_date(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.creation_date = int_content(el)?;
    Ok(())
}

fn process_owner(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.owner = read_uuid(el)?;
    Ok(())
}

fn process_description(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    // The `Description` setter nulls a whitespace-only value, which reads back
    // as the empty string.
    let text = string_content(el)?;
    item.description = if text.trim().is_empty() {
        String::new()
    } else {
        text
    };
    Ok(())
}

fn process_asset_type(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.asset_type = int_content(el)?;
    Ok(())
}

fn process_asset_id(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.asset_id = read_uuid(el)?;
    Ok(())
}

fn process_sale_type(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.sale_type = int_content(el)? as u8;
    Ok(())
}

fn process_sale_price(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.sale_price = int_content(el)?;
    Ok(())
}

fn process_base_permissions(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.base_permissions = int_content(el)? as u32;
    Ok(())
}

fn process_current_permissions(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.current_permissions = int_content(el)? as u32;
    Ok(())
}

fn process_everyone_permissions(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.everyone_permissions = int_content(el)? as u32;
    Ok(())
}

fn process_next_permissions(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.next_permissions = int_content(el)? as u32;
    Ok(())
}

fn process_flags(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.flags = int_content(el)? as u32;
    Ok(())
}

fn process_group_id(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.group_id = read_uuid(el)?;
    Ok(())
}

fn process_group_owned(el: &Element, item: &mut IarItem) -> Result<(), bool> {
    item.group_owned = read_bool(el)?;
    Ok(())
}

/// The id `UUID.TryParse` answers with, or `None` where it answers false. A
/// zero id parses; garbage does not. The ASCII-space trim and the 32/36 length
/// gate are `omv_uuid`'s, verified against the pinned DLL. The asset-path
/// analysis at `LoadAsset` 522 asks this and keeps the id, and
/// `InventoryItemBase.CreatorIdAsUuid` (95–105) is the same reading of an item's
/// creator text: the cache starts at the zero id, so a text that does not parse
/// leaves the zero id there and the map at 482 records the zero id.
pub(crate) fn uuid_parsed(text: &str) -> Option<Uuid> {
    let text = text.trim_matches(' ');
    if !matches!(text.len(), 32 | 36) {
        return None;
    }
    Uuid::parse_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iar::Level;

    fn item_of(xml: &str) -> Result<IarItem, LoadError> {
        deserialize(xml.as_bytes(), &mut Vec::new())
    }

    fn notices_of(xml: &str) -> Vec<(Level, String)> {
        let mut notices = Vec::new();
        let _ = deserialize(xml.as_bytes(), &mut notices);
        notices.into_iter().map(|n| (n.level, n.message)).collect()
    }

    #[test]
    fn a_full_item_reads_every_field() {
        let xml = "<InventoryItem><ID>aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1</ID>\
<Name>note</Name><InvType>3</InvType><CreatorUUID>ospa:n=First Last</CreatorUUID>\
<CreationDate>1700000000</CreationDate><Owner>dddddddd-dddd-4ddd-8ddd-dddddddddddd</Owner>\
<Description>desc</Description><AssetType>23</AssetType>\
<AssetID>bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbb2</AssetID><SaleType>1</SaleType>\
<SalePrice>10</SalePrice><BasePermissions>1</BasePermissions>\
<CurrentPermissions>2</CurrentPermissions><EveryOnePermissions>3</EveryOnePermissions>\
<NextPermissions>4</NextPermissions><Flags>7</Flags>\
<GroupID>cccccccc-cccc-4ccc-8ccc-cccccccccccc</GroupID><GroupOwned>true</GroupOwned>\
<CreatorData>data</CreatorData></InventoryItem>";
        let item = item_of(xml).unwrap();
        assert_eq!(
            item.id,
            Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1").unwrap()
        );
        assert_eq!(item.name, "note");
        assert_eq!(item.inv_type, 3);
        assert_eq!(item.creator_id.as_deref(), Some("ospa:n=First Last"));
        assert_eq!(item.creation_date, 1_700_000_000);
        assert_eq!(item.asset_type, 23);
        assert_eq!(item.sale_price, 10);
        assert_eq!(item.next_permissions, 4);
        assert_eq!(item.flags, 7);
        assert!(item.group_owned);
        assert_eq!(item.creator_data, "data");
        assert_eq!(item.description, "desc");
    }

    #[test]
    fn creator_id_overrides_creator_uuid_in_document_order() {
        let xml = "<InventoryItem><CreatorUUID>first</CreatorUUID><CreatorID>second</CreatorID></InventoryItem>";
        assert_eq!(item_of(xml).unwrap().creator_id.as_deref(), Some("second"));
        let xml = "<InventoryItem><CreatorID>second</CreatorID><CreatorUUID>first</CreatorUUID></InventoryItem>";
        assert_eq!(item_of(xml).unwrap().creator_id.as_deref(), Some("first"));
    }

    #[test]
    fn missing_creator_stays_null_and_creation_date_defaults_to_now() {
        let item = item_of("<InventoryItem><Name>n</Name></InventoryItem>").unwrap();
        assert_eq!(item.creator_id, None);
        assert_eq!(item.creator_data, "");
        let now = unix_now() as i64;
        assert!((item.creation_date as i64 - now).abs() <= 5);
    }

    #[test]
    fn a_bad_content_value_keeps_its_default_and_logs_one_notice() {
        let notices =
            notices_of("<InventoryItem><InvType>abc</InvType><Name>kept</Name></InventoryItem>");
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].0, Level::Debug);
        assert_eq!(
            notices[0].1,
            "[ExternalRepresentationUtils]: Error while parsing element InvType "
        );
        let item =
            item_of("<InventoryItem><InvType>abc</InvType><Name>kept</Name></InventoryItem>")
                .unwrap();
        assert_eq!(item.inv_type, 0);
        assert_eq!(item.name, "kept");
    }

    #[test]
    fn unsigned_fields_wrap_a_negative_and_reject_an_overflow() {
        let item = item_of("<InventoryItem><Flags>-1</Flags></InventoryItem>").unwrap();
        assert_eq!(item.flags, u32::MAX);
        let item = item_of("<InventoryItem><SaleType>300</SaleType></InventoryItem>").unwrap();
        // `(byte)300` wraps to 44.
        assert_eq!(item.sale_type, 44);
        // The parse itself overflows: a content failure keeps the default.
        let notices = notices_of(
            "<InventoryItem><BasePermissions>4294967295</BasePermissions></InventoryItem>",
        );
        assert_eq!(notices.len(), 1);
        assert_eq!(
            item_of("<InventoryItem><BasePermissions>4294967295</BasePermissions></InventoryItem>")
                .unwrap()
                .base_permissions,
            0
        );
    }

    #[test]
    fn ten_failures_abort_with_the_pin_line() {
        let mut xml = String::from("<InventoryItem>");
        for index in 0..12 {
            xml.push_str(&format!("<InvType>bad{index}</InvType>"));
        }
        xml.push_str("<Name>after</Name></InventoryItem>");
        let notices = notices_of(&xml);
        // Ten element lines and the abort line; the eleventh and twelfth never
        // run, and the sibling after them is dropped with the loop stopped.
        assert_eq!(notices.len(), 11);
        assert_eq!(notices[10].1, ABORT_ERRORS);
        let item = item_of(&xml).unwrap();
        assert_eq!(item.name, "");
    }

    #[test]
    fn a_child_element_stops_the_loop_at_the_element_end() {
        // The pin runs the failed element's own children through the table and
        // then stops at its end: the nested Description is read and every
        // sibling after the Name is dropped.
        let xml = "<InventoryItem><Name><Description>deep</Description></Name>\
<Flags>7</Flags></InventoryItem>";
        let notices = notices_of(xml);
        assert_eq!(notices.len(), 1);
        assert!(notices[0].1.ends_with("element Name "));
        let item = item_of(xml).unwrap();
        assert_eq!(item.name, "");
        assert_eq!(item.description, "deep");
        assert_eq!(item.flags, 0);
    }

    #[test]
    fn a_tenth_structural_failure_fails_the_load() {
        // Nine content failures then one element with a child: the reader is
        // left on a start tag where the pin's final `ReadEndElement` throws.
        let mut xml = String::from("<InventoryItem>");
        for index in 0..9 {
            xml.push_str(&format!("<InvType>bad{index}</InvType>"));
        }
        xml.push_str("<Name><G/></Name></InventoryItem>");
        let result = item_of(&xml);
        assert!(result.is_err());
        let notices = notices_of(&xml);
        assert_eq!(notices.len(), 11);
        assert_eq!(notices[10].1, ABORT_ERRORS);
    }

    /// The traversal descends only into a structurally failed element, and
    /// every descent is one failure, so the pin's tenth-failure abort bounds
    /// its recursion depth however deep the member nests. 200 levels of nested
    /// `<Name>` is 2,604 bytes of member and ten frames of recursion.
    #[test]
    fn nested_element_failures_stop_at_the_tenth_failure() {
        let inner = "<Name>".repeat(200) + "deep" + &"</Name>".repeat(200);
        let xml = format!("<InventoryItem>{inner}</InventoryItem>");
        let error = item_of(&xml).expect_err("the traversal ran past the tenth failure");
        assert_eq!(
            error.message,
            "The reader was left on a node type where ReadEndElement does not run."
        );
        let notices = notices_of(&xml);
        assert_eq!(notices.len(), 11);
        assert_eq!(notices[10].1, ABORT_ERRORS);
    }

    /// `llsd.xml-depth` (256, hard, `ferroan-llsd`'s own test) is what stops a
    /// member of tens of thousands of levels, so the traversal above never sees
    /// one and no member can drive deep recursion here. 256 levels of `<Name>`
    /// is 3,328 bytes, not the few hundred kilobytes a depth count would be
    /// needed for; past the bound the parse refuses before any element runs.
    #[test]
    fn a_member_nesting_past_the_parse_bound_refuses_before_the_traversal() {
        let inner = "<Name>".repeat(600) + "deep" + &"</Name>".repeat(600);
        let xml = format!("<InventoryItem>{inner}</InventoryItem>");
        let error = item_of(&xml).expect_err("a 600-level member parsed");
        assert!(
            error.message.starts_with("elements nested too deeply"),
            "{}",
            error.message
        );
        // The traversal's own bound is untouched by it: no element line was
        // logged, because the parse refused first.
        assert!(notices_of(&xml).is_empty());
    }

    #[test]
    fn a_uuid_element_reads_its_guid_uuid_or_text_form() {
        let id = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1";
        let plain = format!("<InventoryItem><ID>{id}</ID></InventoryItem>");
        assert_eq!(item_of(&plain).unwrap().id, Uuid::parse_str(id).unwrap());
        let guid = format!("<InventoryItem><ID><Guid>{id}</Guid></ID></InventoryItem>");
        assert_eq!(item_of(&guid).unwrap().id, Uuid::parse_str(id).unwrap());
        let nested = format!("<InventoryItem><ID><UUID>{id}</UUID> </ID></InventoryItem>");
        assert_eq!(item_of(&nested).unwrap().id, Uuid::parse_str(id).unwrap());
        // Another element, trailing content, or a nested structure fails the
        // read of the element and stops the loop.
        let other = "<InventoryItem><ID><Foo>x</Foo></ID><Name>after</Name></InventoryItem>";
        assert_eq!(notices_of(other).len(), 1);
        assert_eq!(item_of(other).unwrap().name, "");
        let nested_inner = "<InventoryItem><ID><Guid><Foo>x</Foo></Guid></ID></InventoryItem>";
        assert_eq!(notices_of(nested_inner).len(), 1);
    }

    #[test]
    fn garbage_uuids_read_as_the_zero_id_without_a_notice() {
        let item = item_of("<InventoryItem><ID>not-a-uuid</ID></InventoryItem>").unwrap();
        assert_eq!(item.id, Uuid::nil());
        let notices = notices_of("<InventoryItem><ID>not-a-uuid</ID></InventoryItem>");
        assert!(notices.is_empty());
        let item =
            item_of("<InventoryItem><ID>aaaaaaaaaaaa4aaa8aaaaaaaaaaaaaa1</ID></InventoryItem>")
                .unwrap();
        assert_eq!(
            item.id,
            Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1").unwrap()
        );
    }

    #[test]
    fn the_bool_reader_needs_the_exact_lowered_text() {
        assert!(
            item_of("<InventoryItem><GroupOwned>TRUE</GroupOwned></InventoryItem>")
                .unwrap()
                .group_owned
        );
        assert!(
            !item_of("<InventoryItem><GroupOwned> true </GroupOwned></InventoryItem>")
                .unwrap()
                .group_owned
        );
        assert!(
            !item_of("<InventoryItem><GroupOwned></GroupOwned></InventoryItem>")
                .unwrap()
                .group_owned
        );
    }

    #[test]
    fn a_whitespace_description_reads_empty_and_a_name_keeps_its_spaces() {
        let item = item_of(
            "<InventoryItem><Name>  n  </Name><Description>   </Description></InventoryItem>",
        )
        .unwrap();
        assert_eq!(item.name, "  n  ");
        assert_eq!(item.description, "");
    }

    #[test]
    fn malformed_and_trailing_documents_fail_the_read() {
        assert!(item_of("<InventoryItem><Name>ab").is_err());
        assert!(item_of("").is_err());
        assert!(item_of("<Other/>").is_err());
        assert!(item_of("<InventoryItem><Name>n</Name></InventoryItem>junk").is_err());
        // Bytes at or above 0x80 read as '?', as `Encoding.ASCII.GetString` does.
        let mut bytes = b"<InventoryItem><Name>a".to_vec();
        bytes.push(0xC3);
        bytes.push(0xA9);
        bytes.extend_from_slice(b"b</Name></InventoryItem>");
        let item = deserialize(&bytes, &mut Vec::new()).unwrap();
        assert_eq!(item.name, "a??b");
    }

    #[test]
    fn dot_net_int_matches_the_parse_rules() {
        assert_eq!(dot_net_int(" 5 "), Some(5));
        assert_eq!(dot_net_int("+7"), Some(7));
        assert_eq!(dot_net_int("-0"), Some(0));
        assert_eq!(dot_net_int("2147483647"), Some(i32::MAX));
        assert_eq!(dot_net_int("-2147483648"), Some(i32::MIN));
        assert_eq!(dot_net_int("2147483648"), None);
        assert_eq!(dot_net_int("-2147483649"), None);
        assert_eq!(dot_net_int(""), None);
        assert_eq!(dot_net_int("   "), None);
        assert_eq!(dot_net_int("0x5"), None);
        assert_eq!(dot_net_int("5.0"), None);
        assert_eq!(dot_net_int("5 6"), None);
    }

    #[test]
    fn uuid_parsed_accepts_the_try_parse_forms() {
        let hyphenated = Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1").unwrap();
        assert_eq!(
            uuid_parsed("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1"),
            Some(hyphenated)
        );
        assert_eq!(
            uuid_parsed("aaaaaaaaaaaa4aaa8aaaaaaaaaaaaaa1"),
            Some(hyphenated)
        );
        assert_eq!(
            uuid_parsed("  aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1  "),
            Some(hyphenated)
        );
        assert_eq!(
            uuid_parsed("00000000-0000-0000-0000-000000000000"),
            Some(Uuid::nil())
        );
        assert_eq!(uuid_parsed("not-a-uuid"), None);
        assert_eq!(uuid_parsed("{aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1}"), None);
        assert_eq!(uuid_parsed("aaaaaaaa\taaaa-4aaa-8aaa-aaaaaaaaaaa1"), None);
        assert_eq!(uuid_parsed(""), None);
    }
}
