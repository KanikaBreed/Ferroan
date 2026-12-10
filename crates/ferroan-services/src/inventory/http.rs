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
//   Source/OpenSim.Server.Handlers/Inventory/XInventoryInConnector.cs
//     (the dispatcher 101-181, FailureResult/SuccessResult/BoolResult
//      202-232, HandleGetInventorySkeleton 252, HandleGetRootFolder 280,
//      HandleGetFolderForType 296, HandleGetFolderContent 313,
//      HandleGetMultipleFoldersContent 356, HandleGetFolderItems 420,
//      HandleGetItem 603, HandleGetMultipleItems 622, HandleGetFolder 661,
//      HandleGetActiveGestures 680, HandleGetAssetPermissions 705,
//      EncodeFolder 722, EncodeItem 736; the writes: HandleCreateUserInventory
//      234, HandleAddFolder 448, HandleUpdateFolder 458, HandleMoveFolder
//      468, HandleDeleteFolders 485, HandlePurgeFolder 513, HandleAddItem
//      525, HandleUpdateItem 535, HandleMoveItems 545, HandleDeleteItems
//      583, BuildFolder 772 and BuildItem 786)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `POST /xinventory`, the pin's `XInventoryConnectorPostHandler`: the eleven
//! reads (P1.5d) and the ten writes (P1.5e).
//!
//! The body is trimmed and parsed as a query string, as
//! [`parse_query_string`](ferroan_http::parse_query_string) does. A missing
//! `METHOD`, a method the switch does not list, a key a method reads without
//! checking and an exception from the service all answer the same Failure
//! document, because C#'s `switch` falls through to `FailureResult()` and its
//! `catch` does too.
//!
//! The writes answer `BoolResult`, the indented document with `RESULT` true
//! or false — except `CREATEUSERINVENTORY`, which answers the compact
//! `BuildXmlResponse` document with the string `"True"` or `"False"`, as
//! `HandleCreateUserInventory` (234–250) builds it. Their fields are read the
//! way the pin reads them: `BuildFolder` and `BuildItem` (772–816) take the
//! uuid fields with the `UUID(string)` constructor, which throws on a value
//! that is not UUID text and so answers Failure, and the numbers with
//! `short.Parse`, `ushort.Parse`, `int.Parse`, `uint.Parse`, `byte.Parse` and
//! `bool.Parse`, each of which throws on a value it refuses; `ExperienceID`
//! is the one optional read, a `UUID.TryParse` that leaves the zero UUID when
//! the key is absent or its value does not parse. `MOVEFOLDER`,
//! `DELETEFOLDERS`, `PURGEFOLDER` and `DELETEITEMS` read their uuids with
//! `UUID.TryParse` instead, a value that does not parse becoming the zero
//! UUID, and `DELETEFOLDERS`, `MOVEITEMS` and `DELETEITEMS` take their lists
//! as `List<string>` casts, so a plain key — a string — is the
//! `InvalidCastException` the `catch` answers Failure for.
//!
//! The read methods answer `BuildXmlResponse`, compact, with one
//! `folder_<i>`/`item_<i>` element per row and the `type="List"` attribute on
//! every dictionary. `FailureResult` answers `DocToBytes`, indented, with a
//! `RESULT` element. A request that carries `X-SecondLife-Shard` is 403
//! `text/plain` with an empty body unless the section allows script requests,
//! because `ServiceAuth.Create` adds `DisallowLlHttpRequest` unless
//! `AllowllHTTPRequestIn` is true, as for `POST /assets` and `POST /friends`.
//!
//! Three bounds are Ferroan's, each with a `docs/LIMITS.md` row and a
//! ferroan-diag readout: the body (`http.query-bytes`, the same cap the other
//! service forms carry), the id count of the two multi-id reads
//! (`inventory.multi-ids`: `COUNT` sizes the pin's `UUID[]` allocation and its
//! zero tail, and `GETMULTIPLEITEMS` has no `COUNT`), and the rows a reply
//! carries (`inventory.reply-rows`, which the per-read store bounds do not
//! cover once one request reads several folders). The pin caps none of the
//! three.

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, build_xml_response, parse_query_string};
use uuid::Uuid;

use crate::dotnet::{
    parse_bool, parse_byte, parse_i16, parse_i32, parse_u16, parse_u32, parse_uuid, parse_uuid_ctor,
};

use super::service::{
    CollectionView, FolderBase, FolderView, InventoryService, ItemBase, ItemView,
};

/// Ids one multi-id read may carry (`inventory.multi-ids`): `COUNT` for
/// `GETMULTIPLEFOLDERSCONTENT`, which sizes the pin's `UUID[]` and its zero
/// tail, and the `ITEMS` list of `GETMULTIPLEITEMS`, which has no `COUNT`.
/// Far above the batches a viewer or the region connector asks for; the pin
/// allocates `COUNT` uuids and answers no cap.
pub const MAX_MULTI_IDS: usize = 4096;

