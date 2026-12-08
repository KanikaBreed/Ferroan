// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `UserSearchWords.From` (TB18, #466), on `develop` since `e28703a307`.
//!
//! `string.Split()` drops empty pieces. Every word whose UTF-16 length is
//! under 3 is dropped. More than two words left, or none, means the search
//! returns no rows.
//!
//! The work is one split pass, one UTF-16 count per word and one copy per
//! kept word: linear in the query. The only outside caller, `POST
//! /accounts` `getaccounts`, caps the body at `ferroan_http::MAX_QUERY_BYTES`
//! (1 MiB) before the query reaches this, so no query makes one call slow.

pub(crate) fn search_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter(|word| utf16_len(word) >= 3)
        .map(str::to_string)
        .collect()
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F097 saved no input bytes: the fixtures loop timed out before any
    /// input was kept. The timeout was the harness loop of 20,000 calls
    /// over large fixture files in a debug build, not one query: this
    /// function is linear in the query, and the one outside caller caps the
    /// body at 1 MiB. The saved record is an empty query.
    #[test]
    fn f097_search_words_timeout() {
        assert!(search_words("").is_empty());
    }

    /// F103: the saved 4,096 bytes are the first 4,096 bytes of a mutated
    /// `oar-parcels` fixture. One call is linear; the finding's timeout was
    /// the harness's 20,000-call loop over the 191 KB fixture (about 20 ms
    /// per call in a debug build), not this input.
    #[test]
    fn f103_search_words_timeout() {
        let saved = include_bytes!("../../tests/findings/f103.bin");
        assert_eq!(saved.len(), 4096);
        let text = std::str::from_utf8(saved).expect("utf-8");
        let words = search_words(text);
        assert_eq!(words.len(), 52);
        assert_eq!(words.first().map(String::as_str), Some("\"revision\":"));
        let last = words.last().expect("last").as_str();
        assert!(last.starts_with("encoding="));
        assert_eq!(last.len(), 988);
    }

    #[test]
    fn short_words_are_all_dropped() {
        assert!(search_words("  ab  ").is_empty());
        assert_eq!(search_words("ab GRID"), vec!["GRID".to_string()]);
        assert_eq!(search_words("ab cd GRID"), vec!["GRID".to_string()]);
        assert!(search_words("ab cd").is_empty());
        assert!(search_words("a bb c").is_empty());
        assert_eq!(
            search_words("aaa bbb ccc"),
            vec!["aaa".to_string(), "bbb".to_string(), "ccc".to_string()]
        );
    }
}
