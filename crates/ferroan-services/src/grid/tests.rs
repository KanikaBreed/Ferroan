// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `POST /grid` dispatch over the Null regions provider.
//!
//! The fixture replay in `tests/grid_service.rs` compares these documents
//! byte for byte against the pin's recorded replies; these tests pin the
//! shapes the row names at the dispatch level: the two reply documents, the
//! version check, the registration refusals in the pin's order, the `sizeY`
//! else-branch wire result (TB303), the `get_*` documents, and the refusals
//! `GridServiceBase`'s storage keys answer before a service opens.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_http::MAX_QUERY_BYTES;
use tower::ServiceExt;
use uuid::Uuid;

use super::GridHttp;
use super::http::dispatch;
use super::service::{GridService, GridSettings, SystemClock};
use super::wire::{FAILURE_XML, SUCCESS_XML, failure_xml};
use crate::regions::NullRegionData;

fn service() -> GridService<NullRegionData, SystemClock> {
    GridService::new(
        Arc::new(NullRegionData::local()),
        Arc::new(SystemClock),
        GridSettings::default(),
    )
}

fn id(n: u8) -> Uuid {
    Uuid::from_u128(u128::from(n))
}

fn register_body(n: u8, x: i32, y: i32) -> String {
    format!(
        "SCOPEID={scope}&VERSIONMIN=1&VERSIONMAX=1&METHOD=register&uuid={uuid}&locX={x}&locY={y}&sizeX=256&sizeY=256&regionName=Region%20{n}&serverIP=10.0.0.1&serverHttpPort=9000&serverPort=8002&regionMapTexture={nil}&parcelMapTexture={nil}&access=13&regionSecret=secret&owner_uuid={owner}&Token=token",
        scope = Uuid::nil(),
        uuid = id(n),
        owner = id(n + 100),
        nil = Uuid::nil(),
    )
}

#[tokio::test]
async fn a_full_registration_succeeds_and_reads_back() {
    let service = service();
    let reply = dispatch(&service, &register_body(1, 4352, 4352)).await;
    assert_eq!(reply, SUCCESS_XML);

    let reply = dispatch(
        &service,
        &format!("METHOD=get_region_by_uuid&REGIONID={}", id(1)),
    )
    .await;
    let text = String::from_utf8(reply).unwrap();
    // The compact document, the sixteen keys in the pin's order, and the
    // values the registration carried.
    assert!(text.starts_with("<?xml version=\"1.0\"?><ServerResponse><result type=\"List\">"));
    assert!(text.contains(&format!("<uuid>{}</uuid>", id(1))), "{text}");
    assert!(text.contains("<locX>4352</locX><locY>4352</locY>"));
    assert!(text.contains("<sizeX>256</sizeX><sizeY>256</sizeY>"));
    assert!(text.contains("<regionName>Region 1</regionName>"));
    assert!(text.contains("<flags>4</flags>"));
    assert!(text.contains("<serverIP>10.0.0.1</serverIP>"));
    assert!(text.contains("<serverHttpPort>9000</serverHttpPort>"));
    assert!(text.contains("<serverURI>http://10.0.0.1:9000/</serverURI>"));
    assert!(text.contains("<serverPort>8002</serverPort>"));
    assert!(text.contains("<access>13</access>"));
    assert!(text.contains("<regionSecret>secret</regionSecret>"));
    assert!(
        text.contains(&format!("<owner_uuid>{}</owner_uuid>", id(101))),
        "{text}"
    );
    assert!(text.contains("<Token>token</Token>"));
    assert!(text.ends_with("</result></ServerResponse>"));
}

