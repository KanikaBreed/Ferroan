// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The fixture replay: every case of `fixtures/iar/load.json` runs through
//! the port and compares against what the pin recorded.
//!
//! Each case carries two parts. Part A runs the whole `load iar` command
//! through `load_iar_command` and compares the log lines, the option
//! exception, the loaded event, and the tree the command left behind; unrecorded
//! pre-runs listed by the case run first, and only the tree they leave behind
//! carries into the recorded run. Part B runs the request alone through
//! `load_iar` against the recording stub and compares the service calls, the
//! notices, the loaded nodes and the assets the pin stored. Q682 recorded no
//! asset stores and asserted it; Q686 stores the rewritten object asset, so the
//! stores compare row by row — the id, the name, the type, the creator, the
//! body's length and its SHA-256, and the document's owners, creators and
//! groups read back through the port's own object reader.
//!
//! The fixture rows already carry the oracle's tokens: a seeded id stays
//! literal and a minted id reads `<uuid:N>` in first-appearance order, so the
//! run folds its own ids the same way and compares. A link item's asset id is
//! the remapped target id the load minted, so it folds too. A `"<now>"`
//! creation date compares against the test's clock, since the pin recorded
//! its own. A case marked `prefix` compares every line on both sides minus the
//! failed-summary line: a pull-parser position (a truncated or malformed
//! document's line and column) is not reproducible from the tree parse, and
//! the event's exception message follows it; the tree, the succeeded flag and
//! the line count still compare exactly, so a run that logs fewer lines than
//! the pin fails here rather than passing on the lines the two share.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use ferroan_protocol::msgs::BulkUpdateInventory;
use ferroan_protocol::{Msg, Writer};
use serde_json::{Value, json};
use uuid::Uuid;

use super::push::{
    FolderContents, IarFolderContents, PushFolder, PushItem, folder_packets, item_event,
};
use super::testrig::{
    CallRecord, DumpRow, MemoryInventory, RecordingAssets, RecordingInventory, TestAccounts,
    Tokenizer,
};
use super::{
    ASSET_TYPE_LINK, ASSET_TYPE_OBJECT, FetchError, FetchReply, IarFetch, IarFolder, IarInventory,
    IarItem, IarOutcome, IarStoredAsset, IarUser, NodeKind, Notice, SourceError, load_iar,
    load_iar_command, load_iar_command_source, open_load_path,
};

/// The revision the fixture recorded.
const REVISION: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
/// How far a `"<now>"` creation date may sit from the test's clock.
const NOW_TOLERANCE_SECS: i64 = 600;

#[test]
fn the_iar_load_matches_the_pin10_fixture() {
    let document = fixture();
    assert_eq!(
        document["revision"].as_str(),
        Some(REVISION),
        "the fixture was recorded at another revision"
    );
    let cases = document["cases"]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture lists no cases"));
    assert!(!cases.is_empty(), "the fixture lists no cases");
    let mut seen = HashSet::new();
    for case in cases {
        let name = case["name"]
            .as_str()
            .unwrap_or_else(|| panic!("a case has no name"));
        assert!(seen.insert(name), "duplicate case {name}");
        run_case(case, name);
    }
}

