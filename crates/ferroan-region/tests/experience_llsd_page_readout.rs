// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `FindExperienceByName`'s reply bound is charged as the page body grows, and
//! this is the witness that the charge — and not only the final check in
//! `llsd_reply` — refuses a page wider than the bound.
//!
//! A separate test binary, and one test inside it, for the reasons
//! `experience_llsd_readout.rs` gives in full: the counter is process global
//! and the lib binary's other tests move it, and the ring — the only surface
//! carrying the `observed` value, so the only witness of which arm refused —
//! logs once per 60 seconds per id. One test here is the only raiser of
//! `region.experience-llsd` in this process.
//!
//! What the witness is, and the one thing this file's rows are not. The handler
//! pages over the service's rows and writes one map per row in the window, and
//! `page_size` is a crafted `int` from the query: a page wider than the result
//! takes every row the service answered. The connector bounds the service
//! reply at 1 MiB, so the window is bounded by the rows' density — the map this
//! handler writes per row is a few hundred bytes of markup over whatever the
//! row carried, so a reply of dense rows builds a body many times the reply's
//! own size. The recorded fixture's rows carry all ten fields at about 500
//! bytes a row and their pages stay inside the bound; these rows carry one
//! field each, the densest shape `ExperienceInfo::from_form` accepts, so 7,000
//! of them fit the reply bound and the full body would be about 4.5 MiB against
//! the 2 MiB bound. The charge refuses at the first map that crosses and the
//! ring's `observed` is that body. Delete the charge from the page loop and the
//! final check answers the same 400 and moves the same counter, but its
//! `observed` is the whole 4.5 MiB — far past the slack below — and this test
//! goes red.
//!
//! So the witness proves the charge fires on a reply the connector accepts, and
//! it does not claim the pinned service answers rows this dense; the bytes the
//! pin's handler writes for a recorded row are
//! `every_recorded_cap_answers_the_pinned_bytes` in `../src/experience_caps.rs`,
//! and [Q643's found record](../../../docs/found/Q643.md) carries the same
//! limitation `../src/object_media.rs`'s bound test records for its own floor.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use axum::http::StatusCode;
use ferroan_client::{CapExchange, CapService};
use ferroan_config::Config;
use ferroan_region::experience::ExperienceClient;
use ferroan_region::experience_caps::{ExperienceCaps, FIND_EXPERIENCE_BY_NAME};
use ferroan_region::groups::GroupsClient;
use uuid::Uuid;

/// The bound `region.experience-llsd` documents, as a literal, for the reason
/// `experience_llsd_readout.rs` gives.
const EXPERIENCE_LLSD: u64 = 2 * 1024 * 1024;

/// The id every row carries, the densest shape the model parses: one field, the
/// other nine default.
const ID: &str = "66666666-6666-4666-8666-666666666666";
/// The rows in the reply. 7,000 of them at about 106 bytes a row are about
/// 742 KiB, inside the connector's 1 MiB reply bound, and 7,000 maps of about
/// 640 bytes are about 4.5 MiB of body — four times the slack below.
const ROWS: usize = 7_000;
/// The page width: wider than the result, so the window takes every row, as a
/// crafted `page_size` does at the pin.
const PAGE_SIZE: &str = "10000";
/// One map's markup over its row: the keys, the three other uuids, the
/// html-encoded extended metadata and the two hardcoded integers, each field
/// empty or default. The slack is six times over that, and the whole body is
/// thousands of maps past it.
const MAP_SLACK: u64 = 4 * 1024;

/// A loopback service answering every post with one fixed reply. The reply's
/// shape is the capture's `experience_i type="List"` rows at the densest field
/// count and its size is the test's.
struct ReplyStub {
    reply: Vec<u8>,
}