/// The folder and item rows one reply may carry (`inventory.reply-rows`),
/// counted across every read the request performs and over the rows a repeated
/// `F_<id>` key discards. The store's `inventory.rows` bounds one read, so a
/// reply built from a single read is bounded by the store alone and carries no
/// guard here: `GETROOTFOLDER` and `GETFOLDERFORTYPE` answer one folder,
/// `GETITEM` and `GETFOLDER` one row, and `GETINVENTORYSKELETON`,
/// `GETFOLDERITEMS` and `GETACTIVEGESTURES` one result set, while
/// `GETMULTIPLEITEMS` is bounded by `MAX_MULTI_IDS` before it fetches. This
/// guard sits on the two replies built from more than one read, where the
/// rows can pass one read's cap: `GETFOLDERCONTENT`, which sums a folder's
/// children and its items, and `GETMULTIPLEFOLDERSCONTENT`, which streams up to
/// `MAX_MULTI_IDS` collections. It refuses past the same count `inventory.rows`
/// does.
pub const MAX_REPLY_ROWS: usize = 100_000;

/// `Util.DocToBytes` of `BoolResult(false)`: the Failure document, indented,
/// with a `RESULT` element and nothing else. `SuccessResult` is the same with
/// `True`, the answer the ten write methods give when the service answers
/// true.
pub const FAILURE_XML: &[u8] =
    b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <RESULT>False</RESULT>\n</ServerResponse>";

/// `Util.DocToBytes` of `BoolResult(true)`: the Success document, the
/// Failure's with `True` in the `RESULT` element.
pub const SUCCESS_XML: &[u8] =
    b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <RESULT>True</RESULT>\n</ServerResponse>";

#[derive(Clone)]
pub struct InventoryHttp {
    service: Arc<InventoryService>,
    reject_shard_header: bool,
}

impl InventoryHttp {
    pub fn new(service: InventoryService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &InventoryService {
        &self.service
    }

    pub fn pool_occupancy(&self) -> (u32, u32) {
        self.service.store().pool_occupancy()
    }

    /// A handle that closes the service's pool after the service has moved
    /// into its router.
    pub fn closer(&self) -> ferroan_db::PoolCloser {
        self.service.store().closer()
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/xinventory", post(post_xinventory))
            .with_state(self)
    }
}

async fn post_xinventory(
    State(http): State<InventoryHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if http.reject_shard_header && headers.contains_key("X-SecondLife-Shard") {
        return (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "text/plain")],
            Vec::<u8>::new(),
        )
            .into_response();
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_QUERY_BYTES).await else {
        ferroan_diag::refuse(
            ferroan_diag::HTTP_QUERY_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_QUERY_BYTES as u64,
            MAX_QUERY_BYTES as u64 + 1,
            "inventory",
        );
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    // The pin reads the stream with a `StreamReader`, which drops a leading
    // UTF-8 byte order mark and replaces invalid UTF-8 with U+FFFD, as this
    // does. The same reader takes a UTF-16 or UTF-32 mark as the encoding,
    // which this does not: a body arriving in one of those keeps its mark's
    // bytes here and reads as UTF-8 with U+FFFD in their place.
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes));
    let reply = match parse_query_string(text.trim()) {
        Ok(fields) => dispatch(&http.service, &fields).await,
        Err(_) => None,
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml")],
        reply.unwrap_or_else(|| FAILURE_XML.to_vec()),
    )
        .into_response()
}

/// The handler's `ProcessRequest`. A method it does not know, a body it cannot
/// parse, a key a method reads without checking and an exception from the
/// service all answer the same Failure document, because C#'s `switch` falls
/// through to it and its `catch` does too.
async fn dispatch(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let Field::Str(method) = request.get("METHOD")? else {
        return None;
    };
    match method.as_str() {
        "CREATEUSERINVENTORY" => create_user_inventory(service, request).await,
        "GETINVENTORYSKELETON" => get_inventory_skeleton(service, request).await,
        "GETROOTFOLDER" => get_root_folder(service, request).await,
        "GETFOLDERFORTYPE" => get_folder_for_type(service, request).await,
        "GETFOLDERCONTENT" => get_folder_content(service, request).await,
        "GETMULTIPLEFOLDERSCONTENT" => get_multiple_folders_content(service, request).await,
        "GETFOLDERITEMS" => get_folder_items(service, request).await,
        "ADDFOLDER" => add_folder(service, request).await,
        "UPDATEFOLDER" => update_folder(service, request).await,
        "MOVEFOLDER" => move_folder(service, request).await,
        "DELETEFOLDERS" => delete_folders(service, request).await,
        "PURGEFOLDER" => purge_folder(service, request).await,
        "ADDITEM" => add_item(service, request).await,
        "UPDATEITEM" => update_item(service, request).await,
        "MOVEITEMS" => move_items(service, request).await,
        "DELETEITEMS" => delete_items(service, request).await,
        "GETITEM" => get_item(service, request).await,
        "GETMULTIPLEITEMS" => get_multiple_items(service, request).await,
        "GETFOLDER" => get_folder(service, request).await,
        "GETACTIVEGESTURES" => get_active_gestures(service, request).await,
        "GETASSETPERMISSIONS" => get_asset_permissions(service, request).await,
        _ => None,
    }
}

