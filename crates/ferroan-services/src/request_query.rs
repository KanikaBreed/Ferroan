// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OSHttpRequest.Query`: `HttpUtility.ParseQueryString` over the request
//! URI's query, copied into a case-sensitive table.
//!
//! The collection groups names without regard to case and keeps the first
//! spelling, so `?REGION=` is not found as `region`. Repeated names join their
//! values with commas. A segment without `=` is a flag and has no name.

use ferroan_http::{MAX_FIELDS, url_decode};

pub(crate) struct RequestQuery {
    pairs: Vec<(String, String)>,
}

impl RequestQuery {
    /// `None` when the query has more than `http.fields` names.
    pub(crate) fn parse(query: Option<&str>) -> Option<Self> {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for segment in query.unwrap_or("").split('&') {
            let Some((name, value)) = segment.split_once('=') else {
                continue;
            };
            let name = url_decode(name);
            let value = url_decode(value);
            if let Some(entry) = pairs
                .iter_mut()
                .find(|(known, _)| known.eq_ignore_ascii_case(&name))
            {
                entry.1.push(',');
                entry.1.push_str(&value);
                continue;
            }
            if pairs.len() >= MAX_FIELDS {
                ferroan_diag::refuse(
                    ferroan_diag::HTTP_FIELDS,
                    ferroan_diag::Kind::Hard,
                    MAX_FIELDS as u64,
                    pairs.len() as u64 + 1,
                    "request query",
                );
                return None;
            }
            pairs.push((name, value));
        }
        Some(Self { pairs })
    }

    /// `(string)Query[name]`, exact case. A name present with an empty value
    /// is `Some("")`; `string.IsNullOrEmpty` treats both alike.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// `!string.IsNullOrEmpty(Query[name])`.
    pub(crate) fn nonempty(&self, name: &str) -> Option<&str> {
        self.get(name).filter(|value| !value.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::RequestQuery;

    #[test]
    fn names_group_without_case_and_values_join() {
        let query = RequestQuery::parse(Some("name=a&NAME=b&flag&region=%7Bx%7D")).unwrap();
        assert_eq!(query.get("name"), Some("a,b"));
        assert_eq!(query.get("NAME"), None);
        assert_eq!(query.get("flag"), None);
        assert_eq!(query.get("region"), Some("{x}"));
        let query = RequestQuery::parse(Some("REGION=x")).unwrap();
        assert_eq!(query.get("region"), None);
        let query = RequestQuery::parse(Some("eid=+101")).unwrap();
        assert_eq!(query.get("eid"), Some(" 101"));
    }
}
