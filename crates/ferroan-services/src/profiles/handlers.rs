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
//   Source/OpenSim.Server.Handlers/Profiles/UserProfilesHandlers.cs (78-565,
//     the eighteen `JsonRpcProfileHandlers` methods)
//   Source/OpenSim.Server.Handlers/Base/ControlPlaneAccess.cs (15-16 the two
//     caller keys, 119-131 `AuthorizeJsonRpc`, 266-271 `MethodNotFound`)
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs
//     (1426-1494 `HandleJsonRpcRequests`, the dispatch the handlers run under,
//     whose catch at 1471-1477 formats the throw a handler lets escape)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The `(OSDMap)` cast's exception texts are the pinned OpenMetaverse 1.2.9's
// own, measured per variant on .NET 10 (docs/found/Q34e.md); `new UUID(string)`
// answers the `FormatException` "Invalid UUID" the same probe and
// `fixtures/profiles/scalars.json`'s `uuid_text` array record.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The eighteen JSON-RPC method handlers (P1.11e): `JsonRpcProfileHandlers`,
//! the class `UserProfilesConnector` builds with the service and a
//! `ControlPlaneAccess`, and the registrations the connector places on the
//! server (`UserProfilesConnector.cs` 86-105).
//!
//! Each handler follows its C# method at the lines its comments name, the
//! pin's own quirks included: the maturity-bit workaround on the two classified
//! reads and the update, `NotesUpdate`'s two true answers, the deletes that set
//! no result, the stubbed `SetUserAppData` echo, and the eleven handlers that
//! run `AuthorizeJsonRpc` first while the other seven do not. A throw the
//! C# code raises inside a handler — the `(OSDMap)` cast of a `params` that is
//! not a map, `new UUID(string)` of a text that is not one — is answered here
//! the way `BaseHttpServer`'s catch answers it (1471-1477): `-32604` with the
//! server's text naming the method and the exception's message, the message
//! measured against the pinned OpenMetaverse. A store failure the pin's plugin
//! catches and copies into `result` arrives as [`StoreError`], and its text —
//! Ferroan's own, since the driver's is not reproducible — fills the same
//! place the exception's message filled there.

use std::sync::Arc;

use ferroan_http::control_plane::{
    ControlPlaneAccess, JSON_RPC_LL_HTTP_REQUEST_KEY, JSON_RPC_REMOTE_ADDRESS_KEY,
};
use uuid::Uuid;

use super::convert::dotnet_new_uuid;
use super::service::ProfilesService;
use super::wire::{
    ERROR_INTERNAL, ERROR_METHOD_NOT_FOUND, ERROR_PARSE_ERROR, JsonRpcRegistry, JsonRpcResponse,
    Osd, OsdMembers, deserialize_members, handler_error,
};

/// `JsonRpcProfileHandlers` (UserProfilesHandlers.cs 47-63): the service and
/// the control-plane access every handler runs against.
#[derive(Clone)]
pub struct JsonRpcProfileHandlers {
    service: Arc<ProfilesService>,
    access: Arc<ControlPlaneAccess>,
}

impl JsonRpcProfileHandlers {
    pub fn new(service: Arc<ProfilesService>, access: Arc<ControlPlaneAccess>) -> Self {
        Self { service, access }
    }

