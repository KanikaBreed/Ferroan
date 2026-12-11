// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `ILoginService` slot the handlers call.
//!
//! `Source/OpenSim.Services.Interfaces/ILoginService.cs` at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`: `Login` has two overloads,
//! the second adding the address a viewer is classified by (`viewerSource`),
//! and the interface default answers the second with the first. The XML-RPC
//! handler calls the classified overload; the LLSD handler calls the
//! ten-argument one, exactly as the pin does.
//!
//! The native login service — the admission port of `LLLoginService.cs` —
//! is the next part of the row (P1.13b, Q36b). This trait is the seam: the
//! wire layer, the handlers and the failed replies are complete without it,
//! and the tests drive the handlers through a recording service the way
//! `tools/login-oracle` does.

use std::net::{IpAddr, SocketAddr};

use ferroan_http::XmlValue;
use ferroan_llsd::Llsd;
use uuid::Uuid;

use super::failed::FailedLoginResponse;

/// What the handler passes to `Login`, from the request struct (or the LLSD
/// map) and the two addresses: `clientIP` is the address recorded for the
/// login — the forwarded-for address whenever a parsable header is present —
/// and `viewer_source` the address a viewer is classified by
/// (`LLLoginHandlers.cs` 55–71, 133).
#[derive(Debug, Clone)]
pub struct LoginRequest {
    pub first: String,
    pub last: String,
    pub passwd: String,
    pub start_location: String,
    pub scope_id: Uuid,
    pub client_version: String,
    pub channel: String,
    pub mac: String,
    pub id0: String,
    pub client_ip: SocketAddr,
    pub viewer_source: IpAddr,
}

/// The reply `Login` answers with. Today the failed replies; the full login
/// response arrives with the admission and reply parts (P1.13b to P1.13f)
/// as another variant, and both serializers below grow with it.
#[derive(Debug, Clone)]
pub enum LoginReply {
    /// `LLFailedLoginResponse` and its eight statics (LLLoginResponse.cs
    /// 51–58).
    Failed(FailedLoginResponse),
}

impl LoginReply {
    /// `LoginResponse.ToHashtable`.
    pub fn to_hashtable(&self) -> XmlValue {
        match self {
            Self::Failed(reply) => reply.to_hashtable(),
        }
    }

    /// `LoginResponse.ToOSDMap`.
    pub fn to_osd_map(&self) -> Llsd {
        match self {
            Self::Failed(reply) => reply.to_osd_map(),
        }
    }
}

/// `ILoginService`. `SetLevel` answers the pin's `Hashtable` — the reply
/// mixes the string `"false"` with the bool `true` (LLLoginService.cs 303–352,
/// the pin's own spelling, kept).
pub trait LoginService: Send + Sync {
    /// The ten-argument `Login` (the interface's first overload).
    fn login(&self, request: &LoginRequest) -> LoginReply;

    /// The classified overload (the interface's second, 11 arguments). The
    /// default answers the first, as the interface default does; a service
    /// that chooses addresses per viewer overrides it.
    fn login_classified(&self, request: &LoginRequest) -> LoginReply {
        self.login(request)
    }

    /// `SetLevel` (303–352): the reply is the ordered struct the pin's
    /// `Hashtable` carries.
    fn set_level(
        &self,
        first: &str,
        last: &str,
        passwd: &str,
        level: i32,
        client_ip: SocketAddr,
    ) -> XmlValue;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_classified_overload_answers_the_first() {
        struct Recorder;
        impl LoginService for Recorder {
            fn login(&self, _request: &LoginRequest) -> LoginReply {
                LoginReply::Failed(FailedLoginResponse::user_problem())
            }
            fn set_level(
                &self,
                _first: &str,
                _last: &str,
                _passwd: &str,
                _level: i32,
                _client_ip: SocketAddr,
            ) -> XmlValue {
                XmlValue::struct_of(vec![(
                    "success".to_string(),
                    XmlValue::Text("false".to_string()),
                )])
            }
        }
        let service = Recorder;
        let request = LoginRequest {
            first: "F".into(),
            last: "L".into(),
            passwd: "p".into(),
            start_location: String::new(),
            scope_id: Uuid::nil(),
            client_version: "Unknown".into(),
            channel: "Unknown".into(),
            mac: "Unknown".into(),
            id0: "Unknown".into(),
            client_ip: "192.0.2.10:50000".parse().expect("address"),
            viewer_source: "192.0.2.10".parse().expect("address"),
        };
        assert_eq!(
            service.login_classified(&request).to_hashtable(),
            service.login(&request).to_hashtable()
        );
    }
}
