// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The two depth refusals of `xml.rs` each leave a readout.
//!
//! A separate test binary, and one test inside it, both on purpose.
//! `ferroan_diag`'s counters are process global: `robust_forms_fuzz.rs` refuses
//! documents past the depth in four of its own tests, so a delta measured there
//! cannot be attributed to one call, and two tests here running in parallel
//! would see each other's hit. One test measuring both refusals in sequence
//! gives each delta exactly one.
//!
//! Neither refusal site calls `ferroan_diag::refuse`. Both return `Fail::Limit`
//! from inside `parse_document`, and `parse_xml_response_limited` reports the id
//! in the one match arm that turns it into `HttpError::Limit`, which is why a
//! refusal from the scan and a refusal from the reader leave the same readout.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_http::{HttpError, MAX_XML_DEPTH, parse_xml_response};

/// The refusal readouts of one limit id, counted from the diag metrics.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// `depth` nested elements and no `ServerResponse` root, so the reader never
/// reads them and only the scan that looks for the root walks them.
fn no_root(depth: usize) -> String {
    let mut out = String::new();
    for level in 0..depth {
        out.push_str(&format!("<a{level}>"));
    }
    out.push('1');
    for level in (0..depth).rev() {
        out.push_str(&format!("</a{level}>"));
    }
    out
}

/// A root with `depth` nested `type="List"` children, which is the reader's own
/// bound and not the scan's: the scan finds the root at the first level.
fn deep_list(depth: usize) -> String {
    let mut out = String::from("<ServerResponse>");
    for level in 0..depth {
        out.push_str(&format!("<n{level} type=\"List\">"));
    }
    out.push_str("<leaf>1</leaf>");
    for level in (0..depth).rev() {
        out.push_str(&format!("</n{level}>"));
    }
    out.push_str("</ServerResponse>");
    out
}

fn assert_depth_refusal(doc: &str, what: &str) {
    let before = refuse_hits(ferroan_diag::HTTP_XML_DEPTH);
    let result = parse_xml_response(doc);
    let reported = refuse_hits(ferroan_diag::HTTP_XML_DEPTH).saturating_sub(before);
    match result {
        Err(HttpError::Limit {
            what: refused,
            limit,
            got,
        }) => {
            // Both sites share the id and the arm that fills these, so the
            // numbers are the same whichever bound fired.
            assert_eq!(refused, "xml depth");
            assert_eq!(limit, MAX_XML_DEPTH);
            assert_eq!(got, MAX_XML_DEPTH + 1);
        }
        Ok(map) => panic!(
            "a {what} document past the depth parsed to {} entries",
            map.len()
        ),
        Err(other) => panic!("a {what} document was refused with {other:?}"),
    }
    assert_eq!(
        reported, 1,
        "the {what} refusal left {reported} readouts of `http.xml-depth`"
    );
}

/// Both depth refusals, one readout each, measured in sequence.
///
/// One test and not two: the counters are process global, so two tests here
/// running in parallel would each see the other's hit and neither delta would be
/// exactly one. In sequence each refusal is measured on its own.
#[test]
fn the_two_depth_refusals_each_leave_one_readout() {
    // The scan that looks for the root, on a document with no root for it to
    // find, so the reader never runs and only this bound can refuse it.
    assert_depth_refusal(&no_root(MAX_XML_DEPTH + 1), "rootless");
    // The reader's own bound on list nesting, on a document whose root the scan
    // finds at the first level.
    assert_depth_refusal(&deep_list(MAX_XML_DEPTH + 2), "list");
}