#[tokio::test]
async fn the_version_check_overlaps_only_at_one() {
    let service = service();
    // Both bounds default to 0: a request without them fails.
    let reply = dispatch(&service, "METHOD=register&uuid=1").await;
    assert_eq!(reply, FAILURE_XML.to_vec());

    for body in [
        register_body(2, 4352, 4608)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=0&VERSIONMAX=2"),
        register_body(3, 4352, 4864)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=-1&VERSIONMAX=9"),
        register_body(4, 4352, 5120),
    ] {
        assert_eq!(dispatch(&service, &body).await, SUCCESS_XML, "{body}");
    }
    for body in [
        register_body(5, 4352, 5376)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=2&VERSIONMAX=2"),
        register_body(6, 4352, 5632)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=0&VERSIONMAX=0"),
        register_body(7, 4352, 5888)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=1&VERSIONMAX=0"),
        register_body(8, 4352, 6144)
            .replace("VERSIONMIN=1&VERSIONMAX=1", "VERSIONMIN=x&VERSIONMAX=x"),
    ] {
        assert_eq!(
            dispatch(&service, &body).await,
            FAILURE_XML.to_vec(),
            "{body}"
        );
    }
}

#[tokio::test]
async fn the_registration_refusals_keep_the_pins_order_and_words() {
    let service = service();
    // The zero UUID refuses before anything else.
    let reply = dispatch(
        &service,
        &register_body(0, 4352, 4352).replace(&id(0).to_string(), &Uuid::nil().to_string()),
    )
    .await;
    assert_eq!(reply, failure_xml("Invalid RegionID - cannot be zero UUID"));

    // The position bound: 4096 refuses, 4352 passes, and only Y is checked.
    let reply = dispatch(&service, &register_body(9, 1024, 4096)).await;
    assert_eq!(
        reply,
        failure_xml("Region location reserved for HG links coord Y must be higher than 16")
    );
    assert_eq!(
        dispatch(&service, &register_body(10, 4352, 4352)).await,
        SUCCESS_XML
    );

    // The overlap: a different id in the box refuses.
    let reply = dispatch(&service, &register_body(11, 4352 + 128, 4352)).await;
    assert_eq!(reply, failure_xml("Region overlaps another region"));

    // The duplicate name: another id under the same name refuses.
    let reply = dispatch(
        &service,
        &register_body(12, 4352, 6400).replace("Region%2012", "Region%2010"),
    )
    .await;
    assert_eq!(reply, failure_xml("Duplicate region name"));
}

#[tokio::test]
async fn a_bad_field_answers_the_communication_failure() {
    let service = service();
    // The constructor's refusals: a braced uuid, a non-integer locX, an
    // out-of-range access.
    for body in [
        register_body(13, 4352, 6656).replace(
            &id(13).to_string(),
            "{6ba7b810-9dad-11d1-80b4-00c04fd430c8}",
        ),
        register_body(14, 4352, 6912).replace("locX=4352", "locX=abc"),
        register_body(15, 4352, 7168).replace("access=13", "access=256"),
        // No serverPort: the endpoint is null and ToKeyValuePairs throws.
        register_body(16, 4352, 7424).replace("&serverPort=8002", ""),
    ] {
        let reply = dispatch(&service, &body).await;
        if body.contains("serverPort=8002") {
            // The constructor's refusals: the communication message.
            assert_eq!(
                reply,
                failure_xml("Error communicating with grid service"),
                "{body}"
            );
        } else {
            // The null endpoint fails inside RegisterRegion, past the
            // constructor: the bare failure, not the communication message.
            assert_eq!(reply, FAILURE_XML.to_vec(), "{body}");
        }
    }
}

#[tokio::test]
async fn the_size_y_else_branch_keeps_the_pins_wire_result() {
    let service = service();
    // TB303: a registration without sizeY stores sizeY 0 and forces sizeX to
    // 256 whatever the request said.
    let body = register_body(17, 4352, 7680).replace("&sizeX=256&sizeY=256", "&sizeX=512");
    assert_eq!(dispatch(&service, &body).await, SUCCESS_XML);
    let reply = dispatch(
        &service,
        &format!("METHOD=get_region_by_uuid&REGIONID={}", id(17)),
    )
    .await;
    let text = String::from_utf8(reply).unwrap();
    assert!(
        text.contains("<sizeX>256</sizeX><sizeY>0</sizeY>"),
        "{text}"
    );
}

