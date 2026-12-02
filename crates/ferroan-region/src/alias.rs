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
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/UserAliases/RemoteUserAliasServicesConnector.cs
//   Source/OpenSim.Services.Connectors/UserAliases/UserAliasServicesConnector.cs (GetUserForAlias)
//   Source/OpenSim.Services.Interfaces/IUserAliasService.cs (UserAlias)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The URI is checked without DNS, as the region's other service URIs are.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The remote user-alias connector `ArchiveReadRequest` asks.
//!
//! It is enabled only when `[Modules] UserAliasServices` is
//! `RemoteUserAliasServicesConnector` and `[UserAliasService]` is present.
//! Any other module name, including the local connector, leaves aliases off.
//! A missing section is not a startup error. A section with a missing or
//! unusable `UserAliasServerURI` is.

use std::time::Duration;

use ferroan_config::Config;
use ferroan_http::{Field, FormOptions};
use uuid::Uuid;

use crate::config::{RegionConfigError, check_uri, value};

const MAX_ALIAS_REPLY: usize = 1024 * 1024;

/// No `Debug`: the endpoint is a configured service address.
#[derive(Clone)]
pub struct AliasClient(Option<String>);

impl AliasClient {
    pub fn from_config(config: &Config) -> Result<Self, RegionConfigError> {
        if config.get("Modules", "UserAliasServices") != Some("RemoteUserAliasServicesConnector") {
            return Ok(Self(None));
        }
        if !config
            .section_names()
            .any(|name| name == "UserAliasService")
        {
            return Ok(Self(None));
        }
        let uri = config
            .get("UserAliasService", "UserAliasServerURI")
            .unwrap_or("")
            .trim();
        check_uri(uri).map_err(|why| value("UserAliasService", "UserAliasServerURI", why))?;
        Ok(Self(Some(format!(
            "{}/useralias",
            uri.trim_end_matches('/')
        ))))
    }

    pub fn enabled(&self) -> bool {
        self.0.is_some()
    }

    /// `GetUserForAlias`. No connector, a failed call, an empty reply or
    /// `result` `null` is `None`. A result map with a missing or unparsable
    /// `UserID` is the zero id, as `UserAlias`'s constructor leaves it.
    /// The reply body is not logged.
    pub async fn user_for_alias(&self, alias: Uuid) -> Option<Uuid> {
        let endpoint = self.0.as_deref()?;
        let mut fields = crate::grid::service_fields("getuserforalias");
        fields.insert("AliasID".into(), Field::Str(alias.to_string()));
        let reply = ferroan_http::post_form_with(
            endpoint,
            &fields,
            FormOptions::checked(Duration::from_secs(30), MAX_ALIAS_REPLY),
        )
        .await
        .ok()?;
        let Field::Map(result) = reply.get("result")? else {
            return None;
        };
        Some(match result.get("UserID") {
            Some(Field::Str(text)) => text.parse().unwrap_or(Uuid::nil()),
            _ => Uuid::nil(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(uri: &str) -> Config {
        Config::parse(&format!(
            "[Modules]\nUserAliasServices = RemoteUserAliasServicesConnector\n[UserAliasService]\nUserAliasServerURI = {uri}\n"
        ))
        .unwrap()
    }

    #[test]
    fn only_the_remote_connector_with_a_section_is_enabled() {
        let off = Config::parse("[Modules]\nUserAliasServices = LocalUserAliasServicesConnector\n[UserAliasService]\nUserAliasServerURI = http://127.0.0.1:9\n").unwrap();
        assert!(!AliasClient::from_config(&off).unwrap().enabled());
        let missing =
            Config::parse("[Modules]\nUserAliasServices = RemoteUserAliasServicesConnector\n")
                .unwrap();
        assert!(!AliasClient::from_config(&missing).unwrap().enabled());
        assert!(
            AliasClient::from_config(&remote("http://127.0.0.1:9"))
                .unwrap()
                .enabled()
        );
        assert!(AliasClient::from_config(&remote("http://127.0.0.1:9/")).is_ok());
        assert!(AliasClient::from_config(&remote("")).is_err());
        assert!(AliasClient::from_config(&remote("not a uri")).is_err());
    }

    #[tokio::test]
    async fn a_result_map_is_the_user_and_null_is_absent() {
        use axum::{Router, routing::post};
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let alias = Uuid::from_u128(1);
        let user = Uuid::from_u128(2);
        let missing = Uuid::from_u128(9);
        let app = Router::new().route(
            "/useralias",
            post(move |body: String| async move {
                if body.contains(&alias.to_string()) {
                    format!(
                        "<?xml version=\"1.0\"?><ServerResponse><result type=\"List\"><AliasID>{alias}</AliasID><UserID>{user}</UserID><Description>d</Description></result></ServerResponse>"
                    )
                } else if body.contains(&missing.to_string()) {
                    format!(
                        "<?xml version=\"1.0\"?><ServerResponse><result type=\"List\"><AliasID>{missing}</AliasID><Description>d</Description></result></ServerResponse>"
                    )
                } else {
                    "<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>"
                        .to_owned()
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        let client =
            AliasClient::from_config(&remote(&format!("http://127.0.0.1:{port}"))).unwrap();
        assert_eq!(client.user_for_alias(alias).await, Some(user));
        assert_eq!(
            client.user_for_alias(Uuid::from_u128(9)).await,
            Some(Uuid::nil())
        );
        assert_eq!(client.user_for_alias(Uuid::from_u128(3)).await, None);
        assert_eq!(AliasClient(None).user_for_alias(alias).await, None);
        task.abort();
    }
}