/// `HandleGetInventorySkeleton` (252). The principal is required and is read
/// with the `UUID` constructor, which throws on a value that is not UUID text,
/// so both a missing key and a bad value answer Failure; the `TryParse` methods
/// below read a bad value as the zero UUID instead.
async fn get_inventory_skeleton(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let field = request.get("PRINCIPAL")?;
    let principal = parse_uuid(&field_text(field)?)?;
    let folders = service.get_inventory_skeleton(principal).await.ok()?;
    let mut skeleton = FieldMap::new();
    if let Some(folders) = folders {
        for (index, folder) in folders.iter().enumerate() {
            skeleton.insert(format!("folder_{index}"), Field::Map(encode_folder(folder)));
        }
    }
    let mut result = FieldMap::new();
    result.insert("FOLDERS".into(), Field::Map(skeleton));
    build(&result)
}

/// `HandleGetRootFolder` (280): the principal is required, and a value that is
/// not UUID text reads as the zero UUID.
async fn get_root_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let root = service.get_root_folder(principal).await.ok()?;
    let mut result = FieldMap::new();
    if let Some(root) = root {
        result.insert("folder".into(), Field::Map(encode_folder(&root)));
    }
    build(&result)
}

/// `HandleGetFolderForType` (296): the principal and the type are required, and
/// a type that does not parse as an `Int32` reads as 0, which is not
/// `FolderType.Root`, so the read looks for a folder of type 0. A type that
/// does parse is narrowed to that `sbyte` enum before the read, as
/// `parse_folder_type` below records and the fixture pins.
async fn get_folder_for_type(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let kind = parse_folder_type(&required_text(request, "TYPE")?);
    let folder = service.get_folder_for_type(principal, kind).await.ok()?;
    let mut result = FieldMap::new();
    if let Some(folder) = folder {
        result.insert("folder".into(), Field::Map(encode_folder(&folder)));
    }
    build(&result)
}

/// `Int32.TryParse` of `TYPE` and then the handler's `(FolderType)type`
/// (`XInventoryInConnector.cs` 302-303), as the value the service compares and
/// queries.
///
/// `FolderType` is declared over `sbyte`, and that is measured rather than
/// read: the package `UtopiaSkye.OpenMetaverse.Types` 1.2.9, which the pin's
/// `Directory.Build.props` 31 adds to every project, declares it with the
/// underlying type `System.SByte` and `Root` = 8, on that assembly and on
/// .NET 10.0.114, the runtime the oracle builds against. So the cast truncates
/// to 8 bits, and `GetSystemFolderForType` sign-extends it again where it
/// compares against `FolderType.Root` (415) and turns it back into text (420).
/// The pin compiles unchecked — no `CheckForOverflowUnderflow` in its
/// `Directory.Build.props` — so `TYPE=264` and `TYPE=-248` are
/// `FolderType.Root` and answer the root folder without a query, while
/// `TYPE=255` is `FolderType.None`, which the service queries as `-1`.
///
/// Rust's `as` cast truncates and wraps the same way, and `-C
/// overflow-checks=on` leaves it alone: an `as` cast is not an arithmetic
/// operation, so no profile of this crate turns it into a panic.
/// `fixtures/inventory/service.json` records the pin's answer for each of
/// those three values and `tests/inventory_service.rs` replays it.
fn parse_folder_type(text: &str) -> i32 {
    i32::from(parse_i32(text).unwrap_or(0) as i8)
}

/// `HandleGetFolderContent` (313): the principal and the folder are required,
/// and either reads as the zero UUID when it is not UUID text. The collection
/// answers `FID`, `VERSION`, `FOLDERS` and `ITEMS`; it carries no `OWNER`,
/// which the multiple-folders form does.
async fn get_folder_content(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let folder = required_uuid(request, "FOLDER")?;
    let collection = service.get_folder_content(principal, folder).await.ok()?;
    reply_rows(collection.folders.len() + collection.items.len())?;
    let mut result = FieldMap::new();
    result.insert("FID".into(), Field::Str(collection.folder_id.to_string()));
    result.insert("VERSION".into(), Field::Str(collection.version.to_string()));
    result.insert(
        "FOLDERS".into(),
        Field::Map(encode_folders(&collection.folders)),
    );
    result.insert("ITEMS".into(), Field::Map(encode_items(&collection.items)));
    build(&result)
}