#[tokio::test]
async fn deregister_answers_the_two_documents() {
    let service = service();
    assert_eq!(
        dispatch(&service, &register_body(18, 4352, 7936)).await,
        SUCCESS_XML
    );
    assert_eq!(
        dispatch(&service, &format!("METHOD=deregister&REGIONID={}", id(18)),).await,
        SUCCESS_XML
    );
    // The row is gone: the lookup answers the null result.
    let reply = dispatch(
        &service,
        &format!("METHOD=get_region_by_uuid&REGIONID={}", id(18)),
    )
    .await;
    assert_eq!(
        String::from_utf8(reply).unwrap(),
        "<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>"
    );
    // An unknown id refuses with the bare document.
    assert_eq!(
        dispatch(&service, &format!("METHOD=deregister&REGIONID={}", id(19)),).await,
        FAILURE_XML.to_vec()
    );
}

#[tokio::test]
async fn the_neighbour_document_numbers_the_rows() {
    let service = service();
    // The empty answer.
    let reply = dispatch(
        &service,
        &format!("METHOD=get_neighbours&REGIONID={}", id(20)),
    )
    .await;
    assert_eq!(
        String::from_utf8(reply).unwrap(),
        "<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>"
    );

    assert_eq!(
        dispatch(&service, &register_body(20, 4352, 8192)).await,
        SUCCESS_XML
    );
    assert_eq!(
        dispatch(&service, &register_body(21, 4352 + 256, 8192)).await,
        SUCCESS_XML
    );
    let reply = dispatch(
        &service,
        &format!("METHOD=get_neighbours&REGIONID={}", id(20)),
    )
    .await;
    let text = String::from_utf8(reply).unwrap();
    assert!(text.contains("<region0 type=\"List\">"), "{text}");
    assert!(text.contains(&format!("<uuid>{}</uuid>", id(21))), "{text}");
    // The region itself is not its own neighbour.
    assert!(!text.contains("<region1 "), "{text}");
}

#[tokio::test]
async fn the_position_lookup_snaps_to_the_region_grid() {
    let service = service();
    assert_eq!(
        dispatch(&service, &register_body(22, 4352, 8448)).await,
        SUCCESS_XML
    );
    for point in ["X=4352&Y=8448", "X=4500&Y=8600", "X=4607&Y=8703"] {
        let reply = dispatch(&service, &format!("METHOD=get_region_by_position&{point}")).await;
        let text = String::from_utf8(reply).unwrap();
        assert!(
            text.contains(&format!("<uuid>{}</uuid>", id(22))),
            "{point}: {text}"
        );
    }
    // A miss answers the null result, and a value that does not parse is zero.
    let reply = dispatch(&service, "METHOD=get_region_by_position&X=abc&Y=99999").await;
    assert_eq!(
        String::from_utf8(reply).unwrap(),
        "<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>"
    );
}

