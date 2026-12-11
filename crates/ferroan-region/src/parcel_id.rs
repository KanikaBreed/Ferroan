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
// Ported to Rust for Ferroan from:
//   Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs (RemoteParcelRequest, 2212-2291)
//   Source/OpenSim.Framework.Servers.HttpServer/SimpleOSDMapHandler.cs (Handle, 88-133)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `RemoteParcelRequest` cap: resolve a viewer point to a `parcel_id`.
//!
//! `LandManagementModule.EventManagerOnRegisterCaps` registers the cap as a
//! POST `SimpleOSDMapHandler` (`LandManagementModule.cs` 2085). The handler
//! reads a `location` array and an optional `region_handle` OSDBinary or
//! `region_id` OSDUUID, and answers `{"parcel_id": …}` through
//! `LLSDxmlEncode2` (`LandManagementModule.cs` 2286-2290). A thrown exception,
//! a body that is not an LLSD map, or a `location` array too short for its
//! `olist[0]`/`olist[1]` reads answer HTTP 400; `SimpleOSDMapHandler.Handle`
//! answers 404 to any other method.
//!
//! This is Q701a, the local branches. A `region_handle` equal to this region's
//! handle, or a `region_id` equal to this region's id, resolves the clipped
//! lookup at the point: the parcel's `LandData.FakeID` when one is there, or
//! `Util.BuildFakeParcelID` for the missing-parcel synthetic id. The remote
//! branches — `GetRegionByPosition`, `GetRegionByUUID`, `GetRegionByHandle` and
//! `ILandService.GetLandData` — are Q701c, which waits on the land-service
//! connector and the Phase 1 grid rows; until then a remote handle or id
//! answers the zero id, which is what the C# answers when its grid lookup
//! finds no region.

use std::sync::Arc;

use axum::http::StatusCode;
use ferroan_client::{CapAnswer, CapExchange, CapService};
use ferroan_llsd::{Llsd, from_xml};
use ferroan_scene::TerrainFrame;
use ferroan_scene::land_id::{build_fake_parcel_id, bytes_to_u64_big};
use ferroan_scene::parcels::ParcelMap;
use uuid::Uuid;

/// The cap name `EventManagerOnRegisterCaps` registers.
const CAP_NAME: &str = "RemoteParcelRequest";
/// `HttpResponse.DefaultContentType` (`OSHttpServer/HttpResponse.cs` 10).
/// `RemoteParcelRequest` sets no content type, so every answer carries it.
const DEFAULT_MIME: &str = "text/html;charset=UTF-8";

/// Resolves one region's `RemoteParcelRequest` cap.
pub struct ParcelIdCaps {
    /// The region frame, for its parcel map. `None` before the frame is up, or
    /// for a region with no parcel map: the clipped lookup then finds nothing
    /// and every local point answers the synthetic id.
    frame: Option<Arc<TerrainFrame>>,
    /// `RegionInfo.RegionHandle`, as `RegionConfig::handle` packs it.
    region_handle: u64,
    /// `RegionInfo.RegionID`, as `RegionConfig::id` carries it.
    region_id: Uuid,
}

impl ParcelIdCaps {
    pub fn new(frame: Option<Arc<TerrainFrame>>, region_handle: u64, region_id: Uuid) -> Self {
        Self {
            frame,
            region_handle,
            region_id,
        }
    }

    pub fn service(self: &Arc<Self>) -> CapService {
        let this = Arc::clone(self);
        Arc::new(move |exchange| {
            let this = Arc::clone(&this);
            Box::pin(async move { this.handle(exchange) })
        })
    }

    fn handle(&self, exchange: CapExchange) -> CapAnswer {
        if exchange.name != CAP_NAME {
            return CapAnswer::miss();
        }
        // SimpleOSDMapHandler.Handle answers 404 to a method other than POST.
        if exchange.method != "POST" {
            return status(StatusCode::NOT_FOUND, Vec::new());
        }
        // The body must deserialize to an OSDMap; a failure or a non-map
        // answer is the handler's 400.
        let Ok(parsed) = from_xml(&exchange.body) else {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        };
        if !matches!(parsed, Llsd::Map(_)) {
            return status(StatusCode::BAD_REQUEST, Vec::new());
        }
        let map = self.frame.as_deref().and_then(TerrainFrame::parcels);
        match resolve(map, self.region_handle, self.region_id, &parsed) {
            Outcome::BadRequest => status(StatusCode::BAD_REQUEST, Vec::new()),
            Outcome::Reply(parcel_id) => status(StatusCode::OK, parcel_id_reply(parcel_id)),
        }
    }
}