/// `HandleGetMultipleFoldersContent` (356). `COUNT` sizes the pin's `UUID[]`;
/// an id that does not parse leaves its slot at the zero UUID and takes no
/// part in the bounds below, and a parseable id past `COUNT` throws the
/// `IndexOutOfRangeException` the catch answers Failure for. Fewer ids than
/// `COUNT` leave the zero UUIDs, whose content the pin fetches and answers
/// under `F_00000000-0000-0000-0000-000000000000`, a repeated key overwriting
/// the one before it.
async fn get_multiple_folders_content(
    service: &InventoryService,
    request: &FieldMap,
) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let folder_text = required_text(request, "FOLDERS")?;
    let count = parse_i32(&required_text(request, "COUNT")?).unwrap_or(0);
    // `new UUID[count]` throws on a negative count, and Ferroan refuses a
    // count past its bound before it allocates or fetches, where the pin would
    // allocate `count` uuids and run `count` reads.
    if count < 0 {
        return None;
    }
    if count as usize > MAX_MULTI_IDS {
        ferroan_diag::refuse(
            ferroan_diag::INVENTORY_MULTI_IDS,
            ferroan_diag::Kind::Hard,
            MAX_MULTI_IDS as u64,
            count as u64,
            "inventory",
        );
        return None;
    }
    let mut fids = vec![Uuid::nil(); count as usize];
    // The pin's counter advances over every id, one that parses or not, and
    // writes `fids[i]` only for one that does; `enumerate` is that counter.
    for (index, id) in folder_text.split(',').enumerate() {
        if let Some(fid) = parse_uuid(id) {
            if index >= fids.len() {
                // The pin writes `fids[index]` past the end of the array.
                return None;
            }
            fids[index] = fid;
        }
    }
    // The pin's `GetMultipleFoldersContent` (`XInventoryService.cs` 480-487)
    // loops `GetFolderContent` over the ids and returns the whole array, and
    // the handler builds the reply from all of it. Ferroan fetches one folder at
    // a time and keeps the running row total, so `inventory.reply-rows` refuses
    // before the next folder's reads instead of after the pin's whole array is
    // materialised. Under the bound the collections, their order and the bytes
    // are the same; over it, the refusal is the same Failure document. The
    // per-folder read is the one the C# service method loops, one per slot and
    // not one per distinct id, so what the bound limits is the size of a reply
    // and not the work a body of repeated `F_<id>` keys costs: a repeated key's
    // later entry adds nothing to the total, so the total stays where the first
    // one left it and the reads go on.
    let mut result_set = FieldMap::new();
    // The rows each key's entry carries, so a repeated key's earlier entry is
    // taken out of the running total when the later one overwrites it. The
    // subtraction saturates: when the later entry carries fewer rows the total
    // keeps the earlier one's count instead of falling, so it is an upper bound
    // on what the reply carries in that case, which is what `docs/LIMITS.md`'s
    // row now says. `kept >= old` does hold — inductively over the inserts,
    // since a key whose rows fall leaves the total at or above the value it
    // replaces — so
    // the exact form is available; the saturating one only ever refuses earlier,
    // and the two reads of one key are sequential in a single request, so the
    // difference needs a write between them.
    let mut rows_by_key: HashMap<String, usize> = HashMap::new();
    let mut kept = 0usize;
    for (index, fid) in fids.iter().enumerate() {
        let collection = service.get_folder_content(principal, *fid).await.ok()?;
        let key = format!("F_{}", fids[index]);
        let rows = collection.folders.len() + collection.items.len();
        kept += rows.saturating_sub(rows_by_key.insert(key.clone(), rows).unwrap_or(0));
        if kept > MAX_REPLY_ROWS {
            ferroan_diag::refuse(
                ferroan_diag::INVENTORY_REPLY_ROWS,
                ferroan_diag::Kind::Hard,
                MAX_REPLY_ROWS as u64,
                kept as u64,
                "inventory",
            );
            return None;
        }
        result_set.insert(key, Field::Map(encode_collection(&collection)));
    }
    build(&result_set)
}

/// `HandleGetFolderItems` (420): the principal and the folder are required, and
/// either reads as the zero UUID when it is not UUID text. The items answer
/// `ITEMS` always, empty included.
async fn get_folder_items(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let folder = required_uuid(request, "FOLDER")?;
    let items = service.get_folder_items(principal, folder).await.ok()?;
    let mut result = FieldMap::new();
    result.insert("ITEMS".into(), Field::Map(encode_items(&items)));
    build(&result)
}

/// `HandleGetItem` (603): the id is required, and the principal is optional —
/// absent or not UUID text, it reads as the zero UUID, which the service does
/// not read anyway.
async fn get_item(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let id = required_uuid(request, "ID")?;
    let user = optional_uuid(request, "PRINCIPAL");
    let item = service.get_item(user, id).await.ok()?;
    let mut result = FieldMap::new();
    if let Some(item) = item {
        result.insert("item".into(), Field::Map(encode_item(&item)));
    }
    build(&result)
}