#[tokio::test]
async fn the_dispatcher_refuses_what_it_cannot_route() {
    let service = service();
    // No METHOD, an unknown method, and a method the parse refuses.
    for body in [
        "uuid=1",
        "METHOD=get_region_by_name&NAME=Alpha",
        "METHOD=",
        "METHOD[]=register",
    ] {
        assert_eq!(
            dispatch(&service, body).await,
            FAILURE_XML.to_vec(),
            "{body}"
        );
    }
    // The scope and region id parsers refuse what UUID.TryParse refuses and
    // keep the zero: the pin's handler initialises both ids to UUID.Zero and
    // TryParse's into them (GridServerPostHandler.cs 261-271), so a refused
    // spelling leaves the zero and the reply is the null result, never the
    // failure document. Every refused spelling below fails the measured rule
    // (dotnet.rs parse_uuid: the 36-character hyphenated form and the
    // 32-hex form, ASCII spaces at the ends, and nothing else), and each is
    // answered against a seeded region that an accepted spelling finds, so
    // the pair cannot pass with both paths missing the region.
    assert_eq!(
        dispatch(&service, &register_body(23, 4608, 4608)).await,
        SUCCESS_XML
    );
    let null_doc = "<?xml version=\"1.0\"?><ServerResponse><result>null</result></ServerResponse>";
    let canonical = id(23).to_string();
    let flat = id(23).simple().to_string();
    let short: String = canonical.chars().take(31).collect();
    let braced = format!("{{{canonical}}}");
    let urn = format!("urn:uuid:{canonical}");
    let tabbed = format!("\t{canonical}\t");
    let spaced = format!(" {canonical} ");
    for refused in [
        "not-a-uuid",
        braced.as_str(),
        urn.as_str(),
        short.as_str(),
        tabbed.as_str(),
    ] {
        let reply = dispatch(
            &service,
            &format!("METHOD=get_region_by_uuid&REGIONID={refused}"),
        )
        .await;
        assert_eq!(String::from_utf8_lossy(&reply), null_doc, "{refused}");
    }
    for accepted in [canonical.as_str(), flat.as_str(), spaced.as_str()] {
        let reply = dispatch(
            &service,
            &format!("METHOD=get_region_by_uuid&REGIONID={accepted}"),
        )
        .await;
        let text = String::from_utf8_lossy(&reply);
        assert!(
            text.contains(&format!("<uuid>{}</uuid>", id(23))),
            "{accepted}: {text}"
        );
    }
    // The same refusal on the scope side. The pin's handler TryParse's the
    // SCOPEID into a UUID.Zero-initialised id (GridServerPostHandler.cs
    // 263-265), and this port's Null store keys rows by region id alone
    // (get_by_id does not read the scope), so a refused spelling cannot be
    // told from the accepted ones by what the lookup finds; what the scope
    // side pins is that a refused spelling never answers the failure
    // document - the zero proceeds to the lookup - and the accepted spelling
    // answers the region.
    assert_eq!(
        dispatch(&service, &register_body(24, 4864, 4864)).await,
        SUCCESS_XML
    );
    let scope_ok = id(9).to_string();
    let scope_braced = format!("{{{scope_ok}}}");
    let scope_urn = format!("urn:uuid:{scope_ok}");
    for scope in [
        scope_ok.as_str(),
        "not-a-uuid",
        scope_braced.as_str(),
        scope_urn.as_str(),
    ] {
        let reply = dispatch(
            &service,
            &format!(
                "METHOD=get_region_by_uuid&REGIONID={}&SCOPEID={scope}",
                id(24)
            ),
        )
        .await;
        let text = String::from_utf8_lossy(&reply);
        assert!(
            text.contains(&format!("<uuid>{}</uuid>", id(24))),
            "{scope}: {text}"
        );
    }
}

// --- opening from the [GridService] section ---

fn null_open_config() -> Config {
    let mut config = Config::default();
    config.set(
        "GridService",
        "LocalServiceModule",
        "OpenSim.Services.GridService.dll:GridService",
    );
    config.set("GridService", "StorageProvider", "OpenSim.Data.Null.dll");
    config.set("GridService", "ConnectionString", "!static");
    config
}

/// The refusal text of an opening that must fail.
async fn open_error(config: &Config) -> String {
    let Err(error) = GridHttp::open(config).await else {
        panic!("the configuration was accepted");
    };
    error.to_string()
}

#[tokio::test]
async fn open_refuses_a_foreign_local_service_module() {
    let mut config = null_open_config();
    config.set(
        "GridService",
        "LocalServiceModule",
        "OpenSim.Services.Foo.dll:Foo",
    );
    assert!(
        open_error(&config).await.contains("LocalServiceModule"),
        "the foreign module refused"
    );
}

#[tokio::test]
async fn open_refuses_a_missing_section() {
    assert!(
        open_error(&Config::default())
            .await
            .contains("LocalServiceModule"),
        "the absent section refused"
    );
}

#[tokio::test]
async fn open_refuses_a_mysql_provider_without_a_connection() {
    let mut config = Config::default();
    config.set(
        "GridService",
        "LocalServiceModule",
        "OpenSim.Services.GridService.dll:GridService",
    );
    config.set("GridService", "StorageProvider", "OpenSim.Data.MySQL.dll");
    assert!(
        open_error(&config).await.contains("ConnectionString"),
        "the connectionless MySQL provider refused"
    );
}

#[tokio::test]
async fn open_refuses_a_foreign_storage_provider() {
    let mut config = null_open_config();
    config.set("GridService", "StorageProvider", "OpenSim.Data.SQLite.dll");
    assert!(
        open_error(&config).await.contains("Null or MySQL"),
        "the foreign provider refused"
    );
}

