// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `GetExperienceInfo`'s reply bound is charged as the body grows, and this is
//! the witness that the charge — and not only the final check in `llsd_reply` —
//! refuses a request that repeats one resolved id.
//!
//! A separate test binary, and one test inside it, for the reasons
//! `../../ferroan-http/tests/xml_depth_readout.rs` gives and one more. The
//! counter reason: `ferroan_diag`'s counters are process global and cargo runs
//! one binary's tests in parallel threads, so a delta measured inside
//! `../src/experience_caps.rs`'s lib binary counts the hits of every other test
//! that drives a refusal there. The ring reason, which is the one that forces
//! this file to exist on its own: the ring is the only surface that carries the
//! `observed` value, and so the only witness of *which* arm refused, and it
//! logs once per 60 seconds per id (`ferroan_diag::RATE_INTERVAL`). One test
//! here is the only raiser of `region.experience-llsd` in this process, so its
//! refusal is the first log for the id and the ring holds its line.
//!
//! What the witness is. The handler writes one map per requested `public_id`
//! and the query parser keeps every repeated key, so 64 terms naming one
//! resolved id write the same map — a 64 KiB description, so about 66 KiB a map
//! — 64 times: a 4.2 MiB body against the 2 MiB bound. The charge refuses at
//! the first map that crosses, and the ring's `observed` is that body, just
//! over the bound. Delete the charge from the loop and the final check answers
//! the same 400 and moves the same counter, but its `observed` is the whole
//! 4.2 MiB — far past the slack below — and this test goes red. [Q643's found
//! record](../../../docs/found/Q643.md) records the limitation the same way
//! `../src/object_media.rs`'s bound test records its own: the answer and the
//! counter cannot tell the two arms apart, and the ring can, in a binary that
//! raises the id once.
//!
//! The rows are this test's, not the capture's: the bound question is what the
//! handler builds from the service's rows and how many of them, so the reply is
//! one row in the capture's `experience_0 type="List"` shape with a description
//! sized to cross the bound in a few dozen maps. The bytes the pin's handler
//! writes for a recorded row are `every_recorded_cap_answers_the_pinned_bytes`
//! in `../src/experience_caps.rs`, and nothing here re-proves them.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use axum::http::StatusCode;
use ferroan_client::{CapExchange, CapService};
use ferroan_config::Config;
use ferroan_region::experience::ExperienceClient;
use ferroan_region::experience_caps::{ExperienceCaps, GET_EXPERIENCE_INFO};
use ferroan_region::groups::GroupsClient;
use uuid::Uuid;

/// The bound `region.experience-llsd` documents, as a literal. The published
/// value is what the assertions and the slack below are written against; a move
/// of the bound in `../src/experience_caps.rs` reddens this test until the row
/// in `../../../docs/limits/region.experience-llsd.md` and this file move with
/// it, which is the point of spelling it here rather than reaching for a
/// constant this crate does not export.
const EXPERIENCE_LLSD: u64 = 2 * 1024 * 1024;

/// The id every term names, and the one the service answers.
const ID: &str = "66666666-6666-4666-8666-666666666666";
/// The description is what makes one map heavy: 64 KiB of it, so one map is
/// about 66 KiB and 32 of them cross the 2 MiB bound.
const DESCRIPTION: usize = 64 * 1024;
/// The repeated terms. 64 maps are about 4.2 MiB, so the charge trips near the
/// bound and the whole body would be four times the slack this test allows.
const REPEATED: usize = 64;
/// One map's markup over its description: the keys, the three other uuids, the
/// html-encoded extended metadata and the two hardcoded integers. The slack is
/// this plus eight times over, and the whole body is sixty-odd maps past it.
const MAP_SLACK: u64 = DESCRIPTION as u64 + 8 * 1024;

/// A loopback service answering every post with one fixed reply and keeping
/// every form it received. The reply's shape is the capture's and its size is
/// the test's; the forms are kept so the test can still say what the client
/// posted for 64 repeated ids.
struct ReplyStub {
    reply: Vec<u8>,
    forms: std::sync::Mutex<Vec<String>>,
}