/// `HandleGetMultipleItems` (622). A principal that is not UUID text answers
/// the empty result set and not Failure, which a missing key does; an empty
/// `ITEMS` answers the empty result set too. Every id, parsed or not, takes a
/// slot, and a missing item answers `NULL` in its place.
async fn get_multiple_items(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal_field = request.get("PRINCIPAL")?;
    let principal = match parse_uuid(&field_text(principal_field)?) {
        Some(principal) => principal,
        None => return build(&FieldMap::new()),
    };
    let item_text = required_text(request, "ITEMS")?;
    if item_text.is_empty() {
        return build(&FieldMap::new());
    }
    // The list is counted before anything is collected from it. A body at the
    // `http.query-bytes` cap carries some 500,000 comma-separated parts, and
    // collecting them first would allocate that many entries before the bound
    // refused, which is what `docs/LIMITS.md` says this bound does not do; the
    // `COUNT` path above refuses before its `vec![Uuid::nil(); count]` for the
    // same reason. Counting is one pass over text the HTTP limit already bounds
    // and allocates nothing, and it keeps the readout's observed value the length
    // the request carried rather than a capped one.
    let parts = item_text.split(',').count();
    if parts > MAX_MULTI_IDS {
        ferroan_diag::refuse(
            ferroan_diag::INVENTORY_MULTI_IDS,
            ferroan_diag::Kind::Hard,
            MAX_MULTI_IDS as u64,
            parts as u64,
            "inventory",
        );
        return None;
    }
    let ids: Vec<&str> = item_text.split(',').collect();
    let fids: Vec<Uuid> = ids
        .iter()
        .map(|id| parse_uuid(id).unwrap_or(Uuid::nil()))
        .collect();
    let items = service.get_multiple_items(principal, &fids).await.ok()?;
    let mut result_set = FieldMap::new();
    for (index, item) in items.iter().enumerate() {
        match item {
            Some(item) => {
                result_set.insert(format!("item_{index}"), Field::Map(encode_item(item)));
            }
            None => {
                result_set.insert(format!("item_{index}"), Field::Str("NULL".to_string()));
            }
        }
    }
    build(&result_set)
}

/// `HandleGetFolder` (661), as `HandleGetItem` is: the id is required and the
/// principal optional.
async fn get_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let id = required_uuid(request, "ID")?;
    let user = optional_uuid(request, "PRINCIPAL");
    let folder = service.get_folder(user, id).await.ok()?;
    let mut result = FieldMap::new();
    if let Some(folder) = folder {
        result.insert("folder".into(), Field::Map(encode_folder(&folder)));
    }
    build(&result)
}

/// `HandleGetActiveGestures` (680): the principal is required and reads as the
/// zero UUID when it is not UUID text. The gestures answer `ITEMS` always.
async fn get_active_gestures(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let gestures = service.get_active_gestures(principal).await.ok()?;
    let mut result = FieldMap::new();
    result.insert("ITEMS".into(), Field::Map(encode_items(&gestures)));
    build(&result)
}

/// `HandleGetAssetPermissions` (705): the principal and the asset are required,
/// and either reads as the zero UUID when it is not UUID text. The permissions
/// answer `RESULT` as the number's text, zero included.
async fn get_asset_permissions(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = required_uuid(request, "PRINCIPAL")?;
    let asset = required_uuid(request, "ASSET")?;
    let permissions = service.get_asset_permissions(principal, asset).await.ok()?;
    let mut result = FieldMap::new();
    result.insert("RESULT".into(), Field::Str(permissions.to_string()));
    build(&result)
}

// ---- the writes (P1.5e) ----

/// `BoolResult` of the service's answer: the Success or the Failure document.
fn bool_result(value: bool) -> Vec<u8> {
    if value {
        SUCCESS_XML.to_vec()
    } else {
        FAILURE_XML.to_vec()
    }
}

/// `HandleCreateUserInventory` (234–250): the principal is required and is
/// read with the `UUID(string)` constructor, which throws on a value that is
/// not UUID text, so a missing key and a bad value both answer Failure. The
/// reply is the compact `BuildXmlResponse` document with the string `"True"`
/// or `"False"` — the service's bool's `ToString()` — and not `BoolResult`.
async fn create_user_inventory(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let field = request.get("PRINCIPAL")?;
    let principal = parse_uuid_ctor(&field_text(field)?)?;
    let created = service.create_user_inventory(principal).await.ok()?;
    let mut result = FieldMap::new();
    result.insert(
        "RESULT".into(),
        Field::Str(if created { "True" } else { "False" }.to_string()),
    );
    build(&result)
}

/// `BuildFolder` (772–784): the six fields in the pin's read order, each a
/// throw when the key is absent or its value does not parse, so the first
/// one that does not answers Failure. The uuids go through the
/// `UUID(string)` constructor and `Type` and `Version` through `short.Parse`
/// and `ushort.Parse`; `Name` is the text, whose setter stores an empty name
/// as the empty name.
fn build_folder(request: &FieldMap) -> Option<FolderBase> {
    Some(FolderBase {
        parent_id: parse_uuid_ctor(&required_text(request, "ParentID")?)?,
        kind: parse_i16(&required_text(request, "Type")?)?,
        version: parse_u16(&required_text(request, "Version")?)?,
        name: required_text(request, "Name")?,
        owner: parse_uuid_ctor(&required_text(request, "Owner")?)?,
        id: parse_uuid_ctor(&required_text(request, "ID")?)?,
    })
}

/// `HandleAddFolder` (448–456) and `HandleUpdateFolder` (458–466): the built
/// folder to the service, and its answer to `BoolResult`.
async fn add_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let folder = build_folder(request)?;
    let added = service.add_folder(&folder).await.ok()?;
    Some(bool_result(added))
}

async fn update_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let folder = build_folder(request)?;
    let updated = service.update_folder(&folder).await.ok()?;
    Some(bool_result(updated))
}