#[tokio::test]
async fn open_refuses_an_authentication_service() {
    let mut config = null_open_config();
    config.set(
        "GridService",
        "AuthenticationService",
        "OpenSim.Services.AuthenticationService.dll:AuthenticationService",
    );
    assert!(
        open_error(&config).await.contains("AuthenticationService"),
        "the authentication service refused"
    );
}

#[tokio::test]
async fn open_refuses_a_bad_boolean() {
    let mut config = null_open_config();
    config.set("GridService", "AllowllHTTPRequestIn", "maybe");
    assert!(
        open_error(&config).await.contains("not a boolean"),
        "the bad boolean refused"
    );
}

#[tokio::test]
async fn open_refuses_the_spellings_the_pins_get_boolean_throws_on() {
    // Probed on nini-core 0.9.2.16 (.NET 10.0.114): GetBoolean throws
    // ArgumentException for yes/on/1/the empty value, so the pin's service
    // start fails on each; the branch refuses the open the same way instead
    // of reading them as true (yes/on) or swallowing them to a default
    // (the section keys, which previously never failed at all).
    for value in ["yes", "on", "1", ""] {
        let mut config = null_open_config();
        config.set("GridService", "DeleteOnUnregister", value);
        assert!(
            open_error(&config).await.contains("not a boolean"),
            "DeleteOnUnregister={value:?} refused"
        );
        let mut config = null_open_config();
        config.set("GridService", "AllowllHTTPRequestIn", value);
        assert!(
            open_error(&config).await.contains("not a boolean"),
            "AllowllHTTPRequestIn={value:?} refused"
        );
        let mut config = null_open_config();
        config.set("Network", "https_main", value);
        assert!(
            open_error(&config).await.contains("not a boolean"),
            "https_main={value:?} refused"
        );
    }
}

#[tokio::test]
async fn open_accepts_the_pins_get_boolean_spellings() {
    // The probed acceptance set, positively: case-insensitive true/false
    // with ASCII-whitespace edges opens; a padded ` true ` is the value
    // Nini's own load stores trimmed, so it opens too.
    for value in ["true", "TRUE", "True", " true ", "false", " FALSE "] {
        let mut config = null_open_config();
        config.set("GridService", "DeleteOnUnregister", value);
        config.set("GridService", "AllowDuplicateNames", value);
        config.set("GridService", "AllowllHTTPRequestIn", value);
        assert!(
            GridHttp::open(&config).await.is_ok(),
            "the boolean {value:?} was accepted by the pin's rules but refused here"
        );
    }
}

#[tokio::test]
async fn open_refuses_https_main() {
    let mut config = null_open_config();
    config.set("Network", "https_main", "true");
    assert!(
        open_error(&config).await.contains("https_main"),
        "the https section refused"
    );
}

/// `https_main` has no two-section rule to follow. The pin's only read of the
/// key in the whole tree is `GridHttpServerFactory.cs` 51, over the
/// `config.Configs["Network"]` it takes at 41 — there is no `[GridService]`
/// read and no `Util.GetConfigVarFromSections` call for it — so a section value
/// is not the pin's and the open must not read it. The refusal itself is this
/// build's HTTP-only limit, the one the crate's other openers carry, not a
/// claim that the pin refuses.
#[tokio::test]
async fn https_main_is_read_from_network_only() {
    let mut config = null_open_config();
    config.set("GridService", "https_main", "true");
    assert!(
        GridHttp::open(&config).await.is_ok(),
        "a [GridService] https_main is not the pin's key and must not refuse the open"
    );

    let mut config = null_open_config();
    config.set("Network", "https_main", "true");
    assert!(
        open_error(&config).await.contains("https_main"),
        "the [Network] key still refuses"
    );
}

/// The status a shard-headered registration gets through the opened handler,
/// the only observable `ServiceAuth.Create` leaves: `DisallowLlHttpRequest`
/// makes `post_grid` answer 403 before it reads the body (`http.rs` 125).
async fn shard_status(config: &Config) -> u16 {
    let http = GridHttp::open(config).await.unwrap();
    let response = http
        .into_router()
        .oneshot(
            Request::post("/grid")
                .header("X-SecondLife-Shard", "fixture")
                .body(Body::from(register_body(70, 4352, 8704)))
                .unwrap(),
        )
        .await
        .unwrap();
    response.status().as_u16()
}