/// The recorded sources: every load-path shape `ArchiveHelpers.GetStream`
/// resolved, replayed through `open_load_path` with the fetch scripted to
/// the recorded listener's answers, redirect chain included: the double
/// answers the 302 and follows it inside one fetch, as the pin's client
/// does, and every request it puts on the wire compares against the
/// recorded server list, line by line. The verdicts, the error texts and
/// the fetched bytes must match; the transport failure is the one shape
/// whose text the port replaces with its own.
#[test]
fn the_iar_sources_match_the_pin10_record() {
    let document = fixture();
    assert_eq!(
        document["revision"].as_str(),
        Some(REVISION),
        "the fixture was recorded at another revision"
    );
    let sources = document["sources"]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture records no sources"));
    assert!(!sources.is_empty(), "the fixture lists no sources");

    // The scratch files the recorded run resolved against, with distinct
    // bytes for the names that must not be confused: the escaped-name file
    // and the plain-name file hold different bodies, so a resolution that
    // unescapes, or one that misses, reads the wrong content.
    let scratch = std::env::temp_dir().join(format!("ferroan-iar-sources-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch)
        .unwrap_or_else(|error| panic!("cannot create {}: {error}", scratch.display()));
    std::fs::write(
        scratch.join("source-existing.iar"),
        b"existing source bytes\n",
    )
    .unwrap_or_else(|error| panic!("cannot write the source file: {error}"));
    std::fs::write(scratch.join("a b.iar"), b"unescaped name bytes\n")
        .unwrap_or_else(|error| panic!("cannot write the plain-name file: {error}"));
    std::fs::write(scratch.join("a%20b.iar"), b"escaped name bytes\n")
        .unwrap_or_else(|error| panic!("cannot write the escaped-name file: {error}"));
    std::fs::write(scratch.join("http:colon"), b"colon name bytes\n")
        .unwrap_or_else(|error| panic!("cannot write the colon file: {error}"));
    let payload = b"source fetch bytes\n".to_vec();
    let mut fetch = ScriptedFetch::default().with_payload(payload);

    let mut seen = HashSet::new();
    for source in sources {
        let name = text_field(&source["name"], "sources").to_owned();
        assert!(seen.insert(name.clone()), "duplicate source {name}");
        let recorded = text_field(&source["path"], &name);
        // Windows: a `file` scheme case whose path carries `{scratch}` is a
        // Linux-only observable, and this host skips it rather than relaxes
        // it. The fixture recorded the pin's Linux runtime, where `{scratch}`
        // is a rooted path, so `file://{scratch}/x` keeps the whole path as
        // the target. On Windows the substituted scratch carries
        // backslashes, which the parse reads as the URI's authority — the
        // target collapses to a root-relative name — and no substitution
        // rescues the case: the port's `file` target always leads with a
        // slash, which resolves against the current drive's root, and on the
        // runner that is not the drive the temp directory sits on. Every
        // other source still runs on this host, and the Linux run covers
        // these.
        if cfg!(windows) && recorded.starts_with("file://") && recorded.contains("{scratch}") {
            continue;
        }
        let path = recorded
            .replace(
                "{scratch}",
                scratch
                    .to_str()
                    .unwrap_or_else(|| panic!("the temp path is not UTF-8")),
            )
            .replace("{http-host}", HTTP_HOST);
        fetch.calls.clear();
        let result = open_load_path(&path, &mut fetch);
        let kind = text_field(&source["kind"], &name);
        let is_http = path.to_ascii_lowercase().starts_with("http:");
        // The recorded server lines fold the listener's host:port out the
        // same way the paths do; the fetch comparison reads them folded.
        let server: Vec<String> = source["server"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: the source lists no server record"))
            .iter()
            .map(|row| text_field(row, &name).replace("{http-host}", HTTP_HOST))
            .collect();
        match (kind, result) {
            ("error", Err(error)) => {
                let error_type = text_field(&source["error_type"], &name);
                let expected = text_field(&source["error_message"], &name)
                    .replace("{http-host}", HTTP_HOST)
                    .replace(
                        "{scratch}",
                        scratch
                            .to_str()
                            .unwrap_or_else(|| panic!("the temp path is not UTF-8")),
                    );
                let transport = error_type == "System.Net.Http.HttpRequestException"
                    && !expected.starts_with("Response status code")
                    && !expected.contains("returned an empty file");
                if transport {
                    assert!(
                        matches!(error, SourceError::Transport(_)),
                        "{name}: the pin's transport failure must map to a transport error, got {}",
                        error.message()
                    );
                } else if error_type == "System.IO.DirectoryNotFoundException" {
                    // The pin's text joins the target onto the working
                    // directory its process ran in; the port names the
                    // target as it resolved it. The variant is the
                    // observable, and the message diverges by design.
                    assert!(
                        matches!(error, SourceError::DirectoryNotFound { .. }),
                        "{name}: the pin's missing-directory failure must map to a directory error, got {}",
                        error.message()
                    );
                } else {
                    assert_eq!(
                        error.message(),
                        expected,
                        "{name}: the source error text differs"
                    );
                }
                check_fetch_calls(&name, &path, is_http, &server, error_type, &fetch.calls);
            }
            ("error", Ok(bytes)) => {
                panic!(
                    "{name}: the pin refused the path but the port read {} bytes",
                    bytes.len()
                )
            }
            (_, Err(error)) => panic!(
                "{name}: the pin resolved the path but the port refused it: {}",
                error.message()
            ),
            (_, Ok(bytes)) => {
                let expected = base64::engine::general_purpose::STANDARD
                    .decode(text_field(&source["content"], &name))
                    .unwrap_or_else(|error| panic!("{name}: the content is not base64: {error}"));
                assert_eq!(bytes, expected, "{name}: the content differs");
                check_fetch_calls(&name, &path, is_http, &server, "succeeded", &fetch.calls);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

/// What the port fetched must be what the pin's client put on the wire: for
/// a path the server saw, the recorded request lines in order — the whole
/// chain, a redirect's hops included, each one a GET of its recorded target
/// on the recorded host, and the count asserted with them; for a path it
/// never saw, the transport failure fetched once and every parse refusal
/// fetched not at all.
fn check_fetch_calls(
    name: &str,
    path: &str,
    is_http: bool,
    server: &[String],
    error_type: &str,
    calls: &[String],
) {
    if !is_http {
        assert!(calls.is_empty(), "{name}: a non-http path must not fetch");
        return;
    }
    if !server.is_empty() {
        assert_eq!(
            calls.len(),
            server.len(),
            "{name}: the fetch count differs from what the server saw"
        );
        for (call, line) in calls.iter().zip(server.iter()) {
            let (method, raw, host) = split_server_line(line, name);
            assert_eq!(method, "GET", "{name}: the pin's client must send a GET");
            assert_eq!(
                call,
                &format!("http://{host}{raw}"),
                "{name}: the fetch URI differs from what the server saw"
            );
        }
    } else if error_type == "System.Net.Http.HttpRequestException" {
        assert_eq!(
            calls.len(),
            1,
            "{name}: the transport failure must still fetch"
        );
    } else {
        assert!(
            calls.is_empty(),
            "{name}: the pin never sent a request for {path}, the port fetched anyway"
        );
    }
}

/// The recorded server line splits into its method, the raw request target
/// and the Host header, in that order.
fn split_server_line(line: &str, name: &str) -> (String, String, String) {
    let parts: Vec<&str> = line.split(' ').collect();
    assert_eq!(
        parts.len(),
        3,
        "{name}: the server line is not 'METHOD target host': {line}"
    );
    (
        parts[0].to_owned(),
        parts[1].to_owned(),
        parts[2].to_owned(),
    )
}

fn fixture() -> Value {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/iar/load.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not valid JSON: {error}", path.display()))
}

fn run_case(case: &Value, name: &str) {
    let archive = decode_archive(case, name);
    let seed = build_seed(case, name);
    // Windows: a case whose load path is a `file` scheme URI over
    // `{scratch}` cannot run its command on this host — the substituted
    // scratch carries backslashes, which the parse reads as the URI's
    // authority, and the root-relative target that leaves cannot name a
    // temp-directory file on the runner (the sources test's note carries the
    // whole argument). Part A runs the command, which resolves that path, so
    // it is skipped here; part B runs the request alone over the archive
    // bytes and is host-neutral, so it still runs. The Linux run covers
    // part A.
    let skip_part_a = cfg!(windows) && file_scratch_command(case);
    if let Some(part_a) = case.get("part_a").filter(|value| !value.is_null())
        && !skip_part_a
    {
        run_part_a(case, part_a, &seed, &archive, name);
    }
    if let Some(part_b) = case.get("part_b").filter(|value| !value.is_null()) {
        run_part_b(case, part_b, &seed, &archive, name);
    }
}

/// Whether the case's command carries a `file` scheme URI over the
/// `{scratch}` token — the load-path shape Windows cannot resolve, for the
/// reason [`run_case`] records.
fn file_scratch_command(case: &Value) -> bool {
    case["command"].as_array().is_some_and(|arguments| {
        arguments
            .iter()
            .filter_map(Value::as_str)
            .any(|argument| argument.starts_with("file://") && argument.contains("{scratch}"))
    })
}

/// The seed section: the accounts, the folders, and the ids that stay
/// literal through the tokenizer.
struct Seed {
    users: Vec<IarUser>,
    passwords: Vec<(Uuid, String)>,
    folders: Vec<IarFolder>,
    seed_ids: Vec<Uuid>,
}

fn build_seed(case: &Value, name: &str) -> Seed {
    let mut seed = Seed {
        users: Vec::new(),
        passwords: Vec::new(),
        folders: Vec::new(),
        seed_ids: Vec::new(),
    };
    let accounts = case["seed"]["accounts"]
        .as_array()
        .unwrap_or_else(|| panic!("{name}: the seed lists no accounts"));
    for account in accounts {
        let context = format!("{name}: seed account");
        let id = uuid_field(&account["id"], &context);
        let first = text_field(&account["first"], &context).to_owned();
        let last = text_field(&account["last"], &context).to_owned();
        let password = text_field(&account["password"], &context).to_owned();
        seed.users.push(IarUser {
            id,
            first: first.clone(),
            last: last.clone(),
        });
        seed.passwords.push((id, password));
        seed.seed_ids.push(id);
    }
    let folders = case["seed"]["folders"]
        .as_array()
        .unwrap_or_else(|| panic!("{name}: the seed lists no folders"));
    for folder in folders {
        let context = format!("{name}: seed folder");
        let id = uuid_field(&folder["id"], &context);
        let owner = uuid_field(&folder["owner"], &context);
        let folder_name = text_field(&folder["name"], &context).to_owned();
        let folder_type = i16::try_from(number_field(&folder["type"], &context))
            .unwrap_or_else(|error| panic!("{context}: type {error}"));
        let parent = uuid_field(&folder["parent"], &context);
        let version = u16::try_from(number_field(&folder["version"], &context))
            .unwrap_or_else(|error| panic!("{context}: version {error}"));
        seed.folders.push(IarFolder {
            id,
            name: folder_name,
            owner,
            folder_type,
            parent,
            version,
        });
        seed.seed_ids.push(id);
    }
    seed
}

/// The placeholder the replay gives the fixture's `{http-host}` token: the
/// fetch is scripted, so nothing listens and the port number carries no
/// meaning beyond the folded text.
const HTTP_HOST: &str = "127.0.0.1:9";
/// The dead port the recorded sources use for their transport failure.
const DEAD_PORT_HOST: &str = "127.0.0.1:1";

fn run_part_a(case: &Value, part_a: &Value, seed: &Seed, archive: &[u8], name: &str) {
    let context = format!("{name}: part A");
    let compare = compare_mode(case, name);
    let presence = text_field(&case["presence"], &context).to_owned();
    assert!(
        matches!(presence.as_str(), "none" | "plain" | "child"),
        "{context}: unknown presence {presence}"
    );
    let command: Vec<String> = case["command"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: the case lists no command"))
        .iter()
        .map(|argument| text_field(argument, &context).to_owned())
        .collect();
    let mut inventory = MemoryInventory::new();
    for folder in &seed.folders {
        inventory.seed_folder(folder.clone());
    }
    let mut accounts = TestAccounts::new(seed.users.clone(), seed.passwords.clone());
    let mut assets = RecordingAssets::new();
    // The unrecorded runs the case lists, in order: the merge-after case
    // loads plainly first so the recorded merge resolves names against the
    // folders that run left. Their logs and events drop with the run; only
    // the tree they leave behind carries into the recorded one.
    let pre_runs = case["pre_runs"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: pre_runs is missing"));
    for pre in pre_runs {
        let pre_argv: Vec<&str> = pre
            .as_array()
            .unwrap_or_else(|| panic!("{context}: a pre-run is not an argv array"))
            .iter()
            .map(|argument| text_field(argument, &context))
            .collect();
        load_iar_command(
            &pre_argv,
            archive,
            &mut inventory,
            &mut accounts,
            &mut assets,
        );
    }

    // Q683: the fixture folds the oracle's machine state — its scratch
    // directory and the listener's host:port — into tokens. A case whose
    // load path carries a token runs through `load_iar_command_source`:
    // the file token resolves against a temporary directory holding this
    // case's archive, and the http token fetches through the script that
    // answers the way the recorded listener did.
    let needs_source = command
        .iter()
        .any(|argument| argument.contains("{scratch}") || argument.contains("{http-host}"));
    let mut scratch: Option<std::path::PathBuf> = None;
    let mut fetch = ScriptedFetch::default().with_payload(archive.to_vec());
    let report = if needs_source {
        let scratch_dir = std::env::temp_dir().join(format!("ferroan-iar-replay-{name}"));
        std::fs::create_dir_all(&scratch_dir).unwrap_or_else(|error| {
            panic!(
                "{context}: cannot create {}: {error}",
                scratch_dir.display()
            )
        });
        std::fs::write(scratch_dir.join("archive.iar"), archive)
            .unwrap_or_else(|error| panic!("{context}: cannot write the archive: {error}"));
        let resolved: Vec<String> = command
            .iter()
            .map(|argument| {
                argument
                    .replace(
                        "{scratch}",
                        scratch_dir
                            .to_str()
                            .unwrap_or_else(|| panic!("{context}: temp path is not UTF-8")),
                    )
                    .replace("{http-host}", HTTP_HOST)
            })
            .collect();
        let argv: Vec<&str> = resolved.iter().map(String::as_str).collect();
        let report = load_iar_command_source(
            &argv,
            &mut inventory,
            &mut accounts,
            &mut fetch,
            &mut assets,
        );
        let _ = std::fs::remove_dir_all(&scratch_dir);
        // The path survives the run for folding the run's own text back
        // into the fixture's tokens.
        scratch = Some(scratch_dir);
        report
    } else {
        let argv: Vec<&str> = command.iter().map(String::as_str).collect();
        load_iar_command(&argv, archive, &mut inventory, &mut accounts, &mut assets)
    };

    // The machine-state tokens fold back out of the run's own text before
    // any comparison: the fixture records the folded spelling.
    let fold_text = |text: &str| -> String {
        let mut folded = text.to_owned();
        if let Some(dir) = scratch.as_ref() {
            folded = folded.replace(
                dir.to_str()
                    .unwrap_or_else(|| panic!("{context}: temp path is not UTF-8")),
                "{scratch}",
            );
        }
        folded.replace(HTTP_HOST, "{http-host}")
    };
    let notices: Vec<Notice> = report
        .notices
        .iter()
        .map(|notice| Notice {
            level: notice.level,
            message: fold_text(&notice.message),
        })
        .collect();
    compare_logs(&part_a["logs"], &notices, name, compare, &context);
    let option_exception = part_a
        .get("option_exception")
        .unwrap_or_else(|| panic!("{context}: option_exception is missing"));
    match option_exception {
        Value::Null => assert!(
            report.option_exception.is_none(),
            "{context}: the run raised an option exception the fixture does not record"
        ),
        Value::String(message) => assert_eq!(
            Some(message.as_str()),
            report.option_exception.as_deref(),
            "{context}: the option exception differs"
        ),
        other => panic!("{context}: option_exception is neither null nor a string: {other}"),
    }
    // The load-path resolution's exception, when one left the handler: the
    // fixture's `type` is the pin's own exception type, and the port surfaces
    // one `SourceError` — the variant that shape maps to, whose text is what
    // the two share. Both the type and the text are pinned; a variant raised
    // from the wrong exception shape fails here, not only on a text mismatch.
    let escaped = part_a
        .get("escaped")
        .unwrap_or_else(|| panic!("{context}: escaped is missing"));
    match escaped {
        Value::Null => assert!(
            report.source_error.is_none(),
            "{context}: the run raised a source error the fixture does not record"
        ),
        Value::Object(_) => {
            let expected = fold_text(text_field(&escaped["message"], &context));
            let error = report.source_error.as_ref().unwrap_or_else(|| {
                panic!("{context}: the fixture records an escaped exception the run did not raise")
            });
            assert_eq!(
                error.message(),
                expected,
                "{context}: the source error text differs"
            );
            // One case records an escaped exception so far (`uri-http-404`);
            // a type the mapping does not name fails the run instead of
            // passing on the text alone, so a future recording cannot slip
            // through an unmapped shape.
            match text_field(&escaped["type"], &context) {
                "System.Net.Http.HttpRequestException" => assert!(
                    matches!(error, SourceError::HttpStatus { .. }),
                    "{context}: the fixture records an HttpRequestException and the run raised {error:?}"
                ),
                other => panic!(
                    "{context}: the fixture records an escaped {other}, which the port's mapping does not name"
                ),
            }
        }
        other => panic!("{context}: escaped is neither null nor an object: {other}"),
    }
    compare_event(&part_a["event"], &report.outcome, compare, &context);
    // The tree the command left behind: the canonical dump from the case
    // user's root, which the command's own user may not be.
    let user = resolve_user(seed, &case["user"], &context);
    let root = inventory
        .get_root_folder(user.id)
        .unwrap_or_else(|| panic!("{context}: the seed has no root folder for {}", user.id));
    let mut tokenizer = Tokenizer::new(&seed.seed_ids);
    // The pushed rows fold first, in push order, and the tree dump continues
    // the same numbering — the oracle's order, mirrored here. A case with no
    // presence, or one whose owner stays a child agent, records no pushes at
    // all: the pin's `UpdateClientWithLoadedNodes` filters on exactly that.
    let push_rows: Vec<Value> = match presence.as_str() {
        "plain" => report
            .loaded_nodes
            .iter()
            .map(|node| {
                json!({
                    "kind": match node.kind {
                        NodeKind::Folder => "folder",
                        NodeKind::Item => "item",
                    },
                    "id": tokenizer.fold(node.id),
                    "name": node.name,
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    compare_rows(&part_a["push"], &push_rows, &format!("{context}: push"));
    let rows: Vec<Value> = inventory
        .dump(&root)
        .iter()
        .map(|row| dump_row_json(row, &mut tokenizer))
        .collect();
    compare_rows(&part_a["tree"], &rows, &format!("{context}: tree"));
}

/// The recorded listener's answers, scripted for the replay. The route table
/// mirrors the oracle's listener (`tools/iar-oracle/Program.cs`,
/// `HttpFixture.OnContext`): `/case` serves the payload, `/zero` an empty
/// declared-zero 200, `/redirect` a 302 whose `Location` is `/case` and
/// whose body is empty, `/404` the 404 reply the route serves, and the dead
/// port a transport failure — the one shape whose text the port replaces
/// with its own. A redirect is followed inside the one `get`, the way the
/// pin's client does — `OpenHttpStream` sends one request whose handler
/// carries `AllowAutoRedirect = true` and `MaxAutomaticRedirections = 10`
/// (WebUtil.cs 212-214, copied by `CreateHttpHandler` 304-310), so
/// `GetStream`'s checks never see the 302 and the wire carries every hop —
/// and every request the double puts on the wire is recorded, in order, so
/// the comparison pins the whole recorded chain and not only its first hop.
#[derive(Default)]
struct ScriptedFetch {
    payload: Vec<u8>,
    calls: Vec<String>,
}

/// `WebUtil.SharedSocketsHttpHandler`'s `MaxAutomaticRedirections`
/// (WebUtil.cs 214): the hops one `get` follows before the answer stands.
/// No recorded case chains past one hop; the bound keeps the double's own
/// loop finite where the pin's client would raise.
const MAX_AUTOMATIC_REDIRECTS: u32 = 10;

/// One wire request's answer before the follow loop reads it: the reply the
/// port would keep, and the `Location` a redirect carries.
struct ScriptedReply {
    reply: FetchReply,
    location: Option<String>,
}

impl ScriptedFetch {
    fn with_payload(mut self, payload: Vec<u8>) -> Self {
        self.payload = payload;
        self
    }

    /// One `get`: the request goes on the wire and, while the answer is a
    /// redirect the client follows, so does each hop's — the resolution of
    /// the `Location` against the request included, as the pin's handler
    /// performs it. The answer the loop ends on is the one call returns.
    fn follow(&mut self, uri: &str) -> Result<FetchReply, FetchError> {
        let mut next = uri.to_owned();
        let mut hops = 0;
        loop {
            let answered = self.send(&next)?;
            let redirect = answered
                .location
                .filter(|_| (300..400).contains(&answered.reply.status))
                .filter(|_| hops < MAX_AUTOMATIC_REDIRECTS);
            match redirect {
                Some(location) => {
                    hops += 1;
                    next = resolve_location(&next, &location);
                }
                None => return Ok(answered.reply),
            }
        }
    }

    /// One wire request, recorded in order and answered from the route
    /// table. The dead port answers nothing — the recorded transport
    /// failure — and an unrecorded route fails the same way rather than
    /// inventing an answer.
    fn send(&mut self, uri: &str) -> Result<ScriptedReply, FetchError> {
        self.calls.push(uri.to_owned());
        let rest = uri.split_once("://").map_or("", |(_, tail)| tail);
        let (host, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if host == DEAD_PORT_HOST {
            return Err(FetchError::Transport("connection refused".to_owned()));
        }
        let (route, _) = tail.split_once(['?', '#']).unwrap_or((tail, ""));
        let route = format!("/{route}");
        Ok(match route.as_str() {
            "/case" => ScriptedReply {
                reply: FetchReply {
                    status: 200,
                    reason: "OK".to_owned(),
                    content_length: Some(self.payload.len() as u64),
                    body: self.payload.clone(),
                },
                location: None,
            },
            "/zero" => ScriptedReply {
                reply: FetchReply {
                    status: 200,
                    reason: "OK".to_owned(),
                    content_length: Some(0),
                    body: Vec::new(),
                },
                location: None,
            },
            "/redirect" => ScriptedReply {
                reply: FetchReply {
                    status: 302,
                    reason: "Found".to_owned(),
                    content_length: Some(0),
                    body: Vec::new(),
                },
                // The listener's `RedirectLocation` (Program.cs 2841).
                location: Some("/case".to_owned()),
            },
            "/404" => ScriptedReply {
                reply: FetchReply {
                    status: 404,
                    reason: "Not Found".to_owned(),
                    content_length: Some(11),
                    body: b"not found\n".to_vec(),
                },
                location: None,
            },
            other => return Err(FetchError::Transport(format!("no route {other}"))),
        })
    }
}

/// The client's resolution of a `Location` against the request URI, in the
/// forms the recorded chain needs: an absolute URI stands, and an absolute
/// path resolves against the request's scheme and authority — the
/// listener's only recorded redirect is `/case` (Program.cs 2841). Another
/// form fails the run rather than resolve wrongly.
fn resolve_location(base: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_owned();
    }
    if let Some(path) = location.strip_prefix('/') {
        let (scheme, authority) = base
            .split_once("://")
            .and_then(|(scheme, tail)| tail.split_once('/').map(|(host, _)| (scheme, host)))
            .unwrap_or_else(|| panic!("the fetch URI {base:?} has no scheme and authority"));
        return format!("{scheme}://{authority}/{path}");
    }
    panic!("the redirect's Location {location:?} is not a form the double resolves");
}

impl IarFetch for ScriptedFetch {
    fn get(&mut self, uri: &str, max_bytes: u64) -> Result<FetchReply, FetchError> {
        assert!(max_bytes > 0, "the fetch must carry the ceiling");
        self.follow(uri)
    }
}

fn run_part_b(case: &Value, part_b: &Value, seed: &Seed, archive: &[u8], name: &str) {
    let context = format!("{name}: part B");
    let compare = compare_mode(case, name);
    let user = resolve_user(seed, &case["user"], &context);
    let refuse_items: Vec<String> = part_b["refuse_items"]
        .as_array()
        .unwrap_or_else(|| panic!("{context}: refuse_items is missing"))
        .iter()
        .map(|item| text_field(item, &context).to_owned())
        .collect();
    let mut recording = RecordingInventory::new(&seed.folders, refuse_items);
    let mut accounts = TestAccounts::new(seed.users.clone(), seed.passwords.clone());
    let mut assets = RecordingAssets::new();
    let merge = case["merge"]
        .as_bool()
        .unwrap_or_else(|| panic!("{context}: merge is missing"));
    let inv_path = text_field(&case["inv_path"], &context);
    let report = load_iar(
        archive,
        merge,
        &user,
        inv_path,
        &mut recording,
        &mut accounts,
        &mut assets,
    );
    let mut tokenizer = Tokenizer::new(&seed.seed_ids);
    let calls: Vec<Value> = recording
        .calls
        .iter()
        .map(|call| match call {
            CallRecord::Folder(folder) => folder_json(folder, &mut tokenizer),
            CallRecord::Item(item) => item_json(item, &mut tokenizer),
        })
        .collect();
    compare_rows(&part_b["calls"], &calls, &format!("{context}: calls"));
    compare_logs(&part_b["logs"], &report.notices, name, compare, &context);
    let loaded: Vec<Value> = report
        .loaded_nodes
        .iter()
        .map(|node| {
            json!({
                "id": tokenizer.fold(node.id),
                "kind": match node.kind {
                    NodeKind::Folder => "folder",
                    NodeKind::Item => "item",
                },
                "name": node.name,
            })
        })
        .collect();
    compare_rows(&part_b["loaded"], &loaded, &format!("{context}: loaded"));
    let stored: Vec<Value> = assets.stores.iter().map(store_json).collect();
    compare_rows(&part_b["stores"], &stored, &format!("{context}: stores"));
}

/// One recorded `IAssetService.Store` argument, in the fields the oracle's
/// stub records. `Store` answers the asset's id (`IAssetService.cs` 90–96) and
/// the pin discards it (`InventoryArchiveReadRequest.cs` 564), so the row is
/// the asset and nothing the service said back.
///
/// `data_sha256` and `data_length` are the byte-exact half of the comparison:
/// the pin's stored bytes and the port's are the same bytes, which the five
/// recording cases measure and which is what makes the rewrite's result — the
/// document the pin's writer emitted after the modifier ran — a fact rather
/// than a shape this side would have to assert about itself. The `object` row
/// beside it is the evidence a reader checks: it names each part's and each
/// task item's owner, creator and group, and says whether the stored document
/// still carries the `GroupScriptStates` the archive's member brought
/// ([TB164]).
fn store_json(asset: &IarStoredAsset) -> Value {
    let mut row = json!({
        "asset_id": asset.id.to_string(),
        "name": asset.name,
        "type": asset.type_code,
        "creator_id": asset.creator_id,
        "data_length": asset.data.len(),
        "data_sha256": sha256_hex(&asset.data),
    });
    if asset.type_code == ASSET_TYPE_OBJECT {
        row["object"] = json!(object_rows(&asset.data));
    }
    row
}

/// The stored document's owners, creators and groups, read back through the
/// port's own object reader: a field the rewrite missed, or one it changed
/// where the pin leaves it alone, shows here as a value that differs from the
/// pin's record. `group_script_states` counts the elements the document still
/// carries, which is the drop [TB164] describes.
fn object_rows(data: &[u8]) -> Value {
    let text = String::from_utf8_lossy(data.strip_suffix(&[0]).unwrap_or(data));
    // The coalesced form nests its groups under `<CoalescedObject>`, and the
    // stored document is the pin's `ToXml(coa)` re-serialization of the whole
    // rewritten coalescence. This side decodes every group's parts in document
    // order through the port's own coalesced reader, under the flag that says
    // the shape: a modifier that visited only the first group, or a writer that
    // stored one group's original form, shows here as a value or a count that
    // differs from the pin's record.
    if text.contains("<CoalescedObject") {
        let Some(groups) = crate::xml::from_coalesced_xml(&text) else {
            return json!({ "coalesced": true, "unreadable": true });
        };
        let parts: Vec<Value> = groups
            .iter()
            .flat_map(|group| group.parts.iter())
            .map(part_row)
            .collect();
        return json!({
            "coalesced": true,
            "parts": parts,
            "group_script_states": text.matches("<GroupScriptStates").count(),
            "saved_script_states": text.matches("<SavedScriptState").count(),
        });
    }
    let Some(group) = crate::xml::first_stored_group(&text) else {
        return json!({ "unreadable": true });
    };
    let parts: Vec<Value> = group.parts.iter().map(part_row).collect();
    json!({
        "parts": parts,
        "group_script_states": text.matches("<GroupScriptStates").count(),
        "saved_script_states": text.matches("<SavedScriptState").count(),
    })
}

/// One stored document's part and its task items: the owner, creator and group
/// the rewrite moves, beside the part's own identity. The port's model carries
/// a part's or an item's creator as one identification string, `"id"` or
/// `"id;home;name"` (`xml_read.rs` 729-743), and the writer emits its first
/// half as the document's `<CreatorID>` (`xml.rs` 378-383). The row reports
/// the element the pin's reader sees, so it reports that half and not the
/// model's whole string: the two agree exactly when the document carried no
/// `<CreatorData>`, and only the element is what the rewrite's guard tests.
fn part_row(part: &crate::ObjectPart) -> Value {
    json!({
        "uuid": part.uuid.to_string(),
        "owner_id": part.owner_id.to_string(),
        "creator_id": crate::xml::part_creator(&part.creator_id).0.to_string(),
        "creator_data": part.xml_creator_data.clone().unwrap_or_default(),
        "group_id": part.group_id.to_string(),
        "last_owner_id": part.last_owner_id.to_string(),
        "items": part.items.iter().map(|item| json!({
            "asset_id": item.asset_id.to_string(),
            "owner_id": item.owner_id.to_string(),
            "creator_id": crate::xml::item_creator(&item.creator_id).0.to_string(),
            "creator_data": item.xml_creator_data.clone().unwrap_or_default(),
            "group_id": item.group_id.to_string(),
        })).collect::<Vec<_>>(),
    })
}

/// Lowercase hex, the spelling the oar-assets oracle records beside its
/// stored bytes.
fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(data);
    digest
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn resolve_user(seed: &Seed, user: &Value, context: &str) -> IarUser {
    let first = text_field(&user["first"], context);
    let last = text_field(&user["last"], context);
    seed.users
        .iter()
        .find(|candidate| candidate.first == first && candidate.last == last)
        .cloned()
        .unwrap_or_else(|| panic!("{context}: the seed has no account for {first} {last}"))
}

fn compare_mode(case: &Value, name: &str) -> &'static str {
    match case
        .get("compare")
        .and_then(Value::as_str)
        .unwrap_or("full")
    {
        "full" => "full",
        "prefix" => "prefix",
        other => panic!("{name}: unknown compare mode {other}"),
    }
}

/// The failed-summary line's fixed prefix. A `prefix` case drops it from both
/// sides: the line carries the caught exception's message, and a pull-parser
/// position (a malformed or truncated document's line and column) is not
/// reproducible from the tree parse. The event compare still pins the
/// succeeded flag and the exception's presence.
///
/// Dropping the line does not relax the count: both modes require the two
/// filtered lists to be the same length, so a notice the port drops or
/// reorders on one of the five malformed-document cases fails the replay
/// instead of passing on the lines the two sides do share.
/// [D185](../../../../docs/DECISIONS.md) records the dropped line, the
/// exception's text and the one allowance this compare carries below, and
/// nothing else.
const FAILED_PREFIX: &str = "[INVENTORY ARCHIVER]: Archive load for";

/// The one case whose recorded lines the port does not log, and those lines.
///
/// `item-truncated`'s member is `<InventoryItem><Name>abc`, 24 bytes, cut
/// inside the `Name` element. The pin's pull reader sits on the `Text` node
/// holding `abc`, its loop at `ExternalRepresentationUtils.cs` 90 never reaches
/// an `EndElement`, and `ReadOuterXml` at 129 does not advance a text node, so
/// the loop turns until the 60-second guard at 132 fires: the recorded abort is
/// `due to timeout` (134), after the element error the failing `Name` processor
/// logged at 108. The port parses the member with `parse_document`, which fails
/// before any processor runs, so it logs neither line and does not reproduce a
/// minute of spinning; `crates/ferroan-scene/src/iar/items.rs`'s header records
/// the divergence.
///
/// The allowance is these two lines of this one case. The fixture does not
/// require them and the run must log neither, so reproducing one retires the
/// allowance rather than widening it, and every other line of every other case
/// compares exactly in both modes.
const NOT_REPRODUCED_CASE: &str = "item-truncated";
const NOT_REPRODUCED_LINES: &[&str] = &[
    "[ExternalRepresentationUtils]: Error while parsing element Name ",
    "[ExternalRepresentationUtils]: Aborting ExecuteReadProcessors due to timeout",
];

/// The recorded lines `name` does not require, and none for any other case.
fn not_reproduced(name: &str) -> &'static [&'static str] {
    if name == NOT_REPRODUCED_CASE {
        NOT_REPRODUCED_LINES
    } else {
        &[]
    }
}

fn compare_logs(expected: &Value, got: &[Notice], name: &str, compare: &str, context: &str) {
    let expected_rows: Vec<Value> = expected
        .as_array()
        .unwrap_or_else(|| panic!("{context}: logs must be an array"))
        .to_vec();
    let got_rows: Vec<Value> = got
        .iter()
        .map(|notice| json!({"level": notice.level.as_str(), "message": notice.message}))
        .collect();
    let (expected_rows, got_rows) = if compare == "prefix" {
        (without_failed(expected_rows), without_failed(got_rows))
    } else {
        (expected_rows, got_rows)
    };
    // The allowance, if this case carries one. The run logs none of these
    // lines: a run that starts logging one fails here and the allowance is
    // retired, not stretched over the new behaviour.
    let allowed = not_reproduced(name);
    let logged: Vec<&str> = got_rows
        .iter()
        .filter_map(|row| row["message"].as_str())
        .filter(|message| allowed.contains(message))
        .collect();
    assert!(
        logged.is_empty(),
        "{context}: the run logged a line the fixture does not require of {name}, which retires the allowance: {logged:?}"
    );
    let expected_rows: Vec<Value> = expected_rows
        .into_iter()
        .filter(|row| !allowed.contains(&row["message"].as_str().unwrap_or("")))
        .collect();
    // Both modes require the same count. `prefix` differs from `full` only in
    // the line it drops, so a run that logs fewer lines than the pin fails
    // here rather than passing on the prefix it does share: the five
    // malformed-document cases are exactly the paths where the notice sequence
    // is the observable behaviour.
    assert_eq!(
        expected_rows.len(),
        got_rows.len(),
        "{context}: log line count differs"
    );
    for (index, (expected_row, got_row)) in expected_rows.iter().zip(&got_rows).enumerate() {
        assert_row_eq(expected_row, got_row, &format!("{context}: log {index}"));
    }
}

fn without_failed(rows: Vec<Value>) -> Vec<Value> {
    rows.into_iter()
        .filter(|row| {
            !row["message"]
                .as_str()
                .unwrap_or("")
                .starts_with(FAILED_PREFIX)
        })
        .collect()
}

fn compare_event(expected: &Value, got: &Option<IarOutcome>, compare: &str, context: &str) {
    match expected {
        Value::Null => assert!(
            got.is_none(),
            "{context}: the load fired an event the fixture does not record"
        ),
        Value::Object(_) => {
            let outcome = got.as_ref().unwrap_or_else(|| {
                panic!("{context}: the fixture records an event and the run fired none")
            });
            assert_eq!(
                expected["succeeded"].as_bool(),
                Some(outcome.succeeded),
                "{context}: event succeeded"
            );
            assert_eq!(
                expected["load_count"].as_i64(),
                Some(i64::from(outcome.load_count)),
                "{context}: event load count"
            );
            match expected["exception"].as_str() {
                Some(message) if compare == "full" => assert_eq!(
                    Some(message),
                    outcome.exception.as_deref(),
                    "{context}: event exception"
                ),
                Some(_) => assert!(
                    outcome.exception.is_some(),
                    "{context}: the run threw no exception the fixture records"
                ),
                None => assert!(
                    outcome.exception.is_none(),
                    "{context}: the run threw an exception the fixture does not record"
                ),
            }
        }
        other => panic!("{context}: event is neither null nor an object: {other}"),
    }
}

fn compare_rows(expected: &Value, got: &[Value], context: &str) {
    let expected_rows = expected
        .as_array()
        .unwrap_or_else(|| panic!("{context}: expected an array"));
    assert_eq!(
        expected_rows.len(),
        got.len(),
        "{context}: row count differs"
    );
    for (index, (expected_row, got_row)) in expected_rows.iter().zip(got).enumerate() {
        assert_row_eq(expected_row, got_row, &format!("{context} row {index}"));
    }
}

/// One row, field by field: a `"<now>"` expected value compares against the
/// test's clock, and every other field compares literally.
fn assert_row_eq(expected: &Value, got: &Value, context: &str) {
    let expected_fields = expected
        .as_object()
        .unwrap_or_else(|| panic!("{context}: expected an object"));
    let got_fields = got
        .as_object()
        .unwrap_or_else(|| panic!("{context}: got an object"));
    assert_eq!(
        expected_fields.len(),
        got_fields.len(),
        "{context}: field count differs"
    );
    for (key, expected_value) in expected_fields {
        let got_value = got_fields
            .get(key)
            .unwrap_or_else(|| panic!("{context}: field {key} is missing"));
        if expected_value.as_str() == Some("<now>") {
            let date = got_value
                .as_i64()
                .unwrap_or_else(|| panic!("{context}: {key} is not a number"));
            let now = i64::from(super::unix_now());
            assert!(
                (date - now).abs() <= NOW_TOLERANCE_SECS,
                "{context}: {key} {date} is not within {NOW_TOLERANCE_SECS}s of now {now}"
            );
        } else {
            assert_eq!(expected_value, got_value, "{context}: field {key}");
        }
    }
}

fn dump_row_json(row: &DumpRow, tokenizer: &mut Tokenizer) -> Value {
    match row {
        DumpRow::Folder {
            id,
            name,
            folder_type,
            parent,
            version,
        } => json!({
            "kind": "folder",
            "id": tokenizer.fold(*id),
            "name": name,
            "type": folder_type,
            "parent": tokenizer.fold(*parent),
            "version": version,
        }),
        DumpRow::Item {
            id,
            folder,
            name,
            description,
            inv_type,
            asset_id,
            asset_type,
            sale_type,
            sale_price,
            base_permissions,
            current_permissions,
            everyone_permissions,
            next_permissions,
            group_permissions,
            group_id,
            group_owned,
            flags,
            creation_date,
            experience_id,
            creator_id,
            creator_data,
        } => json!({
            "kind": "item",
            "id": tokenizer.fold(*id),
            "folder": tokenizer.fold(*folder),
            "name": name,
            "description": description,
            "inv_type": inv_type,
            "asset_id": fold_asset_id(tokenizer, *asset_type, *asset_id),
            "asset_type": asset_type,
            "sale_type": sale_type,
            "sale_price": sale_price,
            "base_permissions": base_permissions,
            "current_permissions": current_permissions,
            "everyone_permissions": everyone_permissions,
            "next_permissions": next_permissions,
            "group_permissions": group_permissions,
            "group_id": group_id.to_string(),
            "group_owned": group_owned,
            "flags": flags,
            "creation_date": creation_date,
            "experience_id": experience_id.to_string(),
            "creator_id": creator_id,
            "creator_data": creator_data,
        }),
    }
}

/// The asset id folds only for a link item, whose asset id the load remaps
/// to the minted target id (`LoadInventoryLinks`). An ordinary item's asset
/// id is the archive's own literal — `LoadItem` mints the item's id but
/// never touches its asset id — so it compares as written and a wrong write
/// cannot hide behind a token's first-appearance order.
fn fold_asset_id(tokenizer: &mut Tokenizer, asset_type: i32, asset_id: Uuid) -> Value {
    if asset_type == ASSET_TYPE_LINK {
        json!(tokenizer.fold(asset_id))
    } else {
        json!(asset_id.to_string())
    }
}

fn folder_json(folder: &IarFolder, tokenizer: &mut Tokenizer) -> Value {
    json!({
        "kind": "folder",
        "id": tokenizer.fold(folder.id),
        "name": folder.name,
        "type": folder.folder_type,
        "parent": tokenizer.fold(folder.parent),
        "version": folder.version,
    })
}

fn item_json(item: &IarItem, tokenizer: &mut Tokenizer) -> Value {
    json!({
        "kind": "item",
        "id": tokenizer.fold(item.id),
        "folder": tokenizer.fold(item.folder),
        "name": item.name,
        "description": item.description,
        "inv_type": item.inv_type,
        "asset_id": fold_asset_id(tokenizer, item.asset_type, item.asset_id),
        "asset_type": item.asset_type,
        "sale_type": item.sale_type,
        "sale_price": item.sale_price,
        "base_permissions": item.base_permissions,
        "current_permissions": item.current_permissions,
        "everyone_permissions": item.everyone_permissions,
        "next_permissions": item.next_permissions,
        "group_permissions": item.group_permissions,
        "group_id": item.group_id.to_string(),
        "group_owned": item.group_owned,
        "flags": item.flags,
        "creation_date": item.creation_date,
        "experience_id": item.experience_id.to_string(),
        "creator_id": item.creator_id,
        "creator_data": item.creator_data,
    })
}

fn decode_archive(case: &Value, name: &str) -> Vec<u8> {
    let text = text_field(&case["archive"], name);
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap_or_else(|error| panic!("{name}: the archive is not base64: {error}"))
}

fn text_field<'a>(value: &'a Value, context: &str) -> &'a str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("{context}: expected a string"))
}

fn uuid_field(value: &Value, context: &str) -> Uuid {
    let text = text_field(value, context);
    Uuid::parse_str(text).unwrap_or_else(|error| panic!("{context}: {text} is not a uuid: {error}"))
}

fn number_field(value: &Value, context: &str) -> i64 {
    value
        .as_i64()
        .unwrap_or_else(|| panic!("{context}: expected a number"))
}

/// A case name the fixture does not carry, so `not_reproduced` answers empty
/// and the compare tests below exercise its own rules rather than an allowance.
const NO_ALLOWANCE_CASE: &str = "a-case-the-fixture-does-not-carry";

/// The three rows the `prefix` compare tests build: the command's line, one
/// parse error, and the failed-summary line the filter drops from both sides.
fn prefix_logs() -> Value {
    json!([
        {
            "level": "Information",
            "message": "[INVENTORY ARCHIVER]: Loading archive a.iar to inventory path  for Percy Shelley"
        },
        {
            "level": "Error",
            "message": "[ExternalRepresentationUtils]: Error while parsing element Name"
        },
        {
            "level": "Information",
            "message": "[INVENTORY ARCHIVER]: Archive load for Percy Shelley failed - Line 1, position 9"
        },
    ])
}

/// The port's notices for those rows, with or without the summary line the
/// filter drops. The messages are the rows' own, so a compare that gets here
/// is comparing equal text and only the count can fail it.
fn prefix_notices(summary: bool) -> Vec<Notice> {
    let mut out = vec![
        Notice::information(
            "[INVENTORY ARCHIVER]: Loading archive a.iar to inventory path  for Percy Shelley",
        ),
        Notice::error("[ExternalRepresentationUtils]: Error while parsing element Name"),
    ];
    if summary {
        out.push(Notice::information(
            "[INVENTORY ARCHIVER]: Archive load for Percy Shelley failed - Line 1, position 9",
        ));
    }
    out
}

/// The five `prefix` cases are the malformed-document paths where the notice
/// sequence is the observable behaviour, so the compare has to require every
/// line the pin recorded and not only the prefix the two sides happen to
/// share. A run that logs both kept lines compares clean, and so does one that
/// also logs the summary line, because the filter drops it from both sides.
#[test]
fn the_prefix_compare_keeps_every_recorded_line() {
    let logs = prefix_logs();
    compare_logs(
        &logs,
        &prefix_notices(false),
        NO_ALLOWANCE_CASE,
        "prefix",
        "the two kept lines",
    );
    compare_logs(
        &logs,
        &prefix_notices(true),
        NO_ALLOWANCE_CASE,
        "prefix",
        "the summary line logged as well",
    );
}

/// One line short of the fixture fails the `prefix` compare. This is the hole
/// the count relaxation left open: `got <= expected` let a run drop a recorded
/// notice and pass on the lines it did share, which is invisible on exactly
/// the cases whose whole observable behaviour is the notice sequence.
#[test]
#[should_panic(expected = "log line count differs")]
fn the_prefix_compare_fails_on_one_missing_line() {
    let mut short = prefix_notices(false);
    short.pop();
    compare_logs(
        &prefix_logs(),
        &short,
        NO_ALLOWANCE_CASE,
        "prefix",
        "the run that dropped a line",
    );
}

/// One line past the fixture fails it too, and the filter does not swallow the
/// extra: it drops the summary line by its prefix and nothing else.
#[test]
#[should_panic(expected = "log line count differs")]
fn the_prefix_compare_fails_on_one_extra_line() {
    let mut extra = prefix_notices(true);
    extra.push(Notice::warning(
        "[OSP RESOLVER]: Ignoring unseparated name n=First Last",
    ));
    compare_logs(
        &prefix_logs(),
        &extra,
        NO_ALLOWANCE_CASE,
        "prefix",
        "the run that logged one line past the fixture",
    );
}

/// The allowance cannot rot. It names one case the fixture carries, that case
/// is a `prefix` one, both of its lines are recorded in each of the case's two
/// parts, and no other case gets the same licence — `item-structural` records
/// the very same element error and logs it, so it compares exactly.
#[test]
fn the_not_reproduced_allowance_names_a_recorded_case() {
    let document = fixture();
    let cases = document["cases"]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture lists no cases"));
    let case = cases
        .iter()
        .find(|candidate| candidate["name"].as_str() == Some(NOT_REPRODUCED_CASE))
        .unwrap_or_else(|| {
            panic!("the allowance names {NOT_REPRODUCED_CASE}, which the fixture does not carry")
        });
    assert_eq!(
        case["compare"].as_str(),
        Some("prefix"),
        "{NOT_REPRODUCED_CASE} is not a prefix case"
    );
    for part in ["part_a", "part_b"] {
        let logs = case[part]["logs"]
            .as_array()
            .unwrap_or_else(|| panic!("{NOT_REPRODUCED_CASE}: {part} records no logs"));
        for line in NOT_REPRODUCED_LINES {
            assert!(
                logs.iter()
                    .any(|row| row["message"].as_str() == Some(*line)),
                "{NOT_REPRODUCED_CASE}: {part} does not record {line:?}, so the allowance retires"
            );
        }
    }
    assert!(
        not_reproduced("item-structural").is_empty(),
        "the allowance reached a case that records the same element error and logs it"
    );
    assert!(
        not_reproduced(NO_ALLOWANCE_CASE).is_empty(),
        "a case the fixture does not carry was given an allowance"
    );
}

/// The recorded item events: every crafted item's
/// `SendBulkUpdateInventoryItem` LLSD event, rebuilt from the input fields
/// the oracle recorded beside the bytes and compared byte for byte with what
/// the pinned module enqueued. The input row is the constructed item, so the
/// comparison reads the pin's input and not a read-back of its output: the
/// zero and set uuids, the empty, escaped and over-length names, the
/// boundary-split multibyte cut, the masks at both ends of the range, the
/// negative sbyte pair, the flags inside and outside the wire mask, the
/// epoch date, the group and the sale each land on a case that separates
/// them.
#[test]
fn the_iar_item_events_match_the_pin10_record() {
    let document = fixture();
    assert_eq!(
        document["revision"].as_str(),
        Some(REVISION),
        "the fixture was recorded at another revision"
    );
    let items = document["items"]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture records no items"));
    assert!(!items.is_empty(), "the fixture lists no items");
    let mut seen = HashSet::new();
    for row in items {
        let name = text_field(&row["name"], "items").to_owned();
        assert!(seen.insert(name.clone()), "duplicate item {name}");
        let agent = uuid_field(&row["avatar"], &name);
        let transaction = uuid_field(&row["transaction"], &name);
        let item = item_from_event_fields(&row["item"], &name);
        let expected = decode_base64(text_field(&row["event"], &name), &name);
        let got = item_event(agent, &item, transaction);
        assert_eq!(got, expected, "{name}: the recorded event differs");
    }
}

/// The recorded folder walk: the seeded tree, the stored items and the
/// storage order feed `folder_packets`, and every packet the walk returns is
/// compared against the recorded packet twice — the recorded bytes decode to
/// exactly the packet the walk built, and the Rust encoder reproduces the
/// recorded bytes zero-coding included. The rows carry distinct values in
/// every field the block reads, so a swapped or dropped mapping fails here
/// rather than hiding behind an equal default.
#[test]
fn the_iar_folder_walk_matches_the_pin10_record() {
    let document = fixture();
    assert_eq!(
        document["revision"].as_str(),
        Some(REVISION),
        "the fixture was recorded at another revision"
    );
    let section = document["packets"]
        .as_array()
        .and_then(|rows| rows.first())
        .unwrap_or_else(|| panic!("the fixture records no packet walk"));
    let agent = uuid_field(&section["walker"], "packets");
    let transaction = uuid_field(&section["transaction"], "packets");

    let mut tree = WalkTree {
        agent,
        ..WalkTree::default()
    };
    for row in section["folders"]
        .as_array()
        .unwrap_or_else(|| panic!("packets: the walk records no folders"))
    {
        let context = "packets: a folder row";
        assert_eq!(
            text_field(&row["kind"], context),
            "folder",
            "{context}: the seed carries another kind"
        );
        let id = uuid_field(&row["id"], context);
        assert!(
            tree.folders
                .insert(
                    id,
                    PushFolder {
                        id,
                        parent: uuid_field(&row["parent"], context),
                        type_: number_field(&row["type"], context) as i8,
                        name: text_field(&row["name"], context).to_owned(),
                    },
                )
                .is_none(),
            "{context}: duplicate folder {id}"
        );
    }
    for row in section["inputs"]
        .as_array()
        .unwrap_or_else(|| panic!("packets: the walk records no stored items"))
    {
        let item = item_from_walk_input(row, "packets");
        assert!(
            tree.inputs.insert(item.item_id, item).is_none(),
            "packets: the walk stored an item id twice"
        );
    }
    for row in section["content_order"]
        .as_array()
        .unwrap_or_else(|| panic!("packets: the walk records no storage order"))
    {
        let context = "packets: a storage-order row";
        let folder = uuid_field(&row["folder"], context);
        let items = row["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{context}: no items list"))
            .iter()
            .map(|value| uuid_field(value, context))
            .collect();
        let subfolders = row["subfolders"]
            .as_array()
            .unwrap_or_else(|| panic!("{context}: no subfolders list"))
            .iter()
            .map(|value| uuid_field(value, context))
            .collect();
        assert!(
            tree.order.insert(folder, (items, subfolders)).is_none(),
            "{context}: folder {folder} appears twice in the storage order"
        );
    }

    // The walk starts at the walker's root folder: the one seeded folder
    // whose parent is the zero uuid. The `walker` key is the account, not
    // the folder.
    let roots: Vec<&PushFolder> = tree
        .folders
        .values()
        .filter(|f| f.parent.is_nil())
        .collect();
    assert_eq!(
        roots.len(),
        1,
        "packets: the seed carries {roots:?} root folders"
    );
    let root = roots[0].clone();
    let packets = folder_packets(agent, &root, &mut tree, transaction);
    let recorded = section["packets"]
        .as_array()
        .unwrap_or_else(|| panic!("packets: the walk records no packets"));
    assert_eq!(
        packets.len(),
        recorded.len(),
        "the walk sent a different number of packets than the pin recorded"
    );
    for (index, (got, row)) in packets.iter().zip(recorded).enumerate() {
        let context = format!("packets: packet {index}");
        assert_eq!(
            uuid_field(&row["agent"], &context),
            got.agent_data.agent_id,
            "{context}: the agent differs"
        );
        assert_eq!(
            uuid_field(&row["transaction"], &context),
            got.agent_data.transaction_id,
            "{context}: the transaction differs"
        );
        let wire = decode_base64(text_field(&row["b64"], &context), &context);
        // The recorded bytes are OpenMetaverse's `ToBytes`: a six-byte
        // packet header, the message number, and the raw body. The header's
        // zerocoded attribute is a marker here, not the datagram coding —
        // `ToBytes` does not code the body — so the body is read directly
        // instead of through `parse_packet`, which would zero-decode it on
        // that bit.
        let mut number = Vec::new();
        BulkUpdateInventory::ID.encode(&mut number);
        assert!(
            wire.len() > 6 + number.len(),
            "{context}: the recorded bytes are too short for a packet"
        );
        assert_eq!(
            &wire[6..6 + number.len()],
            number.as_slice(),
            "{context}: the recorded bytes do not carry the message number after the header"
        );
        let body = &wire[6 + number.len()..];
        let decoded = BulkUpdateInventory::decode(body)
            .unwrap_or_else(|error| panic!("{context}: the recorded bytes do not decode: {error}"));
        assert_eq!(
            &decoded, got,
            "{context}: the fields differ from the recorded bytes"
        );
        // The encoder reproduces the body bytes from the fields the walk
        // built, so the datagram the circuit sends carries exactly the
        // pin's blocks.
        let mut writer = Writer::new();
        got.encode_body(&mut writer);
        assert_eq!(
            writer.buf, body,
            "{context}: the Rust encoder does not reproduce the recorded body"
        );
    }
}

/// The recorded tree behind the walk: the folders, the stored items by id
/// and the storage order each folder's contents came back in.
#[derive(Default)]
struct WalkTree {
    agent: Uuid,
    folders: HashMap<Uuid, PushFolder>,
    inputs: HashMap<Uuid, PushItem>,
    order: HashMap<Uuid, (Vec<Uuid>, Vec<Uuid>)>,
}

impl IarFolderContents for WalkTree {
    fn folder_content(&mut self, agent: Uuid, folder: Uuid) -> FolderContents {
        assert_eq!(
            agent, self.agent,
            "the walk read folder contents for another agent"
        );
        let (items, folders) = self.order.get(&folder).unwrap_or_else(|| {
            panic!("the walk read the contents of {folder}, which the record does not order")
        });
        FolderContents {
            items: items
                .iter()
                .map(|id| {
                    self.inputs
                        .get(id)
                        .unwrap_or_else(|| {
                            panic!("the walk took item {id}, which the record did not store")
                        })
                        .clone()
                })
                .collect(),
            folders: folders
                .iter()
                .map(|id| {
                    self.folders
                        .get(id)
                        .unwrap_or_else(|| {
                            panic!("the walk entered folder {id}, which the record does not carry")
                        })
                        .clone()
                })
                .collect(),
        }
    }
}

/// The recorded item as the event handler reads it — the item's own field
/// names — cast the way the pin casts: the sbyte pair for the type and the
/// inventory type, the wire masks for the permissions.
fn item_from_event_fields(value: &Value, context: &str) -> PushItem {
    PushItem {
        item_id: uuid_field(&value["item_id"], context),
        asset_id: uuid_field(&value["asset_id"], context),
        folder: uuid_field(&value["folder"], context),
        creator_id: uuid_field(&value["creator_id"], context),
        owner_id: uuid_field(&value["owner"], context),
        group_id: uuid_field(&value["group_id"], context),
        group_owned: value["group_owned"]
            .as_bool()
            .unwrap_or_else(|| panic!("{context}: expected a bool")),
        base_mask: number_field(&value["base_permissions"], context) as u32,
        owner_mask: number_field(&value["current_permissions"], context) as u32,
        group_mask: number_field(&value["group_permissions"], context) as u32,
        everyone_mask: number_field(&value["everyone_permissions"], context) as u32,
        next_owner_mask: number_field(&value["next_permissions"], context) as u32,
        asset_type: number_field(&value["asset_type"], context) as i8,
        inv_type: number_field(&value["inv_type"], context) as i8,
        flags: number_field(&value["flags"], context) as u32,
        sale_type: number_field(&value["sale_type"], context) as u8,
        sale_price: number_field(&value["sale_price"], context) as i32,
        name: text_field(&value["name"], context).to_owned(),
        description: text_field(&value["description"], context).to_owned(),
        creation_date: number_field(&value["creation_date"], context) as i32,
    }
}

/// The recorded stored item as the walk's block generator reads it — the
/// packet block's field names, the raw pre-cut texts and the raw pre-mask
/// flags.
fn item_from_walk_input(value: &Value, context: &str) -> PushItem {
    PushItem {
        item_id: uuid_field(&value["item_id"], context),
        asset_id: uuid_field(&value["asset_id"], context),
        folder: uuid_field(&value["folder"], context),
        creator_id: uuid_field(&value["creator_id"], context),
        owner_id: uuid_field(&value["owner"], context),
        group_id: uuid_field(&value["group_id"], context),
        group_owned: value["group_owned"]
            .as_bool()
            .unwrap_or_else(|| panic!("{context}: expected a bool")),
        base_mask: number_field(&value["base_mask"], context) as u32,
        owner_mask: number_field(&value["owner_mask"], context) as u32,
        group_mask: number_field(&value["group_mask"], context) as u32,
        everyone_mask: number_field(&value["everyone_mask"], context) as u32,
        next_owner_mask: number_field(&value["next_mask"], context) as u32,
        asset_type: number_field(&value["asset_type"], context) as i8,
        inv_type: number_field(&value["inv_type"], context) as i8,
        flags: number_field(&value["flags"], context) as u32,
        sale_type: number_field(&value["sale_type"], context) as u8,
        sale_price: number_field(&value["sale_price"], context) as i32,
        name: text_field(&value["name"], context).to_owned(),
        description: text_field(&value["description"], context).to_owned(),
        creation_date: number_field(&value["creation_date"], context) as i32,
    }
}

fn decode_base64(text: &str, context: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .unwrap_or_else(|error| panic!("{context}: the bytes are not base64: {error}"))
}