/// `HandleMoveFolder` (468–483): the three keys are required, and each is
/// read with `UUID.TryParse` — absent is Failure through the key, and a value
/// that does not parse is the zero UUID. The folder the pin builds carries
/// the id, the principal as its owner and the parent, with an empty name and
/// the default type and version, which the service's `MoveFolder` does not
/// read.
async fn move_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let parent_id = parse_uuid(&required_text(request, "ParentID")?).unwrap_or_else(Uuid::nil);
    let id = parse_uuid(&required_text(request, "ID")?).unwrap_or_else(Uuid::nil);
    let principal = parse_uuid(&required_text(request, "PRINCIPAL")?).unwrap_or_else(Uuid::nil);
    let folder = FolderBase {
        parent_id,
        kind: 0,
        version: 0,
        name: String::new(),
        owner: principal,
        id,
    };
    let moved = service.move_folder(&folder).await.ok()?;
    Some(bool_result(moved))
}

/// `HandleDeleteFolders` (485–511): the principal is required and read with
/// `UUID.TryParse`; `FOLDERS` is the `(List<string>)` cast, so a plain key —
/// a string, however many times repeated — is the `InvalidCastException` the
/// `catch` answers Failure for, and each list entry that does not parse is
/// skipped. `ONLYIFTRASH` is absent as true, and present as the negation of
/// `"0"` or a case-insensitive `"false"`: every other value, the empty one
/// included, is true.
async fn delete_folders(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = parse_uuid(&required_text(request, "PRINCIPAL")?).unwrap_or_else(Uuid::nil);
    let Field::List(entries) = request.get("FOLDERS")? else {
        return None;
    };
    let mut ids = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(id) = parse_uuid(entry) {
            ids.push(id);
        }
    }
    let only_if_trash = match request.get("ONLYIFTRASH") {
        None => true,
        Some(field) => {
            let text = field_text(field)?;
            !(text == "0" || text.eq_ignore_ascii_case("false"))
        }
    };
    let deleted = service
        .delete_folders(principal, &ids, only_if_trash)
        .await
        .ok()?;
    Some(bool_result(deleted))
}

/// `HandlePurgeFolder` (513–523): the id is required and read with
/// `UUID.TryParse`; the folder the pin builds carries the id alone, its
/// owner and parent the zero UUID.
async fn purge_folder(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let id = parse_uuid(&required_text(request, "ID")?).unwrap_or_else(Uuid::nil);
    let folder = FolderBase {
        parent_id: Uuid::nil(),
        kind: 0,
        version: 0,
        name: String::new(),
        owner: Uuid::nil(),
        id,
    };
    let purged = service.purge_folder(&folder).await.ok()?;
    Some(bool_result(purged))
}

/// `BuildItem` (786–816): the twenty-one required fields in the pin's read
/// order and the one optional one. The uuids go through the `UUID(string)`
/// constructor, the numbers through `int.Parse`, `uint.Parse`, `byte.Parse`
/// and `bool.Parse`, and each throw answers Failure — as does any field the
/// request lacks, so the order between required fields is not observable on
/// the wire and the literal keeps the pin's only so the port reads against
/// it. `Description` runs through the `Description` setter, which stores a
/// value that is empty or every character whitespace as the empty string,
/// and `CreatorId` and `CreatorData` through their setters, which store the
/// text as it is. `ExperienceID` is the optional `UUID.TryParse` read:
/// absent, or a value that does not parse, leaves the zero UUID.
fn build_item(request: &FieldMap) -> Option<ItemBase> {
    Some(ItemBase {
        asset_id: parse_uuid_ctor(&required_text(request, "AssetID")?)?,
        asset_type: parse_i32(&required_text(request, "AssetType")?)?,
        name: required_text(request, "Name")?,
        owner: parse_uuid_ctor(&required_text(request, "Owner")?)?,
        id: parse_uuid_ctor(&required_text(request, "ID")?)?,
        inv_type: parse_i32(&required_text(request, "InvType")?)?,
        folder: parse_uuid_ctor(&required_text(request, "Folder")?)?,
        creator_id: required_text(request, "CreatorId")?,
        creator_data: required_text(request, "CreatorData")?,
        description: {
            let description = required_text(request, "Description")?;
            if description.chars().all(|ch| ch.is_whitespace()) {
                String::new()
            } else {
                description
            }
        },
        next_permissions: parse_u32(&required_text(request, "NextPermissions")?)?,
        current_permissions: parse_u32(&required_text(request, "CurrentPermissions")?)?,
        base_permissions: parse_u32(&required_text(request, "BasePermissions")?)?,
        everyone_permissions: parse_u32(&required_text(request, "EveryOnePermissions")?)?,
        group_permissions: parse_u32(&required_text(request, "GroupPermissions")?)?,
        group_id: parse_uuid_ctor(&required_text(request, "GroupID")?)?,
        group_owned: parse_bool(&required_text(request, "GroupOwned")?)?,
        sale_price: parse_i32(&required_text(request, "SalePrice")?)?,
        sale_type: parse_byte(&required_text(request, "SaleType")?)?,
        flags: parse_u32(&required_text(request, "Flags")?)?,
        creation_date: parse_i32(&required_text(request, "CreationDate")?)?,
        experience_id: request
            .get("ExperienceID")
            .and_then(|field| parse_uuid(&field_text(field)?))
            .unwrap_or_else(Uuid::nil),
    })
}

