// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `ExperienceQuery`'s reply bound is charged as the body grows, and this is the
//! witness that the charge — and not only the final check in `llsd_reply` —
//! refuses a query whose id list writes a body past the bound.
//!
//! A separate test binary, and one test inside it, for the reasons
//! `experience_llsd_readout.rs` gives in full: the counter is process global
//! and the lib binary's other tests move it, and the ring — the only surface
//! carrying the `observed` value, so the only witness of which arm refused —
//! logs once per 60 seconds per id. One test here is the only raiser of
//! `region.experience-llsd` in this process. This is the cheapest of the three
//! witnesses: `ExperienceQueryGetHandler` reads no service, so there is no stub
//! and no client, and the handler is a pure function of the query.
//!
//! What the witness is. The handler writes one `<key>`-and-boolean pair per id
//! that parses out of the `experiences` value, and the value is bounded only by
//! the query bound: 1 MiB of query. The ids are written dashed and 36 characters
//! whether they arrived dashed or in the 32-character simple form
//! `UUID.TryParse` also accepts, so a query of simple-form ids buys about 2.1
//! bytes of body per byte of query — more than the bound over a 1 MiB query.
//! 31,770 simple-form ids are 1,048,421 bytes of query, inside the bound, and
//! write about 2.2 MiB of body. The charge refuses at the first pair that
//! crosses and the ring's `observed` is that body, just over the bound; delete
//! the charge from the loop and the final check answers the same 400 and moves
//! the same counter, but its `observed` is the whole 2.2 MiB — past the slack
//! below — and this test goes red.
//!
//! [Q643's found record](../../../docs/found/Q643.md) carries the same
//! limitation `../src/object_media.rs`'s bound test records for its own floor:
//! the answer and the counter cannot tell the two arms apart, and the ring can,
//! in a binary that raises the id once.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use axum::http::StatusCode;
use ferroan_client::{CapExchange, CapService};
use ferroan_region::experience::ExperienceClient;
use ferroan_region::experience_caps::{EXPERIENCE_QUERY, ExperienceCaps};
use ferroan_region::groups::GroupsClient;
use uuid::Uuid;

/// The bound `region.experience-llsd` documents, as a literal, for the reason
/// `experience_llsd_readout.rs` gives.
const EXPERIENCE_LLSD: u64 = 2 * 1024 * 1024;

/// One id in the simple form `UUID.TryParse` accepts, written dashed in the
/// body: 36 bytes out per 33 bytes of query with its comma.
const ID: &str = "66666666666646668666666666666666";
/// The ids in the refusal's query. 31,770 of them are 1,048,421 bytes of query
/// — inside the 1 MiB query bound — and about 2.2 MiB of body, which is the
/// crossing this witness needs and the widest the query bound allows.
const IDS: usize = 31_770;
/// One pair's markup over its id: `<key>`, the dashed id and the boolean, 70
/// bytes against the 33 the query spends. The slack is this fifty-odd times
/// over, and the whole body is thousands of pairs past it.
const PAIR_SLACK: u64 = 4 * 1024;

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

fn csv_ids(count: usize) -> String {
    (0..count).map(|_| ID).collect::<Vec<_>>().join(",")
}

#[tokio::test]
async fn the_query_charge_refuses_at_the_bound_and_reports_the_body_it_refused() {
    // The handler reads no service, so the off connector and the default groups
    // client are the whole wiring; the caps still go through `service`, the same
    // closure the region's caps chain composes.
    let caps = Arc::new(ExperienceCaps::new(
        ExperienceClient::off(),
        GroupsClient::default(),
    ));
    let service: CapService = caps.service();
    let exchange = |query: String| CapExchange {
        name: EXPERIENCE_QUERY.to_owned(),
        path: format!("/caps/{EXPERIENCE_QUERY}"),
        method: "GET".to_owned(),
        query,
        range: None,
        body: Vec::new(),
        agent_id: Uuid::nil(),
        peer: None,
    };

    // The control: ten ids, about 740 bytes of body, inside the bound whatever
    // the query holds, answered as built and reporting nothing.
    let before = refuse_hits("region.experience-llsd");
    let control = service(exchange(format!("experiences={}", csv_ids(10)))).await;
    assert_eq!(
        control.status,
        StatusCode::OK,
        "ten ids are inside the bound"
    );
    let control_text = String::from_utf8_lossy(&control.body).into_owned();
    assert_eq!(
        control_text.matches("<boolean>true</boolean>").count(),
        10,
        "the control answers every id that parses"
    );
    assert_eq!(
        refuse_hits("region.experience-llsd"),
        before,
        "an admissible query reports nothing"
    );

    // The request the bound is for: a query at its byte bound of simple-form
    // ids, about 2.2 MiB of body against a 2 MiB bound, which the charge must
    // refuse at the first pair that crosses, reporting the body it refused at
    // that point and not the whole list.
    let query = format!("experiences={}", csv_ids(IDS));
    assert!(
        query.len() <= 1024 * 1024,
        "the witness's own query stays inside the query bound: {}",
        query.len()
    );
    let refusal = service(exchange(query)).await;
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
        observed <= EXPERIENCE_LLSD + PAIR_SLACK,
        "the charge refused at the first pair past the bound ({observed}), not \
         at the whole {IDS}-pair body — delete the charge in experience_query's \
         loop and this is the assertion that goes red"
    );
}