impl ReplyStub {
    async fn spawn(reply: Vec<u8>) -> (Arc<ReplyStub>, u16, tokio::task::JoinHandle<()>) {
        let stub = Arc::new(ReplyStub {
            reply,
            forms: std::sync::Mutex::new(Vec::new()),
        });
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let served = Arc::clone(&stub);
        let app = axum::Router::new().route(
            "/experience",
            axum::routing::post(move |body: String| {
                let state = Arc::clone(&served);
                let reply = state.reply.clone();
                async move {
                    state.forms.lock().unwrap().push(body);
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/xml")],
                        reply,
                    )
                }
            }),
        );
        let task = tokio::spawn(async move { axum::serve(socket, app).await.unwrap() });
        (stub, port, task)
    }

    fn take_forms(&self) -> Vec<String> {
        std::mem::take(&mut *self.forms.lock().unwrap())
    }
}

fn service_reply() -> Vec<u8> {
    let description = "d".repeat(DESCRIPTION);
    format!(
        "<?xml version=\"1.0\"?><ServerResponse>\
         <experience_0 type=\"List\">\
         <public_id>{ID}</public_id>\
         <owner_id>22222222-2222-4222-8222-222222222222</owner_id>\
         <group_id>33333333-3333-4333-8333-333333333333</group_id>\
         <name>First</name>\
         <description>{description}</description>\
         <logo>55555555-5555-4555-8555-555555555555</logo>\
         <marketplace></marketplace>\
         <slurl>http://maps.secondlife.com/secondlife/Fixture/128/128/22</slurl>\
         <properties>7</properties>\
         <maturity>1</maturity>\
         </experience_0></ServerResponse>"
    )
    .into_bytes()
}

fn repeated_ids(count: usize) -> String {
    (0..count)
        .map(|_| format!("public_id={ID}"))
        .collect::<Vec<_>>()
        .join("&")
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

/// The `observed` value of the ring's one `refuse` line for this id. The ring
/// holds the last 1000 records and this binary raises the id once, so the line
/// is this test's refusal and not another's.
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
        name: GET_EXPERIENCE_INFO.to_owned(),
        path: format!("/caps/{GET_EXPERIENCE_INFO}"),
        method: "GET".to_owned(),
        query,
        range: None,
        body: Vec::new(),
        agent_id: Uuid::nil(),
        peer: None,
    }
}

#[tokio::test]
async fn the_info_charge_refuses_at_the_bound_and_reports_the_body_it_refused() {
    let (stub, port, task) = ReplyStub::spawn(service_reply()).await;
    let config = Config::parse(&format!(
        "[Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
         [ExperienceService]\nExperienceServerURI = http://127.0.0.1:{port}\n"
    ))
    .unwrap();
    let client = ExperienceClient::open(&config).await.unwrap();
    assert!(client.enabled(), "the connector did not open");
    let caps = Arc::new(ExperienceCaps::new(client, GroupsClient::default()));
    let service: CapService = caps.service();

    // The control: one id, one map of about 66 KiB, inside the bound. It is
    // answered as built and reports nothing, so the refusal's readouts below
    // are this test's and not the admissible request's.
    let before = refuse_hits("region.experience-llsd");
    let control = service(exchange(repeated_ids(1))).await;
    assert_eq!(
        control.status,
        StatusCode::OK,
        "one map is inside the bound"
    );
    assert!(
        String::from_utf8_lossy(&control.body).contains(ID),
        "the control answers the one map"
    );
    assert_eq!(
        refuse_hits("region.experience-llsd"),
        before,
        "an admissible request reports nothing"
    );
    let control_forms = stub.take_forms();
    assert_eq!(control_forms.len(), 1, "the control posted one read");

    // The request the finding names: 64 terms naming one resolved id. The pin
    // keeps every repeated key, so the handler writes the same map 64 times —
    // about 4.2 MiB against a 2 MiB bound — and the charge must refuse it at
    // the first map that crosses, reporting the body it refused at that point
    // and not the whole 4.2 MiB.
    let refusal = service(exchange(repeated_ids(REPEATED))).await;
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
         at the whole {REPEATED}-map body — delete the charge in \
         experience_info's loop and this is the assertion that goes red"
    );

    // The 64 repeated ids reach the service as the one coalesced read
    // (deviation 4 in the found record), not as 64 calls: one form, carrying
    // every id index. A repetition that multiplied the service reads instead of
    // the body would fail here.
    let forms = stub.take_forms();
    assert_eq!(forms.len(), 1, "one service read for 64 terms");
    let form = &forms[0];
    assert!(
        form.starts_with("METHOD=getexperienceinfos"),
        "the coalesced read: {form}"
    );
    for index in [0usize, 1, 32, REPEATED - 1] {
        assert!(
            form.contains(&format!("id_{index}=")),
            "the form carries id_{index}: {form}"
        );
    }
    task.abort();
}