/// `HandleAddItem` (525–533) and `HandleUpdateItem` (535–543): the built item
/// to the service — `UpdateItem` through `&mut`, the invariant repair writing
/// the request's own object as the pin's does — and the answer to
/// `BoolResult`.
async fn add_item(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let item = build_item(request)?;
    let added = service.add_item(&item).await.ok()?;
    Some(bool_result(added))
}

async fn update_item(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let mut item = build_item(request)?;
    let updated = service.update_item(&mut item).await.ok()?;
    Some(bool_result(updated))
}

/// `HandleMoveItems` (545–581): `IDLIST` and `DESTLIST` are the
/// `(List<string>)` casts and come first, so a missing key or a plain one
/// answers Failure before anything is read. The principal follows, through
/// `UUID.TryParse`. Then the pairing: an id that does not parse consumes no
/// destination slot, so every later pair shifts one slot back — the pin's
/// `destlist[n++]` inside the `if` at 559 — and a slot the list does not
/// reach is the `IndexOutOfRangeException` the inner `catch` answers Failure
/// for, the items built so far discarded with it, `MoveItems` never called.
/// A destination that does not parse consumes its slot and adds nothing.
async fn move_items(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let Field::List(idlist) = request.get("IDLIST")? else {
        return None;
    };
    let Field::List(destlist) = request.get("DESTLIST")? else {
        return None;
    };
    let principal = parse_uuid(&required_text(request, "PRINCIPAL")?).unwrap_or_else(Uuid::nil);
    let mut items: Vec<(Uuid, Uuid)> = Vec::new();
    let mut slot = 0usize;
    for id_text in idlist {
        let Some(id) = parse_uuid(id_text) else {
            continue;
        };
        let Some(dest_text) = destlist.get(slot) else {
            return None;
        };
        slot += 1;
        if let Some(folder) = parse_uuid(dest_text) {
            items.push((id, folder));
        }
    }
    let moved = service.move_items(principal, &items).await.ok()?;
    Some(bool_result(moved))
}

/// `HandleDeleteItems` (583–601): the principal is required and read with
/// `UUID.TryParse`; `ITEMS` is the `(List<string>)` cast, and each entry
/// that does not parse is skipped. The service answers true for the whole
/// call whatever the deletes did.
async fn delete_items(service: &InventoryService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = parse_uuid(&required_text(request, "PRINCIPAL")?).unwrap_or_else(Uuid::nil);
    let Field::List(entries) = request.get("ITEMS")? else {
        return None;
    };
    let mut ids = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Some(id) = parse_uuid(entry) {
            ids.push(id);
        }
    }
    let deleted = service.delete_items(principal, &ids).await.ok()?;
    Some(bool_result(deleted))
}

/// `EncodeFolder` (722): the six fields in the pin's order, every value the
/// text its `.ToString()` gives.
fn encode_folder(folder: &FolderView) -> FieldMap {
    let mut ret = FieldMap::new();
    ret.insert("ParentID".into(), Field::Str(folder.parent_id.to_string()));
    ret.insert("Type".into(), Field::Str(folder.kind.to_string()));
    ret.insert("Version".into(), Field::Str(folder.version.to_string()));
    ret.insert("Name".into(), Field::Str(folder.name.clone()));
    ret.insert("Owner".into(), Field::Str(folder.owner.to_string()));
    ret.insert("ID".into(), Field::Str(folder.id.to_string()));
    ret
}

/// `EncodeItem` (736): the twenty-two fields in the pin's order. `GroupOwned`
/// is the bool's `True` or `False`, and the two creator fields are the
/// conversion's split of the `creatorID` cell, empty when the cell is empty.
fn encode_item(item: &ItemView) -> FieldMap {
    let mut ret = FieldMap::new();
    ret.insert("AssetID".into(), Field::Str(item.asset_id.to_string()));
    ret.insert("AssetType".into(), Field::Str(item.asset_type.to_string()));
    ret.insert(
        "BasePermissions".into(),
        Field::Str(item.base_permissions.to_string()),
    );
    ret.insert(
        "CreationDate".into(),
        Field::Str(item.creation_date.to_string()),
    );
    ret.insert(
        "ExperienceID".into(),
        Field::Str(item.experience_id.to_string()),
    );
    ret.insert("CreatorId".into(), Field::Str(item.creator_id.clone()));
    ret.insert("CreatorData".into(), Field::Str(item.creator_data.clone()));
    ret.insert(
        "CurrentPermissions".into(),
        Field::Str(item.current_permissions.to_string()),
    );
    ret.insert("Description".into(), Field::Str(item.description.clone()));
    ret.insert(
        "EveryOnePermissions".into(),
        Field::Str(item.everyone_permissions.to_string()),
    );
    ret.insert("Flags".into(), Field::Str(item.flags.to_string()));
    ret.insert("Folder".into(), Field::Str(item.folder.to_string()));
    ret.insert("GroupID".into(), Field::Str(item.group_id.to_string()));
    ret.insert(
        "GroupOwned".into(),
        Field::Str(if item.group_owned { "True" } else { "False" }.to_string()),
    );
    ret.insert(
        "GroupPermissions".into(),
        Field::Str(item.group_permissions.to_string()),
    );
    ret.insert("ID".into(), Field::Str(item.id.to_string()));
    ret.insert("InvType".into(), Field::Str(item.inv_type.to_string()));
    ret.insert("Name".into(), Field::Str(item.name.clone()));
    ret.insert(
        "NextPermissions".into(),
        Field::Str(item.next_permissions.to_string()),
    );
    ret.insert("Owner".into(), Field::Str(item.owner.to_string()));
    ret.insert("SalePrice".into(), Field::Str(item.sale_price.to_string()));
    ret.insert("SaleType".into(), Field::Str(item.sale_type.to_string()));
    ret
}

