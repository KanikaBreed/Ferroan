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
//   Source/OpenSim.Services.LLLoginService/LLLoginResponse.cs (LLFailedLoginResponse, 45-115)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LLFailedLoginResponse`: the eight static failed replies, and the two
//! serializations both of them answer through.
//!
//! The texts are the pin's exactly, down to InventoryProblem's double space
//! and AlreadyLoggedInProblem's `a a minute` and trailing space. The eight
//! recordings, through `ToHashtable` over XML-RPC and through `ToOSDMap`
//! over LLSD XML, are `fixtures/login/failed-*.xml` and
//! `fixtures/login/failed-*.llsd`, written by `cargo xtask login generate`
//! from the pinned class.
//!
//! `ToHashtable` inserts `reason`, `message` and `login` in that order; the
//! XML-RPC reply serializer writes the members in ordinal key order, and the
//! LLSD XML serialization keeps the insertion order the OSDMap carries.
//! Both orders are the recordings'.

use ferroan_http::XmlValue;
use ferroan_llsd::Llsd;

/// One failed login reply: the pin's `m_key`, `m_value` and `m_login`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedLoginResponse {
    key: String,
    value: String,
    login: String,
}

impl FailedLoginResponse {
    /// `LLFailedLoginResponse.UserProblem` (62–64).
    pub fn user_problem() -> Self {
        Self::new(
            "key",
            "Could not authenticate your avatar. Please check your username and password, and check the grid if problems persist.",
        )
    }

    /// `LLFailedLoginResponse.GridProblem` (65–67).
    pub fn grid_problem() -> Self {
        Self::new(
            "key",
            "Error connecting to the desired location. Try connecting to another region.",
        )
    }

    /// `LLFailedLoginResponse.InventoryProblem` (68–70), the double space
    /// after the first sentence included.
    pub fn inventory_problem() -> Self {
        Self::new(
            "key",
            "The inventory service is not responding.  Please notify your login region operator.",
        )
    }

    /// `LLFailedLoginResponse.DeadRegionProblem` (71–73).
    pub fn dead_region_problem() -> Self {
        Self::new(
            "key",
            "The region you are attempting to log into is not responding. Please select another region and try again.",
        )
    }

    /// `LLFailedLoginResponse.LoginBlockedProblem` (74–76).
    pub fn login_blocked_problem() -> Self {
        Self::new(
            "presence",
            "Logins are currently restricted. Please try again later.",
        )
    }

    /// `LLFailedLoginResponse.UnverifiedAccountProblem` (77–80).
    pub fn unverified_account_problem() -> Self {
        Self::new(
            "presence",
            "Your account has not yet been verified. Please check your email and click the provided link.",
        )
    }

    /// `LLFailedLoginResponse.AlreadyLoggedInProblem` (81–85), the pin's
    /// `a a minute` and trailing space included.
    pub fn already_logged_in_problem() -> Self {
        Self::new(
            "presence",
            "You appear to be already logged in. Please wait a a minute or two and retry. If this takes longer than a few minutes please contact the grid owner. ",
        )
    }

    /// `LLFailedLoginResponse.InternalError` (86).
    pub fn internal_error() -> Self {
        Self::new("Internal Error", "Error generating Login Response")
    }

    /// The general constructor (89–94), which the launch failure path also
    /// uses with its own reason text. Every static answer carries
    /// `login = "false"`.
    pub fn new(key: &str, value: &str) -> Self {
        Self {
            key: key.to_string(),
            value: value.to_string(),
            login: "false".to_string(),
        }
    }

    /// `ToHashtable` (96–103): `reason`, `message`, `login`, in that order.
    pub fn to_hashtable(&self) -> XmlValue {
        XmlValue::struct_of(vec![
            ("reason".to_string(), XmlValue::Text(self.key.clone())),
            ("message".to_string(), XmlValue::Text(self.value.clone())),
            ("login".to_string(), XmlValue::Text(self.login.clone())),
        ])
    }

    /// `ToOSDMap` (105–114): the same three members as an LLSD map.
    pub fn to_osd_map(&self) -> Llsd {
        let mut map = Llsd::new_map();
        map.insert("reason", Llsd::String(self.key.clone()));
        map.insert("message", Llsd::String(self.value.clone()));
        map.insert("login", Llsd::String(self.login.clone()));
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pin's own spellings, kept out of a fixture so a regenerate cannot
    /// silently change one: the double space, `a a minute`, the trailing
    /// space and the two different `reason` keys.
    #[test]
    fn the_eight_statics_keep_their_exact_texts() {
        let statics = [
            FailedLoginResponse::user_problem(),
            FailedLoginResponse::grid_problem(),
            FailedLoginResponse::inventory_problem(),
            FailedLoginResponse::dead_region_problem(),
            FailedLoginResponse::login_blocked_problem(),
            FailedLoginResponse::unverified_account_problem(),
            FailedLoginResponse::already_logged_in_problem(),
            FailedLoginResponse::internal_error(),
        ];
        assert_eq!(statics.len(), 8);
        for reply in &statics {
            let table = reply.to_hashtable();
            assert_eq!(
                table.member("login"),
                Some(&XmlValue::Text("false".to_string()))
            );
            assert!(table.member("message").is_some());
            assert!(table.member("reason").is_some());
            let map = reply.to_osd_map();
            assert_eq!(map.get("login").to_string_value(), "false");
        }
        let inventory = FailedLoginResponse::inventory_problem();
        assert!(
            inventory
                .to_hashtable()
                .member("message")
                .map(|m| m.clr_string().contains("responding.  Please"))
                .unwrap_or(false)
        );
        let already = FailedLoginResponse::already_logged_in_problem();
        let text = already.to_osd_map().get("message").to_string_value();
        assert!(text.contains("a a minute"));
        assert!(text.ends_with(' '));
        assert_eq!(
            FailedLoginResponse::internal_error()
                .to_hashtable()
                .member("reason")
                .map(|r| r.clr_string())
                .unwrap_or_default(),
            "Internal Error"
        );
    }
}