/// What a resolved request answers: a parcel id, or the cap's 400.
enum Outcome {
    Reply(Uuid),
    BadRequest,
}

/// `RemoteParcelRequest`'s body, `LandManagementModule.cs` 2212-2291.
fn resolve(map: Option<&ParcelMap>, region_handle: u64, region_id: Uuid, body: &Llsd) -> Outcome {
    // A missing `location`, or one that is not an array, leaves the id zero:
    // the C# `if (... tmp is OSDArray olist)` simply does not run.
    let Llsd::Array(items) = body.get("location") else {
        return Outcome::Reply(Uuid::nil());
    };
    // `olist[0]` and `olist[1]` throw IndexOutOfRange on a short array, which
    // the handler's catch turns into a 400.
    if items.len() < 2 {
        return Outcome::BadRequest;
    }
    let x = items[0].as_f64() as u32;
    let y = items[1].as_f64() as u32;

    // region_handle is tried first; region_id only when it is not a binary.
    if let Llsd::Binary(handle) = body.get("region_handle") {
        let requested = bytes_to_u64_big(handle);
        if requested == region_handle {
            return Outcome::Reply(local(map, region_handle, x, y));
        }
        // A remote handle needs GetRegionByPosition, which is Q701c.
        return Outcome::Reply(Uuid::nil());
    }
    if let Llsd::Uuid(requested) = body.get("region_id") {
        if *requested == region_id {
            return Outcome::Reply(local(map, region_handle, x, y));
        }
        // A remote id needs GetRegionByUUID, which is Q701c.
        return Outcome::Reply(Uuid::nil());
    }
    // Neither region named: the C# leaves the id zero.
    Outcome::Reply(Uuid::nil())
}

/// The local point: the parcel's fake id where the clipped lookup finds one,
/// the synthetic id where it does not.
fn local(map: Option<&ParcelMap>, region_handle: u64, x: u32, y: u32) -> Uuid {
    let Some(map) = map else {
        return build_fake_parcel_id(region_handle, x, y);
    };
    match map.at_metres_clipped(x as f32, y as f32) {
        Some(parcel) => map
            .parcel_fake_id(region_handle, parcel.local_id)
            .unwrap_or_else(|| build_fake_parcel_id(region_handle, x, y)),
        None => build_fake_parcel_id(region_handle, x, y),
    }
}

/// `LLSDxmlEncode2`'s reply, `LandManagementModule.cs` 2286-2290 over
/// `LLSDxmlEncode.AddElem(string, UUID)` (`LLSDxmlEncode.cs` 656-670): a map
/// with one `parcel_id` key. The zero id is a self-closing `<uuid />`; the
/// probe in `tools/parcel-id-oracle` confirms both forms byte for byte.
fn parcel_id_reply(parcel_id: Uuid) -> Vec<u8> {
    let mut out = String::with_capacity(72);
    out.push_str("<llsd><map><key>parcel_id</key>");
    if parcel_id.is_nil() {
        out.push_str("<uuid />");
    } else {
        out.push_str("<uuid>");
        out.push_str(&parcel_id.to_string());
        out.push_str("</uuid>");
    }
    out.push_str("</map></llsd>");
    out.into_bytes()
}