    /// `UserProfilesConnector.cs` 88-105: the eighteen registrations, in the
    /// connector's order. The registry is a table the dispatch looks the
    /// method name up in, and the order only the connector's reading keeps.
    pub fn into_registry(self) -> JsonRpcRegistry {
        // One registration per line of the connector's list: the handler
        // cloned per call, so the closure is `Fn` and the future borrows only
        // the request and the reply the dispatch passes.
        macro_rules! register {
            ($registry:expr, $name:literal, $method:ident) => {
                $registry.insert(
                    $name,
                    Arc::new({
                        let handlers = self.clone();
                        move |request: &Osd, response: &mut JsonRpcResponse| {
                            let handlers = handlers.clone();
                            Box::pin(async move { handlers.$method(request, response).await })
                        }
                    }),
                );
            };
        }
        let mut registry = JsonRpcRegistry::new();
        register!(
            registry,
            "avatarclassifiedsrequest",
            avatar_classifieds_request
        );
        register!(registry, "classified_update", classified_update);
        register!(registry, "classifieds_info_query", classified_info_request);
        register!(registry, "classified_delete", classified_delete);
        register!(registry, "avatarpicksrequest", avatar_picks_request);
        register!(registry, "pickinforequest", pick_info_request);
        register!(registry, "picks_update", picks_update);
        register!(registry, "picks_delete", picks_delete);
        register!(registry, "avatarnotesrequest", avatar_notes_request);
        register!(registry, "avatar_notes_update", notes_update);
        register!(
            registry,
            "avatar_properties_request",
            avatar_properties_request
        );
        register!(
            registry,
            "avatar_properties_update",
            avatar_properties_update
        );
        register!(registry, "avatar_interests_update", avatar_interests_update);
        // The connector's two spellings (101-102): the update method is
        // `UserPreferenecesUpdate` in the pin, typo and all.
        register!(registry, "user_preferences_update", user_preferences_update);
        register!(
            registry,
            "user_preferences_request",
            user_preferences_request
        );
        register!(
            registry,
            "image_assets_request",
            avatar_image_assets_request
        );
        register!(registry, "user_data_request", request_user_app_data);
        register!(registry, "user_data_update", update_user_app_data);
        registry
    }

    // ---------------------------------------------------------- authorize

    /// `AuthorizeJsonRpc` (ControlPlaneAccess.cs 119-131): the shard marker
    /// first, then the remote address the wire layer placed on the map. Every
    /// refusal is `MethodNotFound` (266-271) — `-32601` "Method not found",
    /// which is what the capture's four shard steps record.
    async fn authorize(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        // 121-122: `IsLlHttpRequest(llHttpRequest.AsBoolean())`. The wire layer
        // sets the key to a Boolean, so the match is the whole rule: the
        // marker absent or false passes, true is refused. The probe reads the
        // pin's `AsString`/`AsBoolean` of a missing member as the empty string
        // and false, and no other form can reach the map.
        if matches!(
            request.get(JSON_RPC_LL_HTTP_REQUEST_KEY),
            Osd::Boolean(true)
        ) {
            return self.method_not_found(response);
        }
        // 124-125: `IPAddress.TryParse(remoteAddress.AsString(), ...)`. A
        // missing member reads as the empty string, which is not an address;
        // `allows_address_text` parses with the pin's grammar and answers the
        // trust check, and a text that is not an address is refused as an
        // address that is not trusted.
        let address = request.get(JSON_RPC_REMOTE_ADDRESS_KEY).as_string();
        if !self.access.allows_address_text(&address).await {
            return self.method_not_found(response);
        }
        true
    }

    /// `MethodNotFound` (ControlPlaneAccess.cs 266-271).
    fn method_not_found(&self, response: &mut JsonRpcResponse) -> bool {
        response.error_code = ERROR_METHOD_NOT_FOUND;
        response.error_message = Some("Method not found".to_string());
        false
    }

    // ---------------------------------------------------------- classifieds

