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
//   Source/OpenSim.Region.ClientStack.LindenCaps/WebFetchInvDescModule.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/FetchLibDescModule.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/FetchInventory2Module.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/GetAssetsModule.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCapsModule.cs
//   Source/OpenSim.Region.ClientStack.LindenCaps/BunchOfCaps/BunchOfCaps.cs
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Which capability names a region grants, following each module's Initialise
//! and RegisterCaps. The seed still returns a name only when the client asks.

use ferroan_client::{CapGrantSet, CapTarget};
use ferroan_config::Config;

use crate::config::RegionConfigError;

const SECTION: &str = "ClientStack.LindenCaps";

/// The names a region grants, in the order the pin's modules register them.
///
/// An `Err` is a configuration value the pin's Nini getter throws on, which
/// ends that region's startup at the pin rather than starting it without the
/// module — `MoapModule.Initialise` (66) through `RegionModulesControllerPlugin`
/// 401, `OpenSimBase` 457 and `LoadRegionsPlugin` 131, none of which catches.
/// Ferroan refuses the same start instead of granting a seed for a region the
/// pin would never have built.
pub fn cap_grants(config: &Config) -> Result<CapGrantSet, RegionConfigError> {
    let mut grants = CapGrantSet::default();
    // BunchOfCaps registers this on every region whose config exists. The
    // seed omits it unless the client lists the name.
    grants.grant("NewFileAgentInventory", CapTarget::Local);
    // LandManagementModule.EventManagerOnRegisterCaps registers
    // RemoteParcelRequest and ParcelPropertiesUpdate on every agent's cap
    // set, independent of the client-stack section below, so both are
    // granted like the inventory upload (the pin's own registrations,
    // LandManagementModule.cs 2085 and 2087-2091).
    grants.grant("RemoteParcelRequest", CapTarget::Local);
    grants.grant("ParcelPropertiesUpdate", CapTarget::Local);
    // BunchOfCaps.RegisterRegionServiceHandlers registers DispatchRegionInfo
    // on every region's cap set (`BunchOfCaps.cs` 231-232), in the same
    // unconditional group and before the section check below.
    grants.grant("DispatchRegionInfo", CapTarget::Local);
    // MoapModule registers both names on the region's own event, not through
    // `[ClientStack.LindenCaps]`, so the grant is made before the section check
    // below returns (`MoapModule.cs` 88 and 101-118).
    crate::object_media::grant(&mut grants, config)?;
    // ExperienceModule registers the ten read caps from RegionLoaded's
    // OnRegisterCaps when `[Experience] Enabled` reads as the string `true`,
    // on the region's own event and independent of the `[ClientStack.LindenCaps]`
    // section below. Its `Initialise` reads `Enabled` with `GetString` and a
    // string compare, which throws nothing, so the grant returns no error the
    // way the media grant's Nini `GetBoolean` throw does.
    crate::experience_caps::grant(&mut grants, config);
    if !config.section_names().any(|name| name == SECTION) {
        return Ok(grants);
    }
    // EstateAccessCapModule.Initialise (EstateAccess.cs 54-68) enables the
    // cap when Cap_EstateAccess is non-empty and neither "false" (ignore
    // case) nor "0"; RegisterCaps (127-135) then registers the local
    // handler whatever the value is — unlike the asset caps below, the
    // value is never a URL here, and an external value still gets the
    // local handler. The shipped defaults carry "localhost"
    // (RegionServerDefaults.ini 924), so the cap is on in a stock region.
    let estate_access = cap_setting(config, "Cap_EstateAccess", "");
    if !estate_access.is_empty()
        && !estate_access.eq_ignore_ascii_case("false")
        && estate_access != "0"
    {
        grants.grant("EstateAccess", CapTarget::Local);
    }
    let descendents = cap_setting(config, "Cap_FetchInventoryDescendents2", "");
    if !descendents.is_empty() {
        local_or_external(&mut grants, "FetchInventoryDescendents2", descendents);
    }
    let library_descendents = cap_setting(config, "Cap_FetchLibDescendents2", "");
    if !library_descendents.is_empty() {
        local_or_external(&mut grants, "FetchLibDescendents2", library_descendents);
    }
    // RegisterCaps calls the local helper only. The helper's external branch
    // is unreachable, so a configured external URL is not granted.
    let fetch_items = cap_setting(config, "Cap_FetchInventory2", "");
    if fetch_items == "localhost" {
        grants.grant("FetchInventory2", CapTarget::Local);
        if cap_setting(config, "Cap_FetchLib2", "localhost") == "localhost" {
            grants.grant("FetchLib2", CapTarget::Local);
        }
    }
    // UploadBakedTexture registers on its own. An empty asset section still
    // grants it, and a missing asset section returns before the texture caps.
    let baked = cap_setting(config, "Cap_UploadBakedTexture", "");
    if baked == "localhost" {
        grants.grant("UploadBakedTexture", CapTarget::Local);
    } else if !baked.trim().is_empty() {
        grants.grant("UploadBakedTexture", CapTarget::External(baked.to_owned()));
    }
    let texture = cap_setting(config, "Cap_GetTexture", "");
    let mesh = cap_setting(config, "Cap_GetMesh", "");
    let mesh2 = cap_setting(config, "Cap_GetMesh2", "");
    let asset = cap_setting(config, "Cap_GetAsset", "");
    if texture.is_empty() && mesh.is_empty() && mesh2.is_empty() && asset.is_empty() {
        return Ok(grants);
    }
    // GetTexture's external branch registers the string even when it is empty,
    // once another asset cap has enabled the module.
    if texture == "localhost" {
        grants.grant("GetTexture", CapTarget::Local);
    } else {
        grants.grant("GetTexture", CapTarget::External(texture.to_owned()));
    }
    optional_asset(&mut grants, "GetMesh", mesh);
    optional_asset(&mut grants, "GetMesh2", mesh2);
    optional_asset(&mut grants, "ViewerAsset", asset);
    Ok(grants)
}