/// The `folder_<i>` and `item_<i>` maps of one collection, in the store's
/// order.
fn encode_folders(folders: &[FolderView]) -> FieldMap {
    let mut map = FieldMap::new();
    for (index, folder) in folders.iter().enumerate() {
        map.insert(format!("folder_{index}"), Field::Map(encode_folder(folder)));
    }
    map
}

fn encode_items(items: &[ItemView]) -> FieldMap {
    let mut map = FieldMap::new();
    for (index, item) in items.iter().enumerate() {
        map.insert(format!("item_{index}"), Field::Map(encode_item(item)));
    }
    map
}

/// One `F_<id>` entry of `GETMULTIPLEFOLDERSCONTENT` (356): `FID`, `VERSION`,
/// `OWNER`, `FOLDERS` and `ITEMS`, in that order. The single-folder form
/// carries no `OWNER`.
fn encode_collection(collection: &CollectionView) -> FieldMap {
    let mut result = FieldMap::new();
    result.insert("FID".into(), Field::Str(collection.folder_id.to_string()));
    result.insert("VERSION".into(), Field::Str(collection.version.to_string()));
    result.insert("OWNER".into(), Field::Str(collection.owner_id.to_string()));
    result.insert(
        "FOLDERS".into(),
        Field::Map(encode_folders(&collection.folders)),
    );
    result.insert("ITEMS".into(), Field::Map(encode_items(&collection.items)));
    result
}

/// `BuildXmlResponse` of the result map, as the pin's handlers return it:
/// UTF-8 without a byte order mark. An error is the Failure document, as the
/// pin's serialization of a character its writer refuses would be.
fn build(result: &FieldMap) -> Option<Vec<u8>> {
    Some(build_xml_response(result).ok()?.into_bytes())
}

/// The rows a reply may carry (`inventory.reply-rows`), one per folder and item
/// entry.
fn reply_rows(rows: usize) -> Option<()> {
    if rows > MAX_REPLY_ROWS {
        ferroan_diag::refuse(
            ferroan_diag::INVENTORY_REPLY_ROWS,
            ferroan_diag::Kind::Hard,
            MAX_REPLY_ROWS as u64,
            rows as u64,
            "inventory",
        );
        return None;
    }
    Some(())
}

/// A required key's C# `.ToString()`, or `None` when the key is absent: the
/// pin's `request["KEY"]` throws a `KeyNotFoundException` its `catch` answers
/// Failure for.
fn required_text(request: &FieldMap, key: &str) -> Option<String> {
    field_text(request.get(key)?)
}

/// A required key read with `UUID.TryParse`: absent is `None`, the Failure
/// document, and a value that is not UUID text is the zero UUID, as the pin's
/// out parameter is left.
fn required_uuid(request: &FieldMap, key: &str) -> Option<Uuid> {
    Some(parse_uuid(&required_text(request, key)?).unwrap_or(Uuid::nil()))
}

/// An optional key read with `UUID.TryParse`: absent, or not UUID text, is the
/// zero UUID, as `HandleGetItem` and `HandleGetFolder` leave it.
fn optional_uuid(request: &FieldMap, key: &str) -> Uuid {
    request
        .get(key)
        .and_then(|field| parse_uuid(&field_text(field).unwrap_or_default()))
        .unwrap_or(Uuid::nil())
}

/// A dictionary value as C#'s `.ToString()` gives it. `ServerUtils.ParseQueryString`
/// yields text and lists only: a plain repeated key keeps its first value, and
/// a `name[]` key builds a `List<string>` whose `ToString` is the list's own
/// type name, which the pin then parses as a uuid or an int and fails on. The
/// inventory fixture records the list form of `PRINCIPAL` and `FOLDERS`.
fn field_text(field: &Field) -> Option<String> {
    match field {
        Field::Str(text) => Some(text.clone()),
        Field::List(_) => Some("System.Collections.Generic.List`1[System.String]".to_string()),
        Field::Map(_) | Field::Null | Field::Bool(_) | Field::Int(_) | Field::Uuid(_) => None,
    }
}