    /// `AvatarClassifiedsRequest` (78-95). One of the seven handlers that do
    /// not authorize: a caller outside the trust list reaches the store.
    async fn avatar_classifieds_request(
        &self,
        request: &Osd,
        response: &mut JsonRpcResponse,
    ) -> bool {
        if !request.contains_key("params") {
            // 80-85: ParseError with no message, which the writer leaves out.
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        }
        // 87: the `(OSDMap)` cast; a `params` that is not a map throws.
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => return handler_error(response, "avatarclassifiedsrequest", message),
        };
        // 88: `new UUID(request["creatorId"].AsString())`; a missing member
        // reads as the empty string, which the constructor refuses.
        let creator_id = match strict_uuid(params, "creatorId") {
            Ok(creator_id) => creator_id,
            Err(message) => return handler_error(response, "avatarclassifiedsrequest", message),
        };
        match self.service.avatar_classifieds_request(creator_id).await {
            Ok(data) => {
                response.result = Some(data);
                true
            }
            Err(error) => handler_error(response, "avatarclassifiedsrequest", &error.to_string()),
        }
    }

    /// `ClassifiedUpdate` (97-130).
    async fn classified_update(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        // 102-109: `TryGetValue` plus the type test; a `params` that is not a
        // map answers the ParseError with this handler's own message.
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("Error parsing classified update request".to_string());
            return false;
        };
        let mut ad = deserialize_members::<super::model::UserClassifiedAdd>(params);
        // 115-119: the viewer workaround — no maturity bit of 0x4e set means
        // the PG bit — applied before the store sees the flags, which is why
        // the capture's step 25 stores 4 where the body carried 0.
        if ad.flags & 0x4e == 0 {
            ad.flags |= 0x04;
        }
        let mut result = String::new();
        match self.service.classified_update(&mut ad, &mut result).await {
            Ok(true) => {
                response.result = Some(ad.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "classified_update", &error.to_string()),
        }
    }

    /// `ClassifiedDelete` (132-153). The success answer carries no result
    /// member, as the capture's "picks_delete" and the pin's `return true` at
    /// 148 record.
    async fn classified_delete(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => return handler_error(response, "classified_delete", message),
        };
        let classified_id = match strict_uuid(params, "classifiedId") {
            Ok(classified_id) => classified_id,
            Err(message) => return handler_error(response, "classified_delete", message),
        };
        match self.service.classified_delete(classified_id).await {
            Ok(true) => true,
            // 150-152: the fixed message, not a `result`; on SQLite the store
            // answers this false for every id (TB312), which is the capture's
            // "classified_delete" step.
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some("data error removing record".to_string());
                false
            }
            Err(error) => handler_error(response, "classified_delete", &error.to_string()),
        }
    }

    /// `ClassifiedInfoRequest` (155-184).
    async fn classified_info_request(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        };
        let mut ad = deserialize_members::<super::model::UserClassifiedAdd>(params);
        let mut result = String::new();
        match self
            .service
            .classified_info_request(&mut ad, &mut result)
            .await
        {
            Ok(true) => {
                // 172-177: the same workaround, applied after the read this
                // time — the capture's "classifieds_info_query flags after"
                // step reads the 4 step 28 stored and answers it unchanged.
                if ad.flags & 0x4e == 0 {
                    ad.flags |= 0x04;
                }
                response.result = Some(ad.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            // The pin's catch formats the method name off the request
            // (BaseHttpServer.cs 1471-1477), so the text carries the name the
            // client called — the connector's registration, not this function's
            // name.
            Err(error) => handler_error(response, "classifieds_info_query", &error.to_string()),
        }
    }

    // ---------------------------------------------------------------- picks

    /// `AvatarPicksRequest` (188-205).
    async fn avatar_picks_request(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        let Some(params) = params_map(request) else {
            // 191-196: ParseError with no message.
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        };
        let creator_id = match strict_uuid(params, "creatorId") {
            Ok(creator_id) => creator_id,
            Err(message) => return handler_error(response, "avatarpicksrequest", message),
        };
        match self.service.avatar_picks_request(creator_id).await {
            Ok(data) => {
                response.result = Some(data);
                true
            }
            Err(error) => handler_error(response, "avatarpicksrequest", &error.to_string()),
        }
    }

    /// `PickInfoRequest` (207-231). The service always answers true (106-111),
    /// so the failure branch below is the port of a branch the pin cannot
    /// reach on this store; it is here because the C# has it.
    async fn pick_info_request(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        };
        let mut pick = deserialize_members::<super::model::UserProfilePick>(params);
        let mut result = String::new();
        match self.service.pick_info_request(&mut pick, &mut result).await {
            Ok(true) => {
                response.result = Some(pick.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "pickinforequest", &error.to_string()),
        }
    }

    /// `PicksUpdate` (233-261).
    async fn picks_update(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        };
        let pick = deserialize_members::<super::model::UserProfilePick>(params);
        match self.service.picks_update(&pick).await {
            Ok(true) => {
                // 251-255: the model the handler deserialized, not a re-read —
                // `TopPick` survives in the reply although SQLite stored 0
                // (TB311), as the capture's "picks_update" step records.
                response.result = Some(pick.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                // 258: the fixed message, not the `result` the pin passes.
                response.error_message = Some("unable to update pick".to_string());
                false
            }
            Err(error) => handler_error(response, "picks_update", &error.to_string()),
        }
    }

    /// `PicksDelete` (263-284). The success answer carries no result member.
    async fn picks_delete(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        };
        let pick_id = match strict_uuid(params, "pickId") {
            Ok(pick_id) => pick_id,
            Err(message) => return handler_error(response, "picks_delete", message),
        };
        match self.service.picks_delete(pick_id).await {
            Ok(true) => true,
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some("data error removing record".to_string());
                false
            }
            Err(error) => handler_error(response, "picks_delete", &error.to_string()),
        }
    }

    // ---------------------------------------------------------------- notes

    /// `AvatarNotesRequest` (288-314).
    async fn avatar_notes_request(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            // 297: this handler's message, spelled "Params missing".
            response.error_message = Some("Params missing".to_string());
            return false;
        };
        let mut note = deserialize_members::<super::model::UserProfileNotes>(params);
        match self.service.avatar_notes_request(&mut note).await {
            Ok(true) => {
                response.result = Some(note.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some("Error reading notes".to_string());
                false
            }
            Err(error) => handler_error(response, "avatarnotesrequest", &error.to_string()),
        }
    }

    /// `NotesUpdate` (316-340). The quirk the port keeps: both arms answer
    /// true (334-339), so a store failure leaves the reply the bare envelope —
    /// no result and no error — instead of an error document.
    async fn notes_update(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        let Some(params) = params_map(request) else {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("No parameters".to_string());
            return false;
        };
        let mut note = deserialize_members::<super::model::UserProfileNotes>(params);
        let mut result = String::new();
        match self.service.notes_update(&mut note, &mut result).await {
            Ok(true) => {
                response.result = Some(note.to_osd());
            }
            // 338-339: the failure arm answers true as well, and the reply is
            // the bare envelope — no result and no error.
            Ok(false) => {}
            Err(error) => {
                return handler_error(response, "avatar_notes_update", &error.to_string());
            }
        }
        true
    }

    // ------------------------------------------------------------- properties

    /// `AvatarPropertiesRequest` (344-367).
    async fn avatar_properties_request(
        &self,
        request: &Osd,
        response: &mut JsonRpcResponse,
    ) -> bool {
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => {
                return handler_error(response, "avatar_properties_request", message);
            }
        };
        let mut props = deserialize_members::<super::model::UserProfileProperties>(params);
        let mut result = String::new();
        match self
            .service
            .avatar_properties_request(&mut props, &mut result)
            .await
        {
            Ok(true) => {
                response.result = Some(props.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "avatar_properties_request", &error.to_string()),
        }
    }

    /// `AvatarPropertiesUpdate` (369-395).
    async fn avatar_properties_update(
        &self,
        request: &Osd,
        response: &mut JsonRpcResponse,
    ) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => {
                return handler_error(response, "avatar_properties_update", message);
            }
        };
        let props = deserialize_members::<super::model::UserProfileProperties>(params);
        let mut result = String::new();
        match self
            .service
            .avatar_properties_update(&props, &mut result)
            .await
        {
            Ok(true) => {
                response.result = Some(props.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "avatar_properties_update", &error.to_string()),
        }
    }

    /// `AvatarInterestsUpdate` (399-425).
    async fn avatar_interests_update(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => return handler_error(response, "avatar_interests_update", message),
        };
        let props = deserialize_members::<super::model::UserProfileProperties>(params);
        let mut result = String::new();
        match self
            .service
            .avatar_interests_update(&props, &mut result)
            .await
        {
            Ok(true) => {
                response.result = Some(props.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "avatar_interests_update", &error.to_string()),
        }
    }

    // ------------------------------------------------------------ preferences

    /// `UserPreferencesRequest` (429-455). One of the two preference handlers
    /// that authorize, and the one whose ParseError carries no message (434-439).
    async fn user_preferences_request(
        &self,
        request: &Osd,
        response: &mut JsonRpcResponse,
    ) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => {
                return handler_error(response, "user_preferences_request", message);
            }
        };
        let mut prefs = deserialize_members::<super::model::UserPreferences>(params);
        let mut result = String::new();
        match self
            .service
            .user_preferences_request(&mut prefs, &mut result)
            .await
        {
            Ok(true) => {
                response.result = Some(prefs.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "user_preferences_request", &error.to_string()),
        }
    }

    /// `UserPreferenecesUpdate` (457-484) — the pin's spelling of the method,
    /// registered as `user_preferences_update` (connector 101).
    async fn user_preferences_update(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => {
                return handler_error(response, "user_preferences_update", message);
            }
        };
        let mut prefs = deserialize_members::<super::model::UserPreferences>(params);
        let mut result = String::new();
        match self
            .service
            .user_preferences_update(&mut prefs, &mut result)
            .await
        {
            Ok(true) => {
                response.result = Some(prefs.to_osd());
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "user_preferences_update", &error.to_string()),
        }
    }

    // ---------------------------------------------------------------- utility

    /// `AvatarImageAssetsRequest` (489-505).
    async fn avatar_image_assets_request(
        &self,
        request: &Osd,
        response: &mut JsonRpcResponse,
    ) -> bool {
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => {
                return handler_error(response, "image_assets_request", message);
            }
        };
        let avatar_id = match strict_uuid(params, "avatarId") {
            Ok(avatar_id) => avatar_id,
            Err(message) => return handler_error(response, "image_assets_request", message),
        };
        match self.service.avatar_image_assets_request(avatar_id).await {
            Ok(data) => {
                response.result = Some(data);
                true
            }
            Err(error) => handler_error(response, "image_assets_request", &error.to_string()),
        }
    }

    // --------------------------------------------------------------- app data

    /// `RequestUserAppData` (509-536). The success reply is the two-member map
    /// 525-528 builds: `"success"` and the store's `result` as the token — the
    /// store writes no result on a hit, so the empty token is the one the
    /// writer drops, and on SQLite no step reaches the branch (TB314).
    async fn request_user_app_data(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => return handler_error(response, "user_data_request", message),
        };
        let mut props = deserialize_members::<super::model::UserAppData>(params);
        let mut result = String::new();
        match self
            .service
            .request_user_app_data(&mut props, &mut result)
            .await
        {
            Ok(true) => {
                let mut res = Osd::map();
                res.insert("result", Osd::String("success".to_string()));
                res.insert("token", Osd::String(result));
                response.result = Some(res);
                true
            }
            Ok(false) => {
                response.error_code = ERROR_INTERNAL;
                response.error_message = Some(result);
                false
            }
            Err(error) => handler_error(response, "user_data_request", &error.to_string()),
        }
    }

    /// `UpdateUserAppData` (538-564). The service's answer is the stub (251-254):
    /// true and nothing written, so the success reply is the deserialized model
    /// echoed — the capture's "user_data_update" step beside the two
    /// "user_data_request" steps that still miss.
    async fn update_user_app_data(&self, request: &Osd, response: &mut JsonRpcResponse) -> bool {
        if !self.authorize(request, response).await {
            return false;
        }
        if !request.contains_key("params") {
            response.error_code = ERROR_PARSE_ERROR;
            response.error_message = Some("no parameters supplied".to_string());
            return false;
        }
        let params = match cast_params(request.get("params")) {
            Ok(params) => params,
            Err(message) => return handler_error(response, "user_data_update", message),
        };
        let props = deserialize_members::<super::model::UserAppData>(params);
        let mut result = String::new();
        if self.service.set_user_app_data(&props, &mut result) {
            response.result = Some(props.to_osd());
            return true;
        }
        response.error_code = ERROR_INTERNAL;
        response.error_message = Some(result);
        false
    }
}