impl ReplyStub {
    async fn spawn(reply: Vec<u8>) -> (u16, tokio::task::JoinHandle<()>) {
        let stub = Arc::new(ReplyStub { reply });
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let served = Arc::clone(&stub);
        let app = axum::Router::new().route(
            "/experience",
            axum::routing::post(move || {
                let state = Arc::clone(&served);
                async move {
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/xml")],
                        state.reply.clone(),
                    )
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        (port, task)
    }
}

fn service_reply() -> Vec<u8> {
    let mut rows = String::new();
    for index in 0..ROWS {
        rows.push_str(&format!(
            "<experience_{index} type=\"List\"><public_id>{ID}</public_id></experience_{index}>"
        ));
    }
    format!("<?xml version=\"1.0\"?><ServerResponse>{rows}</ServerResponse>").into_bytes()
}

/// The `refuse` counter `ferroan_diag` keeps for one limit id, read from the
/// metrics text the region's status serves.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The `observed` value of the ring's one `refuse` line for this id, for the
/// reason `experience_llsd_readout.rs` gives.
fn refuse_observed(id: &str) -> Option<u64> {
    let needle = format!("limit {id} hard refuse ");
    ferroan_diag::render()
        .lines()
        .filter_map(|line| line.strip_prefix(&needle))
        .find_map(|rest| {
            rest.split(" observed=")
                .nth(1)?
                .split(|ch: char| !ch.is_ascii_digit())
                .next()?
                .parse()
                .ok()
        })
}

fn exchange(query: String) -> CapExchange {
    CapExchange {
        name: FIND_EXPERIENCE_BY_NAME.to_owned(),
        path: format!("/caps/{FIND_EXPERIENCE_BY_NAME}"),
        method: "GET".to_owned(),
        query,
        range: None,
        body: Vec::new(),
        agent_id: Uuid::nil(),
        peer: None,
    }
}

#[tokio::test]
async fn the_page_charge_refuses_at_the_bound_and_reports_the_body_it_refused() {
    let (port, task) = ReplyStub::spawn(service_reply()).await;
    let config = Config::parse(&format!(
        "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
         [ExperienceService]\nExperienceServerURI = http://127.0.0.1:{port}\n"
    ))
    .unwrap();
    let client = ExperienceClient::open(&config).await.unwrap();
    assert!(client.enabled(), "the connector did not open");
    let caps = Arc::new(ExperienceCaps::new(client, GroupsClient::default()));
    let service: CapService = caps.service();

    // The control: a page five rows wide is inside the bound whatever the reply
    // holds, and is answered as built reporting nothing.
    let before = refuse_hits("region.experience-llsd");
    let control = service(exchange("page_size=5".to_string())).await;
    assert_eq!(
        control.status,
        StatusCode::OK,
        "five rows are inside the bound"
    );
    assert_eq!(
        refuse_hits("region.experience-llsd"),
        before,
        "an admissible page reports nothing"
    );

    // The request the bound is for: a page wider than the result takes all
    // 7,000 rows, about 4.5 MiB of body against a 2 MiB bound, and the charge
    // must refuse it at the first map that crosses, reporting the body it
    // refused at that point and not the whole page.
    let refusal = service(exchange(format!("page_size={PAGE_SIZE}"))).await;
    assert_eq!(refusal.status, StatusCode::BAD_REQUEST);
    assert!(refusal.body.is_empty());
    assert!(refusal.handled);
    assert_eq!(
        refuse_hits("region.experience-llsd"),
        before + 1,
        "the refusal was reported once"
    );
    let observed = refuse_observed("region.experience-llsd")
        .expect("the ring holds this binary's one refusal for the id");
    assert!(
        observed > EXPERIENCE_LLSD,
        "the body the charge refused crossed the bound: {observed}"
    );
    assert!(
        observed <= EXPERIENCE_LLSD + MAP_SLACK,
        "the charge refused at the first map past the bound ({observed}), not \
         at the whole {ROWS}-row page — delete the charge in find_by_name's \
         loop and this is the assertion that goes red"
    );
    task.abort();
}