fn status(status: StatusCode, body: Vec<u8>) -> CapAnswer {
    CapAnswer {
        handled: true,
        status,
        content_type: DEFAULT_MIME.to_owned(),
        body,
        content_range: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_client::{CapGrantSet, CapTarget, CapsRegistry};
    use ferroan_llsd::to_xml;
    use ferroan_scene::parcels::test_parcel_cover;

    // 0x0001000000010000 = (256*256 << 32) | (256*256), the handle the probe
    // and tools/parcel-id-oracle use.
    const HANDLE: u64 = 281474976776192;
    const REGION: Uuid = uuid::uuid!("11111111-1111-1111-1111-111111111111");
    const OTHER: Uuid = uuid::uuid!("22222222-2222-2222-2222-222222222222");

    fn body_handle(x: f64, y: f64, handle: u64) -> Llsd {
        let mut body = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(x));
        loc.push(Llsd::Real(y));
        body.insert("location", loc);
        body.insert("region_handle", Llsd::Binary(handle.to_be_bytes().to_vec()));
        body
    }

    fn body_region_id(x: f64, y: f64, region: Uuid) -> Llsd {
        let mut body = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(x));
        loc.push(Llsd::Real(y));
        body.insert("location", loc);
        body.insert("region_id", Llsd::Uuid(region));
        body
    }

    #[test]
    fn reply_matches_the_pinned_llsdxmlencode2() {
        // tools/parcel-id-oracle "reply" lines, runtime 10.0.15.
        assert_eq!(
            parcel_id_reply(build_fake_parcel_id(HANDLE, 4, 8)),
            b"<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-0400-000008000000</uuid></map></llsd>"
        );
        assert_eq!(
            parcel_id_reply(Uuid::nil()),
            b"<llsd><map><key>parcel_id</key><uuid /></map></llsd>"
        );
    }

    #[test]
    fn a_local_handle_resolves_the_parcels_fake_id() {
        // One parcel covers the whole 256 m region, so its last cell is (63,63)
        // and its fake id packs 63*4 = 252 on each axis.
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        let body = body_handle(4.0, 8.0, HANDLE);
        match resolve(Some(&map), HANDLE, REGION, &body) {
            // fixtures/parcel-id/cases.txt: handle 281474976776192, x=252, y=252.
            Outcome::Reply(id) => assert_eq!(
                id.to_string(),
                "00000100-0000-0100-fc00-0000fc000000",
                "the clipped point finds parcel 1 and answers its fake id"
            ),
            Outcome::BadRequest => panic!("a local handle is not a bad request"),
        }
    }

    #[test]
    fn a_local_id_resolves_too() {
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        let body = body_region_id(4.0, 8.0, REGION);
        // fixtures/parcel-id/cases.txt: handle 281474976776192, x=252, y=252.
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &body),
            Outcome::Reply(id) if id.to_string() == "00000100-0000-0100-fc00-0000fc000000"
        ));
    }

    #[test]
    fn a_missing_parcel_answers_the_synthetic_id() {
        // No parcel map: the clipped lookup finds nothing, so the point itself
        // is packed into the synthetic id.
        let body = body_handle(4.0, 8.0, HANDLE);
        // fixtures/parcel-id/cases.txt: handle 281474976776192, x=4, y=8.
        assert!(matches!(
            resolve(None, HANDLE, REGION, &body),
            Outcome::Reply(id) if id.to_string() == "00000100-0000-0100-0400-000008000000"
        ));
    }

    #[test]
    fn a_remote_handle_or_id_answers_the_zero_id() {
        // Q701c owns the grid lookups; until then a remote region is the C#
        // grid-not-found case, the zero id.
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        let remote_handle = body_handle(4.0, 8.0, HANDLE ^ 0xdead);
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &remote_handle),
            Outcome::Reply(id) if id.is_nil()
        ));
        let remote_id = body_region_id(4.0, 8.0, OTHER);
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &remote_id),
            Outcome::Reply(id) if id.is_nil()
        ));
    }

    #[test]
    fn a_point_without_a_region_or_a_short_array() {
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        // No region_handle and no region_id: the C# leaves the id zero.
        let mut bare = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(4.0));
        loc.push(Llsd::Real(8.0));
        bare.insert("location", loc);
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &bare),
            Outcome::Reply(id) if id.is_nil()
        ));
        // A location that is not an array leaves the id zero too.
        let mut not_array = Llsd::new_map();
        not_array.insert("location", Llsd::Real(4.0));
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &not_array),
            Outcome::Reply(id) if id.is_nil()
        ));
        // A two-element floor: one element is the IndexOutOfRange 400.
        let mut short = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(4.0));
        short.insert("location", loc);
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &short),
            Outcome::BadRequest
        ));
    }

    /// A `region_handle` that is not an OSDBinary, or a `region_id` that is not
    /// an OSDUUID, is not an error. The pin reads each behind a type test —
    /// `LandManagementModule.cs` 2223 `args.TryGetValue("region_handle", out
    /// tmp) && tmp is OSDBinary` and 2260 `else if (args.TryGetValue("region_id",
    /// out tmp) && tmp is OSDUUID)` — so the `(byte[])tmp` cast at 2227 and the
    /// `AsUUID()` at 2262 never see a wrong-typed element and nothing throws. A
    /// wrong-typed handle falls through to the `region_id` branch, and a body
    /// that matches neither leaves `parcelID` at `new()`: HTTP 200 with the zero
    /// id. Answering 400 here would diverge from the reference.
    #[test]
    fn a_wrong_typed_region_element_falls_through_to_the_zero_id() {
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        let point_with = |key: &str, value: Llsd| {
            let mut body = Llsd::new_map();
            let mut loc = Llsd::new_array();
            loc.push(Llsd::Real(4.0));
            loc.push(Llsd::Real(8.0));
            body.insert("location", loc);
            body.insert(key, value);
            body
        };

        // A wrong-typed handle and no region id: the zero id, not a 400.
        assert!(matches!(
            resolve(
                Some(&map),
                HANDLE,
                REGION,
                &point_with("region_handle", Llsd::String("not a binary".to_owned()))
            ),
            Outcome::Reply(id) if id.is_nil()
        ));
        // A wrong-typed region id answers the zero id too.
        assert!(matches!(
            resolve(
                Some(&map),
                HANDLE,
                REGION,
                &point_with("region_id", Llsd::String("not a uuid".to_owned()))
            ),
            Outcome::Reply(id) if id.is_nil()
        ));
        // The fall-through still reaches `region_id`: a wrong-typed handle
        // beside this region's id resolves the point, so a port that answered
        // the zero id on sight of the wrong type fails here.
        let mut both = point_with("region_handle", Llsd::String("not a binary".to_owned()));
        both.insert("region_id", Llsd::Uuid(REGION));
        assert!(matches!(
            resolve(Some(&map), HANDLE, REGION, &both),
            Outcome::Reply(id) if !id.is_nil()
        ));
    }

    #[test]
    fn clipped_lookup_differs_from_the_truncating_one() {
        // x = 256 is one metre past a 256 m region. at_metres (the truncating
        // GetLandObject) refuses it; at_metres_clipped rounds and clamps into
        // the last cell, so the cap still finds the parcel.
        let map = test_parcel_cover(Uuid::from_u128(7), 0);
        assert!(map.at_metres(256.0, 0.0).is_none());
        assert!(map.at_metres_clipped(256.0, 0.0).is_some());
        // -1 clamps to the first cell rather than being refused.
        assert!(map.at_metres(-1.0, 0.0).is_none());
        assert!(map.at_metres_clipped(-1.0, 0.0).is_some());
    }

    fn caps(frame: Option<Arc<TerrainFrame>>) -> ParcelIdCaps {
        ParcelIdCaps::new(frame, HANDLE, REGION)
    }

    fn exchange(method: &str, body: Vec<u8>) -> CapExchange {
        CapExchange {
            name: CAP_NAME.to_owned(),
            path: "/CAPS/x0000/".to_owned(),
            method: method.to_owned(),
            query: String::new(),
            range: None,
            body,
            agent_id: Uuid::from_u128(9),
            peer: None,
        }
    }

    #[test]
    fn the_handler_answers_a_local_post_and_refuses_the_rest() {
        // frame None: the map is absent, so a local point is the synthetic id.
        let caps = caps(None);
        let body = to_xml(&body_region_id(4.0, 8.0, REGION));
        let answer = caps.handle(exchange("POST", body));
        assert!(answer.handled);
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.content_type, DEFAULT_MIME);
        // fixtures/parcel-id/cases.txt reply lines: handle 281474976776192,
        // x=4, y=8; and the zero id as a self-closing uuid.
        assert_eq!(
            answer.body,
            b"<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-0400-000008000000</uuid></map></llsd>"
        );

        // A remote id answers the zero id with a self-closing uuid.
        let answer = caps.handle(exchange("POST", to_xml(&body_region_id(4.0, 8.0, OTHER))));
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(
            answer.body,
            b"<llsd><map><key>parcel_id</key><uuid /></map></llsd>"
        );

        // Another method is the SimpleOSDMapHandler 404.
        let answer = caps.handle(exchange("GET", to_xml(&body_region_id(4.0, 8.0, REGION))));
        assert_eq!(answer.status, StatusCode::NOT_FOUND);

        // A body that is not an LLSD map is the 400.
        let answer = caps.handle(exchange(
            "POST",
            b"<llsd><array><integer>1</integer></array></llsd>".to_vec(),
        ));
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // Malformed LLSD is the 400.
        let answer = caps.handle(exchange("POST", b"not llsd at all".to_vec()));
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // A location array of one is the IndexOutOfRange 400.
        let mut short = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(4.0));
        short.insert("location", loc);
        let answer = caps.handle(exchange("POST", to_xml(&short)));
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);

        // Another cap's name is a miss, left to the next service.
        let mut other = exchange("POST", to_xml(&body_region_id(4.0, 8.0, REGION)));
        other.name = "FetchInventory2".to_owned();
        assert!(!caps.handle(other).handled);
    }

    /// The frame wiring, which every other test in this file leaves out: each
    /// of them builds the cap with `frame: None`, so neither `main.rs`'s
    /// `ParcelIdCaps::new(terrain.clone(), config.handle(), config.id)` nor the
    /// `self.frame.as_deref().and_then(TerrainFrame::parcels)` read in `handle`
    /// had a test behind it. A cap wired to `None`, or a `handle` that never
    /// looked at the frame, answered the point's synthetic id at every local
    /// point and the suite stayed green.
    ///
    /// This builds a real frame the way `load_terrain` does —
    /// `TerrainFrame::start_region` over the region's parcel map, with no
    /// heightmap — and asserts the parcel's own fake id comes back through
    /// `handle` on both branches that name this region. The frameless cap at
    /// the end answers the synthetic id for the same point, so the two
    /// assertions above only hold if the frame was read.
    #[test]
    fn the_frame_supplies_the_parcels_fake_id() {
        let frame = Arc::new(
            TerrainFrame::start_region(None, Some(test_parcel_cover(Uuid::from_u128(7), 0)))
                .expect("a region with no heightmap still starts a frame"),
        );
        // The frame carries the map, so the read in `handle` finds one.
        assert!(frame.parcels().is_some(), "the frame holds the parcel map");
        let framed = ParcelIdCaps::new(Some(Arc::clone(&frame)), HANDLE, REGION);

        // One parcel covers the whole 256 m region, so its last marked cell is
        // (63, 63) and its fake id packs 63 * 4 = 252 on each axis. Both the
        // `region_id` and the `region_handle` branch reach it through the
        // frame's map rather than through the point.
        // fixtures/parcel-id/cases.txt line 32: handle 281474976776192,
        // x=252, y=252.
        for body in [
            body_region_id(4.0, 8.0, REGION),
            body_handle(4.0, 8.0, HANDLE),
        ] {
            let answer = framed.handle(exchange("POST", to_xml(&body)));
            assert_eq!(answer.status, StatusCode::OK);
            assert_eq!(
                answer.body,
                b"<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-fc00-0000fc000000</uuid></map></llsd>",
                "the parcel's own fake id, not the synthetic id of the clicked point"
            );
        }

        // The contrast: the same point on a frameless cap answers the
        // synthetic id, which is what a dropped frame would make every local
        // point answer.
        // fixtures/parcel-id/cases.txt line 11: handle 281474976776192,
        // x=4, y=8.
        let answer = caps(None).handle(exchange("POST", to_xml(&body_region_id(4.0, 8.0, REGION))));
        assert_eq!(
            answer.body,
            b"<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-0400-000008000000</uuid></map></llsd>",
            "a frameless cap answers the synthetic id, so the two above prove the frame was read"
        );
    }

    /// The cap through the real HTTP path: the seed answers the cap's URL and a
    /// POST to that URL is answered by `handle`, the way `BakeUploads`'
    /// end-to-end test does for `UploadBakedTexture`. With no frame the parcel
    /// map is absent, so a local region id answers the synthetic id, a remote
    /// one the zero id, and a short `location` the 400.
    #[tokio::test]
    async fn the_cap_answers_a_parcel_id_over_http() {
        use std::net::SocketAddr;
        let caps = Arc::new(ParcelIdCaps::new(None, HANDLE, REGION));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let base = format!("http://{address}");
        let mut grants = CapGrantSet::default();
        grants.grant("RemoteParcelRequest", CapTarget::Local);
        let registry = CapsRegistry::with_grants(&base, grants, Some(caps.service())).unwrap();
        let viewer = Uuid::from_u128(1);
        registry
            .register_agent(&format!("/CAPS/{viewer}0000/"), viewer)
            .unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                registry
                    .router()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let client = reqwest::Client::new();
        let mut names = Llsd::new_array();
        names.push(Llsd::String("RemoteParcelRequest".to_owned()));
        let seeded = client
            .post(format!("{base}/CAPS/{viewer}0000/"))
            .header("content-type", "application/llsd+xml")
            .body(to_xml(&names))
            .send()
            .await
            .unwrap();
        assert_eq!(seeded.status(), reqwest::StatusCode::OK);
        let seed_map = ferroan_llsd::from_xml(&seeded.bytes().await.unwrap()).unwrap();
        let url = seed_map.get("RemoteParcelRequest").as_str().to_owned();
        assert!(url.starts_with(&base), "{url}");

        // A local region id with no parcel map answers the synthetic id.
        let local = client
            .post(&url)
            .body(to_xml(&body_region_id(4.0, 8.0, REGION)))
            .send()
            .await
            .unwrap();
        assert_eq!(local.status(), reqwest::StatusCode::OK);
        assert_eq!(
            local.text().await.unwrap(),
            "<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-0400-000008000000</uuid></map></llsd>"
        );

        // A remote region id answers the zero id.
        let remote = client
            .post(&url)
            .body(to_xml(&body_region_id(4.0, 8.0, OTHER)))
            .send()
            .await
            .unwrap();
        assert_eq!(remote.status(), reqwest::StatusCode::OK);
        assert_eq!(
            remote.text().await.unwrap(),
            "<llsd><map><key>parcel_id</key><uuid /></map></llsd>"
        );

        // A location array of one is the IndexOutOfRange 400.
        let mut short = Llsd::new_map();
        let mut loc = Llsd::new_array();
        loc.push(Llsd::Real(4.0));
        short.insert("location", loc);
        let refused = client.post(&url).body(to_xml(&short)).send().await.unwrap();
        assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
    }

    /// The production arrangement: `main.rs` registers this service ahead of the
    /// viewer-bake and fetch caps
    /// (`compose(parcel_caps.service(), compose(bakes.service(), fetch.service()))`),
    /// so the composition must answer this cap itself and pass every other name
    /// on to the fallback. `compose` has no test of its own, and a composition
    /// that swallowed a miss would take the bake and fetch caps down with it:
    /// this cap is the only one of the three a viewer asks for rarely.
    #[tokio::test]
    async fn the_composition_answers_this_cap_and_passes_the_rest_on() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        let fallback: CapService = Arc::new(move |_exchange: CapExchange| {
            let counter = Arc::clone(&counter);
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                CapAnswer {
                    handled: true,
                    status: StatusCode::OK,
                    content_type: "text/plain".to_owned(),
                    body: b"fallback".to_vec(),
                    content_range: None,
                }
            })
        });
        let composed = crate::viewer_bakes::compose(Arc::new(caps(None)).service(), fallback);

        // This cap is answered here, with the recorded reply, and the fallback
        // never runs for it.
        let answer = composed(exchange("POST", to_xml(&body_region_id(4.0, 8.0, REGION)))).await;
        assert!(answer.handled);
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(
            answer.body,
            b"<llsd><map><key>parcel_id</key><uuid>00000100-0000-0100-0400-000008000000</uuid></map></llsd>"
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // A name this service does not own reaches the fallback, which answers
        // it: a composition that dropped the miss would leave it unanswered.
        let mut other = exchange("POST", to_xml(&body_region_id(4.0, 8.0, REGION)));
        other.name = "UploadBakedTexture".to_owned();
        let answer = composed(other).await;
        assert!(answer.handled);
        assert_eq!(answer.body, b"fallback");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}