/// `Util.GetConfigVarFromSections` (`Util.cs` 2154–2175) walks the sections in
/// order and lets each present key overwrite the value found so far, keeping
/// the earlier one where a section is absent or carries no key;
/// `ServiceAuth.Create` (`ServiceAuth.cs` 43–47) reads `AllowllHTTPRequestIn`
/// that way. Every row below separates two readings the open alone cannot: a
/// `[Network]`-only read answers the section rows as refused, and the reverse
/// order answers both of the both-present rows the wrong way.
#[tokio::test]
async fn the_latter_section_overwrites_network_for_the_shard_key() {
    for (network, section, expected) in [
        (Some("true"), None, 200),
        (Some("false"), None, 403),
        (None, Some("true"), 200),
        (None, Some("false"), 403),
        (Some("true"), Some("false"), 403),
        (Some("false"), Some("true"), 200),
    ] {
        let mut config = null_open_config();
        if let Some(value) = network {
            config.set("Network", "AllowllHTTPRequestIn", value);
        }
        if let Some(value) = section {
            config.set("GridService", "AllowllHTTPRequestIn", value);
        }
        assert_eq!(
            shard_status(&config).await,
            expected,
            "Network={network:?} GridService={section:?}"
        );
    }
}

/// The same order for the string key `refuse_transport` reads: the pin's
/// `GetConfigVarFromSections<string>` overwrites with the latter section's
/// value (`ServiceAuth.cs` 49), so a `[GridService]` `None` cancels a
/// `[Network]` authenticator and the other way round refuses. The empty rows
/// pin the rule the probe settled: Nini stores `""` for a present empty key and
/// overwrites with it, but `ServiceAuth.cs` 51-63 switches with no default arm,
/// so the pin installs no authenticator for `""` as it does for `None` and an
/// empty value is that key's absent key here. The last row is the one place the
/// two part company observably, and it refuses for the recorded
/// unimplemented-`AuthType` reason and not for the empty-value one.
#[tokio::test]
async fn the_latter_section_overwrites_network_for_authtype() {
    for (network, section, refused) in [
        (Some("BasicHttpAuthentication"), None, true),
        (None, Some("BasicHttpAuthentication"), true),
        (Some("None"), None, false),
        (None, Some("None"), false),
        (Some("TrustedGridAuthentication"), None, false),
        (None, Some("TrustedGridAuthentication"), false),
        (Some("BasicHttpAuthentication"), Some("None"), false),
        (Some("None"), Some("BasicHttpAuthentication"), true),
        (Some(""), None, false),
        (None, Some(""), false),
        (Some(""), Some(""), false),
        (Some("TrustedGridAuthentication"), Some(""), false),
        (Some("BasicHttpAuthentication"), Some(""), true),
    ] {
        let mut config = null_open_config();
        if let Some(value) = network {
            config.set("Network", "AuthType", value);
        }
        if let Some(value) = section {
            config.set("GridService", "AuthType", value);
        }
        let error = GridHttp::open(&config).await.err().map(|e| e.to_string());
        assert_eq!(
            error.is_some(),
            refused,
            "Network={network:?} GridService={section:?} answered {error:?}"
        );
    }
}

/// The opened handler answers a registration and reads it back through the
/// full HTTP stack: the section's settings reach the service, and the Null
/// provider serves the pin's documents.
#[tokio::test]
async fn open_serves_the_null_provider_end_to_end() {
    let http = GridHttp::open(&null_open_config()).await.unwrap();
    let router = http.clone().into_router();
    let response = router
        .oneshot(
            Request::post("/grid")
                .body(Body::from(register_body(30, 4352, 8704)))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/xml");
    let body = to_bytes(response.into_body(), MAX_QUERY_BYTES)
        .await
        .unwrap();
    assert_eq!(body.as_ref(), SUCCESS_XML);

    let response = http
        .into_router()
        .oneshot(
            Request::post("/grid")
                .body(Body::from(format!(
                    "METHOD=get_region_by_uuid&REGIONID={}",
                    id(30)
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), MAX_QUERY_BYTES)
        .await
        .unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    assert!(text.contains(&format!("<uuid>{}</uuid>", id(30))), "{text}");
}
