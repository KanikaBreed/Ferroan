// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The MySQL regions cross-read, and the two checks that need no C#: the
//! column list against the shipped schema, and the lookup bound.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;

use ferroan_db::Pool;
use sqlx::MySqlPool;
use uuid::Uuid;

use super::RESERVED_FIELDS;
use super::mysql::{COLUMNS, STRUCTURAL};
use super::{
    MAX_RESULTS, MAX_ROW_BYTES, MySqlRegionData, RegionData, RegionStore, RegionStoreError,
};

const HANDLE: &str = "4398046513152";

#[allow(clippy::too_many_arguments)]
fn row(
    id: Uuid,
    name: &str,
    pos_x: i32,
    pos_y: i32,
    size_x: i32,
    size_y: i32,
    scope: Uuid,
    data: BTreeMap<String, Option<String>>,
) -> Arc<RegionData> {
    Arc::new(RegionData::new(
        id,
        scope,
        name.to_owned(),
        pos_x,
        pos_y,
        size_x,
        size_y,
        data,
    ))
}

fn fields(flags: &str) -> BTreeMap<String, Option<String>> {
    BTreeMap::from([
        ("regionHandle".to_owned(), Some(HANDLE.to_owned())),
        ("Token".to_owned(), Some("token".to_owned())),
        ("flags".to_owned(), Some(flags.to_owned())),
    ])
}

#[tokio::test]
async fn mysql_regions_plugins_cross_read() {
    if std::env::var_os("FERROAN_REGIONS_CROSS").is_none() {
        eprintln!(
            "FERROAN_REGIONS_CROSS is unset; run cargo xtask grid cross mysql for the Pin10 comparison"
        );
        return;
    }
    let dll = std::env::var_os("FERROAN_REGIONS_ORACLE").unwrap();
    // The plugin takes an ADO connection string, which ferroan-db's pool refuses
    // keys like `Pooling`, so the Rust side reads its own URL.
    let connection = std::env::var("FERROAN_MYSQL_URL")
        .expect("set FERROAN_MYSQL_URL for a disposable MySQL database");
    std::env::var("FERROAN_REGIONS_ADO_MYSQL")
        .expect("set FERROAN_REGIONS_ADO_MYSQL for the pinned plugin");
    let db = Pool::connect_sqlx_url(&connection).await.unwrap();
    let pool = db.mysql().unwrap();
    // A previous run leaves rows behind and the name searches would answer
    // twice on them. The schema stays: the plugin's constructor rebuilds
    // `regions` only when its GridStore version row is absent, so a table it
    // would not rebuild is cleared instead of dropped.
    if table_exists(pool, "regions").await {
        sqlx::query("DELETE FROM `regions`")
            .execute(pool)
            .await
            .unwrap();
    } else if table_exists(pool, "migrations").await {
        sqlx::query("DELETE FROM `migrations` WHERE `name` = 'GridStore'")
            .execute(pool)
            .await
            .unwrap();
    }
    cross_realm(&db, pool, &dll, false).await;
    cross_realm(&db, pool, &dll, true).await;
    db.close().await;
}