fn cap_setting<'a>(config: &'a Config, key: &str, default: &'a str) -> &'a str {
    config.get(SECTION, key).unwrap_or(default)
}

fn local_or_external(grants: &mut CapGrantSet, name: &str, url: &str) {
    if url == "localhost" {
        grants.grant(name, CapTarget::Local);
    } else {
        grants.grant(name, CapTarget::External(url.to_owned()));
    }
}

fn optional_asset(grants: &mut CapGrantSet, name: &str, url: &str) {
    if url == "localhost" {
        grants.grant(name, CapTarget::Local);
    } else if !url.is_empty() {
        grants.grant(name, CapTarget::External(url.to_owned()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grants(text: &str) -> CapGrantSet {
        cap_grants(&Config::parse(text).unwrap()).unwrap()
    }

    #[test]
    fn a_missing_section_grants_the_unconditional_caps() {
        // BunchOfCaps' upload and region-info caps and LandManagementModule's
        // parcel-id and parcel-properties caps are registered on every region;
        // the client-stack caps are not, without the section.
        let grants = grants("[Startup]\n");
        assert!(grants.contains("NewFileAgentInventory"));
        assert!(grants.contains("RemoteParcelRequest"));
        assert!(grants.contains("ParcelPropertiesUpdate"));
        assert!(grants.contains("DispatchRegionInfo"));
        assert!(!grants.contains("FetchInventoryDescendents2"));
        assert!(!grants.contains("GetTexture"));
    }

    /// `ExperienceModule.RegisterCaps` fires on the region's own
    /// `OnRegisterCaps` event, so the ten read names and — since Q644, which
    /// ports the cap's GET — `ExperiencePreferences` are granted without the
    /// `[ClientStack.LindenCaps]` section and are absent whenever
    /// `Initialise`'s string compare reads off. This is the wiring test for
    /// the grant call in [`cap_grants`]: dropping that call, or moving it
    /// below the section check, fails here rather than passing every other
    /// test.
    #[test]
    fn the_experience_read_caps_need_their_own_section_alone() {
        const READ: [&str; 10] = [
            "GetExperiences",
            "GetAdminExperiences",
            "GetCreatorExperiences",
            "GetExperienceInfo",
            "IsExperienceAdmin",
            "IsExperienceContributor",
            "RegionExperiences",
            "GroupExperiences",
            "FindExperienceByName",
            "ExperienceQuery",
        ];
        // Q644 grants the preferences name for the cap's GET; its PUT and
        // DELETE are Q669's.
        const PREFS: &str = "ExperiencePreferences";
        // The remaining write half is P5.51c (Q669); this row grants none.
        const LATER: [&str; 3] = ["AgentExperiences", "UpdateExperience", "GetMetadata"];
        for text in [
            "[Startup]\n[Experience]\nEnabled = true\n",
            "[Startup]\n[ClientStack.LindenCaps]\n[Experience]\nEnabled = true\n",
        ] {
            let granted = grants(text);
            for name in READ.iter().copied().chain([PREFS]) {
                assert!(granted.contains(name), "{name} missing from {text:?}");
            }
            for name in LATER {
                assert!(!granted.contains(name), "{name} is not this row's");
            }
        }
        // Every shape the pin's `GetString` compare reads off, including the
        // value a quoted config entry carries with its inner spaces.
        for text in [
            "[Startup]\n",
            "[Experience]\n",
            "[Experience]\nEnabled = false\n",
            "[Experience]\nEnabled = True\n",
            "[Experience]\nEnabled = 1\n",
            "[Experience]\nEnabled = \" true \"\n",
        ] {
            let granted = grants(text);
            for name in READ.iter().chain(LATER.iter()).chain([PREFS].iter()) {
                assert!(!granted.contains(name), "{name} granted by {text:?}");
            }
        }
    }

    #[test]
    fn shipped_defaults_are_local_handlers() {
        let text = "\
[ClientStack.LindenCaps]
Cap_FetchInventoryDescendents2 = localhost
Cap_FetchInventory2 = localhost
Cap_FetchLibDescendents2 = localhost
Cap_FetchLib2 = localhost
Cap_GetTexture = localhost
Cap_GetMesh = localhost
Cap_GetMesh2 = localhost
Cap_GetAsset = localhost
";
        let grants = grants(text);
        for name in [
            "FetchInventoryDescendents2",
            "FetchInventory2",
            "FetchLibDescendents2",
            "FetchLib2",
            "GetTexture",
            "GetMesh",
            "GetMesh2",
            "ViewerAsset",
            "NewFileAgentInventory",
        ] {
            assert!(grants.contains(name), "{name}");
        }
    }

    #[test]
    fn an_external_fetch_inventory2_url_is_not_registered() {
        let grants = grants(
            "[ClientStack.LindenCaps]\nCap_FetchInventory2 = http://assets.example/inv\nCap_FetchLib2 = localhost\n",
        );
        assert!(!grants.contains("FetchInventory2"));
        assert!(!grants.contains("FetchLib2"));
    }

    #[test]
    fn fetch_lib2_waits_for_fetch_inventory2() {
        let grants = grants("[ClientStack.LindenCaps]\nCap_FetchLib2 = localhost\n");
        assert!(!grants.contains("FetchLib2"));
    }

    #[test]
    fn an_empty_get_texture_is_registered_when_another_asset_cap_enables_the_module() {
        let grants = grants("[ClientStack.LindenCaps]\nCap_GetMesh = localhost\n");
        assert!(grants.contains("GetMesh"));
        assert!(grants.contains("GetTexture"));
        assert!(!grants.contains("ViewerAsset"));
    }

    fn baked_target(text: &str) -> Option<CapTarget> {
        grants(text)
            .iter()
            .find(|(name, _)| *name == "UploadBakedTexture")
            .map(|(_, target)| target.clone())
    }

    fn estate_access_target(text: &str) -> Option<CapTarget> {
        grants(text)
            .iter()
            .find(|(name, _)| *name == "EstateAccess")
            .map(|(_, target)| target.clone())
    }

    /// `RegisterCaps` at the pin for each `Cap_EstateAccess` value
    /// (`fixtures/estate-access/cases.json`, `registration` rows). The pin's
    /// final registration is the row's `module_enabled_after_region_loaded`
    /// with its estate module present; the value itself never reaches the URL
    /// — every registered row is the local handler on a random path
    /// (`path_is_uuid`), an external value included.
    #[test]
    fn estate_access_grants_follow_the_pinned_registration() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/estate-access/cases.json"
        );
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let rows = document["registration"].as_array().unwrap();
        assert_eq!(rows.len(), 12);
        for row in rows {
            let label = row["label"].as_str().unwrap();
            // `RegionLoaded` (EstateAccess.cs 90-109) stood the module down
            // because this harness scene has no estate module; a running
            // region always has one, and the policy grants from the config
            // alone (docs/found/Q718.md).
            if label == "no-estate-module" {
                continue;
            }
            let config = row["config"].as_str().unwrap();
            let text = match row["setting_read"].as_str() {
                // The value the pin read, from the shipped defaults file or
                // the section line alike; the empty one is the missing key
                // the ini read answers with.
                Some(value) => {
                    format!("[ClientStack.LindenCaps]\nCap_EstateAccess = \"{value}\"\n")
                }
                None if config.contains("without Cap_EstateAccess") => {
                    "[ClientStack.LindenCaps]\n".to_owned()
                }
                None => "[Startup]\n".to_owned(),
            };
            let granted = row["granted"].as_array().unwrap();
            let expected = if row["module_enabled_after_region_loaded"].as_bool().unwrap()
                && row["estate_module"].as_bool().unwrap()
            {
                assert_eq!(granted.len(), 1, "{label}");
                assert_eq!(granted[0]["name"].as_str().unwrap(), "EstateAccess");
                assert!(granted[0]["path_is_uuid"].as_bool().unwrap(), "{label}");
                assert!(
                    granted[0]["listener_has_path"].as_bool().unwrap(),
                    "{label}"
                );
                Some(CapTarget::Local)
            } else {
                assert!(granted.is_empty(), "{label}");
                None
            };
            assert_eq!(estate_access_target(&text), expected, "{label}");
        }
    }

    /// The shipped defaults carry the setting (`RegionServerDefaults.ini`
    /// 924), so a stock region registers the cap.
    #[test]
    fn the_shipped_default_grants_the_cap() {
        let text = "[ClientStack.LindenCaps]\nCap_EstateAccess = \"localhost\"\n";
        assert_eq!(estate_access_target(text), Some(CapTarget::Local));
    }

    /// `RegisterCaps` at the pin for each `Cap_UploadBakedTexture` value
    /// (`fixtures/viewer-bakes/cases.json`, `upload.registration`).
    #[test]
    fn baked_upload_grants_follow_the_pinned_registration() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/viewer-bakes/cases.json"
        );
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let rows = document["upload"]["registration"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        for row in rows {
            let setting = row["setting"].as_str().unwrap();
            let text =
                format!("[ClientStack.LindenCaps]\nCap_UploadBakedTexture = \"{setting}\"\n");
            let expected = if row["local"].as_bool().unwrap() {
                assert!(row["local_path_is_uuid"].as_bool().unwrap());
                assert!(row["listener_has_path"].as_bool().unwrap());
                Some(CapTarget::Local)
            } else {
                row["external"]
                    .as_str()
                    .map(|url| CapTarget::External(url.to_owned()))
            };
            assert_eq!(baked_target(&text), expected, "{setting:?}");
        }
    }

    #[test]
    fn localhost_baked_upload_is_a_local_handler_without_asset_caps() {
        let text = "[ClientStack.LindenCaps]\nCap_UploadBakedTexture = localhost\n";
        assert_eq!(baked_target(text), Some(CapTarget::Local));
        assert!(!grants(text).contains("GetTexture"));
    }

    #[test]
    fn an_external_baked_upload_keeps_the_raw_url() {
        assert_eq!(
            baked_target(
                "[ClientStack.LindenCaps]\nCap_UploadBakedTexture = http://bakes.example/up\n"
            ),
            Some(CapTarget::External("http://bakes.example/up".to_owned()))
        );
    }

    #[test]
    fn a_padded_localhost_baked_upload_is_external() {
        assert_eq!(
            baked_target("[ClientStack.LindenCaps]\nCap_UploadBakedTexture = \" localhost\"\n"),
            Some(CapTarget::External(" localhost".to_owned()))
        );
    }

    #[test]
    fn whitespace_or_empty_baked_upload_is_not_granted() {
        for text in [
            "[ClientStack.LindenCaps]\nCap_UploadBakedTexture = \"   \"\n",
            "[ClientStack.LindenCaps]\nCap_UploadBakedTexture =\n",
            "[ClientStack.LindenCaps]\n",
        ] {
            let grants = grants(text);
            assert!(
                !grants.contains("UploadBakedTexture"),
                "{text:?} granted {}",
                grants
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
                    .join(",")
            );
        }
    }
}