/// `TryGetValue("params", out tmpParams) || !(tmpParams is OSDMap)` — the form
/// eight of the handlers use: a missing or non-map `params` answers the
/// ParseError and never reaches a cast.
fn params_map(request: &Osd) -> Option<&Osd> {
    match request.get("params") {
        value @ Osd::Map(_) if request.contains_key("params") => Some(value),
        _ => None,
    }
}

/// `(OSDMap)json["params"]` — the cast the ten `ContainsKey` handlers make. A
/// `params` that is not a map throws the `InvalidCastException` the handler's
/// C# counterpart lets reach `BaseHttpServer`'s catch, and the message below
/// is the pinned OpenMetaverse 1.2.9's own for each variant a JSON body can
/// carry: `fixtures/profiles/scalars.json`'s `cast_errors` array records all
/// eight, the oracle's `scalars` mode reading each body through the pin's own
/// reader and building the UUID form in code (docs/found/Q34e.md records the
/// probe's original run). A JSON `null` reads as the base `OSD` the message
/// names; the `Osd::Uuid` arm is the one variant no request body can carry —
/// the wire reader never produces it — measured beside the others so the match
/// answers every variant with the pin's text.
fn cast_params(value: &Osd) -> Result<&Osd, &'static str> {
    match value {
        Osd::Map(_) => Ok(value),
        Osd::Array(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDArray' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        Osd::String(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDString' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        Osd::Integer(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDInteger' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        Osd::Real(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDReal' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        Osd::Boolean(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDBoolean' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        Osd::Uuid(_) => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSDUUID' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
        // The JSON `null`: the pin's reader boxes it as the base `OSD`, whose
        // name the message carries.
        Osd::Undef => Err(
            "Unable to cast object of type 'OpenMetaverse.StructuredData.OSD' \
             to type 'OpenMetaverse.StructuredData.OSDMap'.",
        ),
    }
}

/// `new UUID(request["<key>"].AsString())` — the strict constructor, not the
/// `UUID.TryParse` `DeserializeMembers` reads a UUID field with. A missing key
/// reads as the empty string and an invalid text as itself; both throw the
/// `FormatException` whose message is "Invalid UUID" (`fixtures/profiles/
/// scalars.json`'s `uuid_text` array records all thirty-one texts, and the
/// probe re-measures the two the handlers can reach).
fn strict_uuid(params: &Osd, key: &str) -> Result<Uuid, &'static str> {
    dotnet_new_uuid(&params.get(key).as_string()).map_err(|_| "Invalid UUID")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every arm of `cast_params` against the `cast_errors` array
    /// `fixtures/profiles/scalars.json` records: the seven throws verbatim —
    /// six bodies the oracle read through the pin's own reader and the UUID
    /// form it built in code — and the map the cast accepts. A reworded arm
    /// goes red here, and in the end-to-end test in `tests/profiles_service.rs`
    /// that drives each recorded body through a `ContainsKey` handler and
    /// compares the whole reply the pin's own server answered, byte for byte
    /// as `fixtures/profiles/trust.json` records it.
    #[test]
    fn every_cast_arm_answers_the_recorded_text() {
        let scalars: serde_json::Value =
            serde_json::from_str(include_str!("../../../../fixtures/profiles/scalars.json"))
                .expect("scalars.json parses");
        let rows = scalars["cast_errors"]
            .as_array()
            .expect("cast_errors is an array");
        assert_eq!(rows.len(), 8, "the record carries every arm of the match");
        let mut checked = 0;
        for row in rows {
            let label = row["label"].as_str().expect("label");
            let value = match label {
                "array" => Osd::Array(vec![Osd::Integer(1), Osd::Integer(2)]),
                "string" => Osd::String("text".to_string()),
                "integer" => Osd::Integer(7),
                "real" => Osd::Real(7.5),
                "boolean" => Osd::Boolean(true),
                // The JSON `null`: the pin's reader boxes it as the base `OSD`.
                "null" => Osd::Undef,
                "uuid" => Osd::Uuid(Uuid::nil()),
                "map" => Osd::map(),
                other => panic!("the record carries an arm the match has no: {other}"),
            };
            if label == "map" {
                assert_eq!(
                    row["ok"].as_bool(),
                    Some(true),
                    "the record's map row is the accepted cast"
                );
                assert!(cast_params(&value).is_ok(), "the map the cast accepts");
            } else {
                assert_eq!(row["ok"].as_bool(), Some(false), "{label}");
                assert_eq!(
                    row["error"].as_str(),
                    Some("InvalidCastException"),
                    "{label}"
                );
                match cast_params(&value) {
                    Ok(_) => panic!("{label}: the recorded throw came back accepted"),
                    Err(message) => assert_eq!(
                        message,
                        row["message"].as_str().expect("message"),
                        "{label}"
                    ),
                }
            }
            checked += 1;
        }
        assert_eq!(checked, 8, "every recorded row was checked");
    }
}