async fn cross_realm(db: &Pool, pool: &MySqlPool, dll: &std::ffi::OsStr, custom: bool) {
    let base = Uuid::new_v4().as_u128() & !0xfff;
    let id = |suffix: u128| Uuid::from_u128(base | suffix);
    let prefix = id(0).to_string();
    let mode = if custom { "alternate" } else { "default" };
    // A configured realm is a table name, so it carries no hyphens even though
    // the ids in it do.
    let realm = if custom {
        format!("RegionsB{}", prefix[..34].replace('-', ""))
    } else {
        "regions".to_owned()
    };
    if custom {
        // The plugin's migration creates only `regions`; a configured realm is
        // a copy of it, which is what a grid owner's `<tableName>` gives.
        sqlx::query(&format!("DROP TABLE IF EXISTS {realm}"))
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(&format!("CREATE TABLE {realm} LIKE regions"))
            .execute(pool)
            .await
            .unwrap();
    }
    let oracle = |phase: &str| {
        let output = Command::new("dotnet")
            .arg(dll)
            .args(["mysql", phase, &prefix[..34], &realm])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            // A failed Check names itself. Anything else is the plugin's own
            // failure, and its text is the only record of it.
            let named = stderr
                .lines()
                .find(|line| line.starts_with("Grid check failed:"))
                .map_or_else(|| phase.to_owned(), str::to_owned);
            panic!("Pin10 MySQL regions {named} while the plugin ran:\n{stderr}");
        }
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };

    // The C# constructor runs the GridStore migration and writes the rows.
    let printed = oracle("seed");
    println!("grid mysql {mode}: {printed}");
    db.require_stores(&["GridStore"]).await.unwrap();
    let store = MySqlRegionData::new(pool.clone(), &realm).unwrap();
    assert!(MySqlRegionData::new(pool.clone(), "not a realm").is_err());
    assert!(MySqlRegionData::new(pool.clone(), "regions; drop table x").is_err());

    let (alpha, beta, gamma, delta, epsilon, zeta, pct, underscore, wide) = (
        id(1),
        id(2),
        id(3),
        id(4),
        id(5),
        id(6),
        id(7),
        id(8),
        id(9),
    );
    let scope = id(12);

    // What the plugin wrote, read back through the Rust provider.
    let read = store.get_by_id(alpha, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(read.region_name(), "Alpha Region");
    assert_eq!(
        (read.pos_x(), read.pos_y(), read.size_x(), read.size_y()),
        (4200, 4200, 256, 256)
    );
    assert_eq!(read.scope_id(), Uuid::nil());
    assert_eq!(read.data()["regionHandle"].as_deref(), Some(HANDLE));
    assert_eq!(read.data()["serverPort"].as_deref(), Some("8002"));
    assert!(
        read.data()["regionRecvKey"].is_none(),
        "a NULL cell reads as null"
    );
    assert!(
        read.data()["originUUID"].is_none(),
        "an omitted cell reads as null"
    );
    assert_eq!(
        read.data().len(),
        33,
        "the field map holds the other columns"
    );

    let long = store.get_by_id(beta, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(long.region_name().chars().count(), 128);
    assert!(store.get_by_id(gamma, Uuid::nil()).await.unwrap().is_none());
    assert!(store.get_by_id(delta, Uuid::nil()).await.unwrap().is_none());
    assert!(
        store
            .get_by_id(epsilon, Uuid::nil())
            .await
            .unwrap()
            .is_some()
    );
    assert!(store.get_by_id(epsilon, scope).await.unwrap().is_some());
    assert!(store.get_by_id(alpha, scope).await.unwrap().is_none());
    assert!(store.get_by_id(zeta, Uuid::nil()).await.unwrap().is_none());

    // A name search answers an empty list where nothing matched, and the
    // pattern reaches the server as it is.
    assert_eq!(
        store
            .get_by_name("%pha Reg%", Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .iter()
            .map(|r| r.region_id())
            .collect::<Vec<_>>(),
        [alpha]
    );
    assert!(
        store
            .get_by_name("%nothing%", Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        names(&store, "Alpha_Region", Uuid::nil()).await,
        vec!["Alpha Region".to_owned(), "AlphaXRegion".to_owned()]
    );
    assert!(
        names(&store, r"Alpha\_Region", Uuid::nil())
            .await
            .is_empty()
    );
    assert_eq!(names(&store, r"50\%off", Uuid::nil()).await, ["50%off"]);
    assert_eq!(
        store
            .get_by_id(pct, Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_name(),
        "50%off"
    );
    assert_eq!(
        store
            .get_by_id(underscore, Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_name(),
        "AlphaXRegion"
    );
    assert_eq!(
        store
            .get_specific("ALPHA REGION", Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_id(),
        alpha
    );
    assert!(
        store
            .get_specific("Alpha Region", scope)
            .await
            .unwrap()
            .is_none()
    );

    // The position search is widened by MaximumRegionSize, which is what finds
    // a region whose locX is far below the point.
    assert_eq!(
        store
            .get_at(4250, 4250, Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_id(),
        alpha
    );
    assert_eq!(
        store
            .get_at(4250, 4250, scope)
            .await
            .unwrap()
            .unwrap()
            .region_id(),
        epsilon
    );
    assert_eq!(
        store
            .get_at(5100, 6100, Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_id(),
        wide
    );
    assert_eq!(
        store
            .get_range(5100, 6000, 5100, 6100, Uuid::nil())
            .await
            .unwrap()
            .iter()
            .map(|r| r.region_id())
            .collect::<Vec<_>>(),
        [wide]
    );

    // The five flag lists, and the scope rule that a zero scope reads every row.
    assert_eq!(
        ids(&store.get_default_regions(Uuid::nil()).await.unwrap()),
        [alpha, epsilon]
    );
    assert_eq!(
        ids(&store.get_default_regions(scope).await.unwrap()),
        [epsilon]
    );
    assert_eq!(
        ids(&store.get_online_regions(Uuid::nil()).await.unwrap()),
        [alpha]
    );
    assert_eq!(
        ids(&store.get_fallback_regions(Uuid::nil()).await.unwrap()),
        [beta]
    );
    assert_eq!(
        ids(&store.get_hyperlinks(Uuid::nil()).await.unwrap()),
        [wide]
    );
    assert_eq!(
        ids(&store
            .get_default_hypergrid_regions(Uuid::nil())
            .await
            .unwrap()),
        [epsilon]
    );

    let again = store
        .store(row(
            alpha,
            "Alpha Region",
            4200,
            4200,
            256,
            256,
            Uuid::nil(),
            read.data(),
        ))
        .await
        .unwrap();
    // MySqlConnector and sqlx both report found rows, so an update that changes
    // nothing still answers one row and Store stops there. The plugin checked
    // the same row the same way and got true.
    assert!(again, "re-store of an unchanged row answers true");
    assert!(!store.delete(gamma).await.unwrap());

    // Rust writes, and the plugin reads and checks.
    let mut rust_one = fields("4");
    rust_one.insert("Token".to_owned(), Some("token-rust-one".to_owned()));
    rust_one.insert("serverPort".to_owned(), Some("8004".to_owned()));
    assert!(
        store
            .store(row(
                id(10),
                "Rust One",
                7000,
                4200,
                256,
                256,
                Uuid::nil(),
                rust_one
            ))
            .await
            .unwrap()
    );
    assert!(
        store
            .store(row(
                id(11),
                &"R".repeat(200),
                7000,
                4600,
                256,
                256,
                Uuid::nil(),
                fields("0")
            ))
            .await
            .unwrap()
    );

    // A row Rust writes under a scope, and the same uuid written again under
    // another. The pinned update carries `and ScopeID = ?scopeID` when the
    // caller's scope is not zero (`MySQLRegionData.cs` 321–322), so the second
    // write matches nothing, falls through to an insert that collides with the
    // primary key on `uuid`, and Store answers false. A scope of zero reads no
    // clause at all, so it answers the row.
    let scoped = id(15);
    let other_scope = id(16);
    assert!(
        store
            .store(row(
                scoped,
                "Scoped Region",
                8000,
                5000,
                256,
                256,
                scope,
                fields("0")
            ))
            .await
            .unwrap()
    );
    assert!(
        !store
            .store(row(
                scoped,
                "Scoped Region",
                8000,
                5000,
                256,
                256,
                other_scope,
                fields("0")
            ))
            .await
            .unwrap(),
        "a re-store under another scope answers false"
    );
    // The by-UUID read carries the same clause when the scope it is asked for
    // is not zero (`MySQLRegionData.cs` 147, 150–151), so the row answers under
    // its own scope and under the zero one, which reads no clause, and under no
    // other. The plugin checks these same three answers on the same row in its
    // `read-rust` phase.
    assert!(store.get_by_id(scoped, scope).await.unwrap().is_some());
    assert!(
        store
            .get_by_id(scoped, Uuid::nil())
            .await
            .unwrap()
            .is_some(),
        "a zero scope reads no ScopeID clause"
    );
    assert!(
        store
            .get_by_id(scoped, other_scope)
            .await
            .unwrap()
            .is_none(),
        "another non-zero scope does not read the row"
    );

    // A row written behind the provider's back, with no position at all. Both
    // sides refuse it next: the pinned reader converts locX with
    // Convert.ToInt32 and DBNull throws.
    let bare = format!(
        "insert into `{realm}` (`uuid`, `regionHandle`, `regionName`, `Token`, `ScopeID`, `flags`) \
         values (?, 1, 'Bare Region', 'token', ?, 0)"
    );
    sqlx::query(&bare)
        .bind(id(13).to_string())
        .bind(Uuid::nil().to_string())
        .execute(pool)
        .await
        .unwrap();

    // Three more rows written behind the provider's back, whose `uuid` cell
    // is not a hyphenated id. The pinned `RunCommand` takes the cell through
    // `DBGuid.FromDB` (`MySQLRegionData.cs` 233): a string `UUID.TryParse`
    // rejects is the nil UUID and the row stays in the lists with that id.
    // The first cell is garbage and its flags bit puts it in the online list;
    // the second is a 32-hex compact id in upper case, which `UUID.TryParse`
    // also accepts, so it reads with its real id; the third is that compact id
    // behind a tab, which only ASCII spaces pad, so it reads as the nil UUID.
    // A parser that trimmed every kind of whitespace would answer the real id
    // here and nowhere else in the cross-read. All three sit far outside every
    // box the checks above search, so no position read can reach them.
    let bad_uuid = format!(
        "insert into `{realm}` (`uuid`, `regionHandle`, `regionName`, `Token`, `ScopeID`, `locX`, `locY`, `flags`) \
         values (?, 1, 'Broken Region', 'token', ?, 20000, 20000, 4)"
    );
    sqlx::query(&bad_uuid)
        .bind("not-a-uuid")
        .bind(Uuid::nil().to_string())
        .execute(pool)
        .await
        .unwrap();
    let compact_uuid = format!(
        "insert into `{realm}` (`uuid`, `regionHandle`, `regionName`, `Token`, `ScopeID`, `locX`, `locY`, `flags`) \
         values (?, 1, 'Compact Region', 'token', ?, 20000, 20000, 0)"
    );
    sqlx::query(&compact_uuid)
        .bind("6BA7B8109DAD11D180B400C04FD430C8")
        .bind(Uuid::nil().to_string())
        .execute(pool)
        .await
        .unwrap();
    let tabbed_uuid = format!(
        "insert into `{realm}` (`uuid`, `regionHandle`, `regionName`, `Token`, `ScopeID`, `locX`, `locY`, `flags`) \
         values (?, 1, 'Tabbed Region', 'token', ?, 20000, 20000, 0)"
    );
    sqlx::query(&tabbed_uuid)
        .bind("\t6BA7B8109DAD11D180B400C04FD430C8")
        .bind(Uuid::nil().to_string())
        .execute(pool)
        .await
        .unwrap();

    // One more row written behind the provider's back, whose `ScopeID` cell
    // is not a uuid. The column is `char(36)`, so MySqlConnector parses the
    // cell as a Guid and a malformed one throws `FormatException: Could not
    // parse CHAR(36) value as Guid` — measured against the 2.6.2 package the
    // pin resolves — and the pin refuses the whole lookup; the read-rust
    // plugin phase checks it. Ferroan reads the cell as a string and
    // `identifier` parses it, so it refuses the same way, asserted below: a
    // reader that defaulted a bad scope to the nil UUID the way the `uuid`
    // cell does would answer this row and nowhere else in the cross-read.
    // The flags bit stays off, so the online list is untouched, and the
    // position sits outside every box the checks search.
    let bad_scope = format!(
        "insert into `{realm}` (`uuid`, `regionHandle`, `regionName`, `Token`, `ScopeID`, `locX`, `locY`, `flags`) \
         values (?, 1, 'Bad Scope Region', 'token', ?, 20000, 20000, 0)"
    );
    sqlx::query(&bad_scope)
        .bind(id(17).to_string())
        .bind("not-a-scope")
        .execute(pool)
        .await
        .unwrap();

    // A caller's map that still carries the nine reserved keys. The pinned
    // Store removes them before it builds either statement (293–301), so the
    // insert does not name `uuid` twice and fail.
    let mut reserved = fields("0");
    for key in RESERVED_FIELDS {
        reserved.insert((*key).to_owned(), Some("stale".to_owned()));
    }
    let reserved_row = row(
        id(14),
        "Reserved",
        7400,
        4200,
        256,
        256,
        Uuid::nil(),
        reserved,
    );
    assert!(store.store(Arc::clone(&reserved_row)).await.unwrap());
    // The pinned Store removes the nine reserved keys from the caller's own map
    // before it builds either statement (293–301). Left in, `posX` is no column
    // at all and the insert would name `uuid` twice, so Store would answer
    // false and the assertion above would be the only thing to catch it.
    assert_eq!(
        reserved_row.fields().data.len(),
        3,
        "the caller's map lost the reserved keys"
    );
    oracle("read-rust");

    let reserved = store.get_by_id(id(14), Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(reserved.region_name(), "Reserved");
    assert_eq!(
        reserved.data().len(),
        33,
        "the row holds the other 33 columns"
    );
    assert!(
        matches!(
            store.get_by_id(id(13), Uuid::nil()).await,
            Err(RegionStoreError::Row)
        ),
        "a row with no position is not readable"
    );
    assert!(
        matches!(
            store.get_by_id(id(17), Uuid::nil()).await,
            Err(RegionStoreError::Row)
        ),
        "a malformed ScopeID cell is not readable"
    );

    // The bad-uuid rows the plugin answered above: the garbage cell reads as
    // the nil UUID and stays in the online list the flags bit selects, and
    // the compact upper-case cell reads with its real id. A reader that
    // refused either cell would fail the list here the way it refuses the
    // row with no position above.
    let online = store.get_online_regions(Uuid::nil()).await.unwrap();
    assert_eq!(
        online.len(),
        3,
        "the flag list holds the Rust row and the bad-uuid row"
    );
    let broken = online
        .iter()
        .find(|region| region.region_name() == "Broken Region")
        .expect("the bad-uuid row is in the online list");
    assert_eq!(
        broken.region_id(),
        Uuid::nil(),
        "a bad uuid reads as the nil UUID"
    );
    assert_eq!(
        (broken.pos_x(), broken.pos_y()),
        (20000, 20000),
        "the bad-uuid row's position still reads"
    );
    let by_name = store
        .get_specific("Broken Region", Uuid::nil())
        .await
        .unwrap()
        .expect("the name search answers the bad-uuid row");
    assert_eq!(by_name.region_id(), Uuid::nil());
    let compact = store
        .get_specific("Compact Region", Uuid::nil())
        .await
        .unwrap()
        .expect("the name search answers the compact row");
    assert_eq!(
        compact.region_id(),
        Uuid::parse_str("6ba7b810-9dad-11d1-80b4-00c04fd430c8").expect("a fixed test id"),
        "a compact upper-case uuid reads with its real id"
    );
    let tabbed = store
        .get_specific("Tabbed Region", Uuid::nil())
        .await
        .unwrap()
        .expect("the name search answers the tabbed row");
    assert_eq!(
        tabbed.region_id(),
        Uuid::nil(),
        "a tab does not pad a uuid, so the cell reads as the nil UUID"
    );

    // The plugin deleted the row Rust wrote second.
    assert!(
        store
            .get_by_id(id(11), Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_by_id(id(10), Uuid::nil())
            .await
            .unwrap()
            .is_some()
    );
    assert!(!store.delete(id(11)).await.unwrap());
    oracle("after-rust");

    if custom {
        sqlx::query(&format!("DROP TABLE {realm}"))
            .execute(pool)
            .await
            .unwrap();
    }
    println!("grid mysql {mode}: both directions match on `{realm}`");
}

async fn names(store: &MySqlRegionData, pattern: &str, scope: Uuid) -> Vec<String> {
    store
        .get_by_name(pattern, scope)
        .await
        .unwrap()
        .unwrap()
        .iter()
        .map(|r| r.region_name())
        .collect()
}

fn ids(rows: &[Arc<RegionData>]) -> Vec<Uuid> {
    rows.iter().map(|r| r.region_id()).collect()
}

/// The column list the reader casts must be the pinned schema, in order, and
/// the five structural columns must be exactly the ones `RunCommand` leaves out
/// of the field map.
#[test]
fn the_column_list_is_the_pinned_schema() {
    let schema = include_str!("../../../../fixtures/db/mysql/schema.sql");
    let start = schema
        .find("CREATE TABLE `regions` (")
        .expect("the shipped MySQL schema has a regions table");
    let end = schema[start..]
        .find("ENGINE=InnoDB")
        .map(|offset| start + offset)
        .expect("the regions table ends");
    let body = &schema[start..end];

    let mut declared: Vec<&str> = Vec::new();
    for line in body.lines().skip(1) {
        let line = line.trim();
        let Some(rest) = line.strip_prefix('`') else {
            continue;
        };
        let Some(name) = rest.split('`').next() else {
            continue;
        };
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            declared.push(name);
        }
    }
    assert_eq!(
        declared,
        COLUMNS.to_vec(),
        "the reader's columns are the schema's"
    );
    assert_eq!(declared.len(), 38);
    let mut structural: Vec<&str> = declared
        .iter()
        .copied()
        .filter(|name| STRUCTURAL.contains(name))
        .collect();
    structural.sort_unstable();
    let mut expected = STRUCTURAL.to_vec();
    expected.sort_unstable();
    assert_eq!(
        structural, expected,
        "the structural columns are read into the row"
    );
    assert_eq!(declared.len() - STRUCTURAL.len(), 33);
}

/// A lookup past the bound is refused, and the row that crossed it is not
/// returned. This needs no C#: the bound is Ferroan's. It writes a private copy
/// of the migrated schema, so it neither reads nor disturbs the cross-read's
/// table and the two run in either order.
#[tokio::test]
async fn mysql_regions_lookup_bound_refuses_the_extra_row() {
    let Ok(url) = std::env::var("FERROAN_MYSQL_URL") else {
        eprintln!("FERROAN_MYSQL_URL is unset; the regions lookup bound was not tested");
        return;
    };
    let db = Pool::connect_sqlx_url(&url).await.unwrap();
    let pool = db.mysql().unwrap();
    if !table_exists(pool, "regions").await {
        eprintln!("the database has no regions table; cargo xtask grid cross mysql builds one");
        db.close().await;
        return;
    }
    // A per-run realm name, as `cross_realm` derives its own: a fixed name
    // would drop and recreate whatever `RegionsBound` a shared database
    // already holds, and two concurrent runs would collide on it. The
    // trailing DROP is this run's cleanup; a name no other run can hold
    // needs no leading DROP.
    let realm = format!(
        "RegionsBound{}",
        Uuid::new_v4().to_string().replace('-', "")
    );
    sqlx::query(&format!("CREATE TABLE `{realm}` LIKE regions"))
        .execute(pool)
        .await
        .unwrap();
    let store = MySqlRegionData::new(pool.clone(), &realm).unwrap();

    let scope = Uuid::new_v4();
    let mut insert = sqlx::QueryBuilder::new(format!(
        "INSERT INTO `{realm}` \
         (uuid, regionHandle, regionName, Token, flags, ScopeID, locX, locY, sizeX, sizeY) "
    ));
    insert.push_values(0..=MAX_RESULTS, |mut values, index| {
        values
            .push_bind(Uuid::new_v4().to_string())
            .push_bind("1")
            .push_bind(format!("bound-{index}"))
            .push_bind("token")
            .push_bind("1")
            .push_bind(scope.to_string())
            .push_bind(4200u32)
            .push_bind(4200u32)
            .push_bind(256i32)
            .push_bind(256i32);
    });
    insert.build().execute(pool).await.unwrap();

    let err = store.get_by_name("bound-%", scope).await.unwrap_err();
    match err {
        RegionStoreError::Limit(limit) => {
            assert_eq!(limit.id, "regions.results");
            assert_eq!(limit.maximum, 1024); // docs/LIMITS.md
            assert_eq!(limit.observed, MAX_RESULTS + 1);
        }
        other => panic!("expected a limit refusal, got {other:?}"),
    }
    // The bound is on the lookup, not on the rows: a pattern that matches one
    // row still answers it.
    let one = store
        .get_specific("bound-1024", scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((one.pos_x(), one.pos_y()), (4200, 4200));

    let delete = sqlx::query(&format!("DELETE FROM `{realm}` WHERE ScopeID = ?"))
        .bind(scope.to_string())
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(delete.rows_affected() as usize, MAX_RESULTS + 1);

    // A name pattern is bounded on its own, before it reaches the server.
    match store
        .get_specific(&"w".repeat(MAX_ROW_BYTES + 1), scope)
        .await
    {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.row-bytes");
            assert_eq!(limit.maximum, 16 * 1024); // docs/LIMITS.md
            assert_eq!(limit.observed, MAX_ROW_BYTES + 1);
        }
        other => panic!("expected a limit refusal, got {other:?}"),
    }

    // The bound accepts its own cap from the other side: a name of exactly
    // MAX_ROW_BYTES passes the pre-query check and answers an empty list,
    // the table having just been cleared, so the refusal above pins one side
    // of the boundary and this the other.
    match store.get_specific(&"w".repeat(MAX_ROW_BYTES), scope).await {
        Ok(found) => assert!(found.is_none()),
        other => panic!("expected the cap-length name to be accepted, got {other:?}"),
    }

    // A row wider than the bound is refused on the way back, not only on the way
    // in. No column of the shipped schema can hold one, so the private copy
    // widens `Token` to a TEXT column, which the row-size limit does not count.
    sqlx::query(&format!(
        "ALTER TABLE `{realm}` MODIFY `Token` text NOT NULL"
    ))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(&format!(
        "INSERT INTO `{realm}` (uuid, regionHandle, regionName, Token, flags, ScopeID, locX, locY, sizeX, sizeY) \
         values (?, 1, 'Wide Region', ?, '1', ?, 4200, 4200, 256, 256)"
    ))
    .bind(Uuid::new_v4().to_string())
    .bind("w".repeat(MAX_ROW_BYTES + 1))
    .bind(scope.to_string())
    .execute(pool)
    .await
    .unwrap();
    match store.get_specific("Wide Region", scope).await {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.row-bytes");
            assert_eq!(limit.maximum, 16 * 1024); // docs/LIMITS.md
            assert!(limit.observed > MAX_ROW_BYTES);
        }
        other => panic!("expected a limit refusal, got {other:?}"),
    }

    sqlx::query(&format!("DROP TABLE IF EXISTS `{realm}`"))
        .execute(pool)
        .await
        .unwrap();
    db.close().await;
}

/// Whether one table is in the database the pool is connected to.
async fn table_exists(pool: &MySqlPool, name: &str) -> bool {
    sqlx::query(
        "SELECT 1 FROM information_schema.tables WHERE table_schema = DATABASE() \
         AND table_name = ? LIMIT 1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .unwrap()
    .is_some()
}
