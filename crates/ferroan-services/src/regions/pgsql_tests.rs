// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The PostgreSQL regions cross-read, and the checks that need no C#: the
//! column list against the shipped schema, the lookup bound, and the bind
//! coercions the pin's `CreateParameterValue` performs.

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::{Arc, Mutex};

use ferroan_db::Pool;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::RESERVED_FIELDS;
use super::pgsql::{Bind, COLUMNS, STRUCTURAL, dotnet_parse_i32, dotnet_parse_i64, field_bind};
use super::{
    MAX_RESULTS, MAX_ROW_BYTES, PgsqlRegionData, RegionData, RegionStore, RegionStoreError,
};

const HANDLE: &str = "4398046513152";
const NIL_UUID: &str = "00000000-0000-0000-0000-000000000000";
const COMPACT_UUID: &str = "6BA7B8109DAD11D180B400C04FD430C8";
const HYPHENATED_UUID: &str = "6ba7b810-9dad-11d1-80b4-00c04fd430c8";

/// The `regions` table's five `bigint` columns. The re-store used to have to
/// leave all five out, because a text cell for such a column met the pin's
/// `Varchar`-plus-`Int64` refusal (TB281); the store now binds the cell as
/// the `Int64` `CreateParameterValue` answers and writes it (D175), so no
/// column needs avoiding any more. The constant stays:
/// `the_pg_column_list_is_the_pinned_schema` holds this list to the shipped
/// schema, so a fixture that grows a sixth `bigint` column fails there.
const BIGINT_FIELDS: [&str; 5] = [
    "regionHandle",
    "eastOverrideHandle",
    "westOverrideHandle",
    "southOverrideHandle",
    "northOverrideHandle",
];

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

/// The field list the cross-read stores. No `regionHandle`: the handle gets
/// its own row further down — Rust writes it as text and the pinned plugin
/// reads the cell back — and the rows whose unwritten handle cell must read
/// as the empty string stay free of it. The pin itself refuses a store whose
/// string cell reaches a `bigint` column (TB281); Ferroan binds the cell as
/// the parsed `Int64` and writes it (D175).
fn fields(flags: &str) -> BTreeMap<String, Option<String>> {
    BTreeMap::from([
        ("Token".to_owned(), Some("token".to_owned())),
        ("flags".to_owned(), Some(flags.to_owned())),
        ("serverPort".to_owned(), Some("8002".to_owned())),
    ])
}

#[tokio::test]
async fn postgres_regions_plugins_cross_read() {
    if std::env::var_os("FERROAN_REGIONS_PG_CROSS").is_none() {
        eprintln!(
            "FERROAN_REGIONS_PG_CROSS is unset; run cargo xtask grid cross postgres for the Pin10 comparison"
        );
        return;
    }
    let dll = std::env::var_os("FERROAN_REGIONS_ORACLE").unwrap();
    // The plugin takes an ADO connection string, which ferroan-db's pool
    // refuses keys like `Pooling`, so the Rust side reads its own URL.
    let connection = std::env::var("FERROAN_POSTGRES_URL")
        .expect("set FERROAN_POSTGRES_URL for a disposable PostgreSQL database");
    std::env::var("FERROAN_REGIONS_ADO_POSTGRES")
        .expect("set FERROAN_REGIONS_ADO_POSTGRES for the pinned plugin");
    let db = Pool::connect_sqlx_url(&connection).await.unwrap();
    let pool = db.postgres().unwrap().clone();
    // A previous run leaves rows behind and the name searches would answer
    // twice on them. The schema stays: the plugin's constructor rebuilds
    // `regions` only when its GridStore version row is absent, so a table it
    // would not rebuild is cleared instead of dropped.
    //
    // TRUNCATE, not DELETE, as the estate run does: the position search and
    // the five flag lists carry no `order by`, so PostgreSQL answers them in
    // heap order, and a DELETE leaves dead rows behind whose pruning lets a
    // later insert take an earlier slot. Measured on PostgreSQL 16.16 on a
    // database the run had been repeated on: the row the zero-scope position
    // check names answered at tuple 52 while a row stored after it answered
    // at tuple 1, so the server put the scoped row first and the check failed.
    if table_exists(&pool, "regions").await {
        sqlx::query("TRUNCATE regions")
            .execute(&pool)
            .await
            .unwrap();
    } else if table_exists(&pool, "migrations").await {
        sqlx::query("DELETE FROM migrations WHERE name = 'GridStore'")
            .execute(&pool)
            .await
            .unwrap();
    }
    cross_realm(&db, &pool, &dll, false).await;
    cross_realm(&db, &pool, &dll, true).await;
    db.close().await;
}

async fn cross_realm(db: &Pool, pool: &PgPool, dll: &std::ffi::OsStr, custom: bool) {
    let base = Uuid::new_v4().as_u128() & !0xfff;
    let id = |suffix: u128| Uuid::from_u128(base | suffix);
    let prefix = id(0).to_string();
    let mode = if custom { "alternate" } else { "default" };
    // A configured realm is a table name, and the pin's statements do not
    // quote it, so PostgreSQL folds an identifier to lower case: the copy is
    // named in lower case, where the MySQL cross-read's mixed case works
    // because MySqlConnector's backticks preserve it.
    let realm = if custom {
        format!("regionsb{}", prefix[..34].replace('-', ""))
    } else {
        "regions".to_owned()
    };
    if custom {
        // The plugin's migration creates only `regions`; a configured realm is
        // a copy of it, which is what a grid owner's `<tableName>` gives.
        // INCLUDING ALL brings the primary key across, which the re-store
        // under another scope below collides with.
        sqlx::query(&format!("DROP TABLE IF EXISTS {realm}"))
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(&format!(
            "CREATE TABLE {realm} (LIKE regions INCLUDING ALL)"
        ))
        .execute(pool)
        .await
        .unwrap();
    }
    let oracle = |phase: &str| {
        let output = Command::new("dotnet")
            .arg(dll)
            .args(["postgres", phase, &prefix[..34], &realm])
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
            panic!("Pin10 PostgreSQL regions {named} while the plugin ran:\n{stderr}");
        }
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };

    // The C# constructor runs the GridStore migration and writes the rows.
    let printed = oracle("seed");
    println!("grid postgres {mode}: {printed}");
    db.require_stores(&["GridStore"]).await.unwrap();
    let store = PgsqlRegionData::new(pool.clone(), &realm).await.unwrap();
    assert!(
        PgsqlRegionData::new(pool.clone(), "not a realm")
            .await
            .is_err()
    );
    assert!(
        PgsqlRegionData::new(pool.clone(), "regions; drop table x")
            .await
            .is_err()
    );

    let (alpha, beta, gamma, delta, epsilon, zeta, _pct, _underscore, wide) = (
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
    let handle = id(19);

    // What the plugin wrote, read back through the Rust provider.
    let read = store.get_by_id(alpha, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(read.region_name(), "Alpha Region");
    assert_eq!(
        (read.pos_x(), read.pos_y(), read.size_x(), read.size_y()),
        (4200, 4200, 256, 256)
    );
    assert_eq!(read.scope_id(), Uuid::nil());
    assert_eq!(read.data()["Token"].as_deref(), Some("token"));
    assert_eq!(read.data()["serverPort"].as_deref(), Some("8002"));
    assert_eq!(read.data()["serverIP"].as_deref(), Some("10.0.0.1"));
    assert_eq!(read.data()["access"].as_deref(), Some("3"));
    assert_eq!(read.data()["flags"].as_deref(), Some("5"));
    assert_eq!(
        read.data()["regionRecvKey"].as_deref(),
        Some(""),
        "a NULL cell reads as the empty string"
    );
    assert_eq!(
        read.data()["regionHandle"].as_deref(),
        Some(""),
        "the handle cell that was never written reads as empty"
    );
    assert_eq!(
        read.data()["originUUID"].as_deref(),
        Some(NIL_UUID),
        "a uuid column default reads as the nil id"
    );
    assert_eq!(
        read.data().len(),
        33,
        "the field map holds the other 33 columns"
    );

    // The handle row the plugin wrote through the boxed-ulong shape.
    let handle_row = store.get_by_id(handle, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        handle_row.data()["regionHandle"].as_deref(),
        Some(HANDLE),
        "the boxed-ulong handle the plugin wrote reads back as text"
    );

    // beta's 128-character name is stored whole, and gamma and the over-long
    // rows were never written: the pin cuts no name, and the insert that
    // cannot hold one is swallowed (TB282).
    let long = store.get_by_id(beta, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(long.region_name(), "B".repeat(128));
    assert!(store.get_by_id(gamma, Uuid::nil()).await.unwrap().is_none());
    // delta stored with the column defaults where MySQL v11 has NOT NULL
    // without one.
    let delta = store.get_by_id(delta, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(delta.data()["Token"].as_deref(), Some("0"));
    assert_eq!(delta.data()["flags"].as_deref(), Some("0"));
    assert_eq!(delta.data()["regionHandle"].as_deref(), Some(""));
    // epsilon's scope reads, alpha's does not.
    assert!(
        store
            .get_by_id(epsilon, Uuid::nil())
            .await
            .unwrap()
            .is_some()
    );
    assert!(store.get_by_id(epsilon, scope).await.unwrap().is_some());
    assert!(store.get_by_id(alpha, scope).await.unwrap().is_none());
    // zeta was deleted.
    assert!(store.get_by_id(zeta, Uuid::nil()).await.unwrap().is_none());

    // A name search answers an empty list where nothing matched, and the
    // pattern reaches the server as it is: `lower()` on both sides, no
    // `ESCAPE` clause, and the server's own default backslash escape.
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
        ids(&store
            .get_range(5100, 6000, 5100, 6100, Uuid::nil())
            .await
            .unwrap()),
        [wide]
    );

    // The five flag lists, and the scope rule that a zero scope reads every
    // row. The lists carry no `order by`, so the order is the server's heap
    // order, which the `TRUNCATE` above makes the insertion order: one fixed
    // sequence starting from an empty heap. Measured — three runs in a row on
    // one database, each green, each leaving the two rows the position search
    // above compares at the same tuples.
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

    // A re-store of the row as read: the map now holds every cell as text,
    // including the five `bigint` ones. The pin refuses this store — the
    // cells read back as strings and their parameters pair `Int64` with
    // `Varchar` (TB281) — and answers true with the row unchanged. Ferroan
    // binds each `bigint` cell as the `Int64` `CreateParameterValue` answers
    // and writes it (D175): the empty handle cell binds as the zero the
    // parse answers, so the row comes back holding it. That is the
    // read-modify-write departure the D entry records — a
    // `DeregisterRegion`-shaped store clears the online flag here.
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
    assert!(
        again,
        "a re-store holding the read-back bigint cells answers true"
    );
    let rebound = store.get_by_id(alpha, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        rebound.data()["regionHandle"].as_deref(),
        Some("0"),
        "the empty handle cell re-stored through Rust bound as the zero the parse answers (D175)"
    );
    assert_eq!(
        (rebound.pos_x(), rebound.pos_y()),
        (4200, 4200),
        "the re-store kept the position"
    );

    // The update path: the row as read re-stores through the update, which
    // matches the row and answers true. The `bigint` cells ride along and
    // re-bind to the same zero. The update never sets `regionName`, so the
    // row keeps the name it was inserted with (TB270's shape here).
    assert!(
        store
            .store(row(
                alpha,
                "Alpha Renamed",
                4200,
                4200,
                256,
                256,
                Uuid::nil(),
                read.data()
            ))
            .await
            .unwrap(),
        "the re-store answers true"
    );
    assert_eq!(
        store
            .get_by_id(alpha, Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .region_name(),
        "Alpha Region",
        "the update never sets regionName"
    );

    // The same update with a position and a decoy cell the SET list must
    // rewrite. The answer alone cannot tell a written update from a refused
    // one: `store` answers true when the update matches a row, and also when
    // its statement fails and the catch swallows it (TB282), and an update
    // that matches nothing falls through to an insert the primary key on
    // `uuid` refuses, which the same catch swallows. So the cells read back
    // new, and the row is put back for the checks that follow.
    let mut moved = read.data();
    moved.insert("serverPort".to_owned(), Some("8005".to_owned()));
    assert!(
        store
            .store(row(
                alpha,
                "Alpha Region",
                4300,
                4300,
                300,
                300,
                Uuid::nil(),
                moved
            ))
            .await
            .unwrap(),
        "a re-store that changes the row answers true"
    );
    let rewritten = store.get_by_id(alpha, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        (
            rewritten.pos_x(),
            rewritten.pos_y(),
            rewritten.size_x(),
            rewritten.size_y()
        ),
        (4300, 4300, 300, 300),
        "the update rewrote the position and the size"
    );
    assert_eq!(
        rewritten.data()["serverPort"].as_deref(),
        Some("8005"),
        "the update rewrote the decoy cell"
    );
    assert_eq!(
        rewritten.data()["regionHandle"].as_deref(),
        Some("0"),
        "the update re-bound the handle cell to the zero it already held (D175)"
    );
    let put_back = read.data();
    assert!(
        store
            .store(row(
                alpha,
                "Alpha Region",
                4200,
                4200,
                256,
                256,
                Uuid::nil(),
                put_back
            ))
            .await
            .unwrap()
    );
    let restored = store.get_by_id(alpha, Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        (
            restored.pos_x(),
            restored.pos_y(),
            restored.size_x(),
            restored.size_y()
        ),
        (4200, 4200, 256, 256),
        "the row is put back"
    );
    assert_eq!(
        restored.data()["serverPort"].as_deref(),
        Some("8002"),
        "and the decoy cell with it"
    );

    assert!(
        !store.delete(gamma).await.unwrap(),
        "deleting the row that was never written answers false"
    );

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
                &"R".repeat(128),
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
    // A 129-character name: the insert fails against the varchar(128) column,
    // the store swallows it and answers true, and nothing is written (TB282).
    assert!(
        store
            .store(row(
                id(20),
                &"R".repeat(129),
                7000,
                5000,
                256,
                256,
                Uuid::nil(),
                fields("0")
            ))
            .await
            .unwrap(),
        "the over-long name still answers true"
    );
    assert!(
        store
            .get_by_id(id(20), Uuid::nil())
            .await
            .unwrap()
            .is_none(),
        "and the over-long row was not written"
    );

    // A row Rust writes under a scope, and the same uuid stored again under
    // another. The update carries `and "ScopeID" = $scopeID` only when the
    // row's scope is not zero, so the second write matches nothing, the
    // insert collides with the primary key on `uuid`, and the store swallows
    // the error and answers true — the row keeps its scope. MySQL's Store
    // answers false here (TB282 is this shape's family).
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
        store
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
        "a re-store under another scope answers true"
    );
    let scoped_row = store.get_by_id(scoped, scope).await.unwrap().unwrap();
    assert_eq!(scoped_row.region_name(), "Scoped Region");
    assert_eq!(scoped_row.scope_id(), scope);
    assert!(
        store
            .get_by_id(scoped, other_scope)
            .await
            .unwrap()
            .is_none(),
        "another non-zero scope does not read the row"
    );
    assert!(
        store
            .get_by_id(scoped, Uuid::nil())
            .await
            .unwrap()
            .is_some(),
        "a zero scope reads no ScopeID clause"
    );

    // A caller's map that still carries the nine reserved keys. The pinned
    // Store removes them before it builds either statement, so the row holds
    // the other 33 columns and the caller's map lost them.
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
    assert_eq!(
        reserved_row.fields().data.len(),
        3,
        "the caller's map lost the reserved keys"
    );

    // Rust's coercion row: the same folds the pin's `CreateParameterValue`
    // performs on its own stores, so the plugin reads the same cells back.
    let mut coerce = fields("0");
    coerce.insert("serverPort".to_owned(), Some("not-a-number".to_owned()));
    coerce.insert("access".to_owned(), Some(" +7 ".to_owned()));
    coerce.insert("regionMapTexture".to_owned(), Some(COMPACT_UUID.to_owned()));
    coerce.insert("parcelMapTexture".to_owned(), Some("not-a-uuid".to_owned()));
    coerce.insert(
        "viewerLocalAddress".to_owned(),
        Some("  padded rust  ".to_owned()),
    );
    assert!(
        store
            .store(row(
                id(22),
                "Coerce Rust Region",
                9800,
                4200,
                256,
                256,
                Uuid::nil(),
                coerce
            ))
            .await
            .unwrap()
    );

    // The Rust-writes, C#-reads handle row: a fresh row whose map holds the
    // `bigint` handle column as text. The pin's own store refuses this
    // shape — the plugin's seed check holds the same string cell and answers
    // true with nothing written (TB281) — while Ferroan binds the cell as
    // the `Int64` `CreateParameterValue` answers, `long.TryParse` of the
    // text, and writes the row (D175). This is what registration does
    // through the store: `RegionInfo2RegionData` (755) sets `regionHandle`
    // from `Utils.UIntsToLong`, a boxed `ulong` on the pin and text here, so
    // the pinned plugin reads the written handle back in the `read-rust`
    // phase, where it equals the one the plugin wrote through the
    // boxed-`ulong` shape — the two writes are the same bytes in the column.
    let mut with_handle = fields("0");
    with_handle.insert("regionHandle".to_owned(), Some(HANDLE.to_owned()));
    assert!(
        store
            .store(row(
                id(25),
                "Handle Rust Region",
                9600,
                4200,
                256,
                256,
                Uuid::nil(),
                with_handle,
            ))
            .await
            .unwrap(),
        "the store of a row holding the handle as text answers true"
    );
    let handle_rust = store.get_by_id(id(25), Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        handle_rust.data()["regionHandle"].as_deref(),
        Some(HANDLE),
        "the handle Rust wrote reads back as the text it was stored as"
    );

    // A field name that is not one identifier: the pin interpolates it into
    // the statement, the statement fails, the catch swallows it, and Store
    // answers true with nothing written. Ferroan refuses to build the
    // statement and answers the same.
    let mut evil = fields("0");
    evil.insert("evil name".to_owned(), Some("x".to_owned()));
    assert!(
        store
            .store(row(
                id(24),
                "Evil Region",
                9950,
                4200,
                256,
                256,
                Uuid::nil(),
                evil
            ))
            .await
            .unwrap(),
        "a field name that is not an identifier still answers true"
    );
    assert!(
        store
            .get_by_id(id(24), Uuid::nil())
            .await
            .unwrap()
            .is_none(),
        "and the evil-named row was not written"
    );

    // Two rows written behind the provider's back. The first has no position
    // at all: `Convert.ToInt32` of `DBNull` throws on the pin (TB271) and
    // `decode` answers `RegionStoreError::Row` here. The second has a NULL
    // `ScopeID` cell: the uuid column reads `DBNull`, whose text is empty,
    // and `UUID.TryParse` answers the nil UUID — the row is readable, under
    // the zero scope and no other.
    let bare = format!(
        "insert into {realm} (uuid, \"regionHandle\", \"regionName\", \"Token\", \"ScopeID\", flags) \
         values ($1, 1, 'Bare Region', 'token', $2, 0)"
    );
    sqlx::query(&bare)
        .bind(id(13))
        .bind(Uuid::nil())
        .execute(pool)
        .await
        .unwrap();
    let null_scope_sql = format!(
        "insert into {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", \"locX\", \"locY\", \"sizeX\", \"sizeY\", flags) \
         values ($1, 'Null Scope Region', 'token', NULL, 20000, 20000, 256, 256, 0)"
    );
    sqlx::query(&null_scope_sql)
        .bind(id(18))
        .execute(pool)
        .await
        .unwrap();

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
    let null_scope = store
        .get_by_id(id(18), Uuid::nil())
        .await
        .unwrap()
        .expect("the NULL-scope row reads");
    assert_eq!(null_scope.scope_id(), Uuid::nil());
    assert!(store.get_by_id(id(18), scope).await.unwrap().is_none());
    assert!(
        store
            .get_by_id(id(18), other_scope)
            .await
            .unwrap()
            .is_none()
    );

    // The coercion row the plugin read above, from this side too.
    let coerce = store.get_by_id(id(22), Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(coerce.data()["serverPort"].as_deref(), Some("0"));
    assert_eq!(coerce.data()["access"].as_deref(), Some("7"));
    assert_eq!(
        coerce.data()["regionMapTexture"].as_deref(),
        Some(HYPHENATED_UUID)
    );
    assert_eq!(coerce.data()["parcelMapTexture"].as_deref(), Some(NIL_UUID));
    assert_eq!(
        coerce.data()["viewerLocalAddress"].as_deref(),
        Some("  padded rust  ")
    );

    // The online list now holds the Rust row too, in heap order.
    let online = store.get_online_regions(Uuid::nil()).await.unwrap();
    assert_eq!(ids(&online), [alpha, id(10)]);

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
    println!("grid postgres {mode}: both directions match on `{realm}`");
}

/// The column list the reader casts must be the pinned schema, in order, and
/// the five structural columns must be exactly the ones `RunCommand` leaves
/// out of the field map. Every column's type must be one of the four the port
/// binds, so a fixture that grows another type fails here before the
/// cross-read meets it.
#[test]
fn the_pg_column_list_is_the_pinned_schema() {
    let schema = include_str!("../../../../fixtures/db/postgres/schema.sql");
    let start = schema
        .find("CREATE TABLE public.regions (")
        .expect("the shipped PostgreSQL schema has a regions table");
    let end = schema[start..]
        .find("\n);")
        .map(|offset| start + offset)
        .expect("the regions table ends");
    let body = &schema[start..end];

    let mut declared: Vec<(&str, String)> = Vec::new();
    for line in body.lines().skip(1) {
        let line = line.trim().trim_end_matches(',').trim();
        let (name, data_type) = if let Some(rest) = line.strip_prefix('"') {
            let Some((name, remainder)) = rest.split_once('"') else {
                continue;
            };
            (name, remainder.trim().to_owned())
        } else {
            // `uuid uuid NOT NULL,` and `owner_uuid uuid DEFAULT ...` — the
            // two columns the dump spells without quotes.
            let Some((name, remainder)) = line.split_once(' ') else {
                continue;
            };
            (name, remainder.trim().to_owned())
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        declared.push((name, data_type));
    }

    let names: Vec<&str> = declared.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names,
        COLUMNS.to_vec(),
        "the reader's columns are the schema's"
    );
    assert_eq!(declared.len(), 38);
    for (name, data_type) in &declared {
        assert!(
            data_type.starts_with("uuid")
                || data_type.starts_with("bigint")
                || data_type.starts_with("integer")
                || data_type.starts_with("character varying"),
            "the schema holds only the types the port binds, {name} is {data_type:?}"
        );
    }
    let mut structural: Vec<&str> = names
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
    let mut bigints: Vec<&str> = declared
        .iter()
        .filter(|(_, data_type)| data_type.starts_with("bigint"))
        .map(|(name, _)| *name)
        .collect();
    bigints.sort_unstable();
    let mut expected_bigints = BIGINT_FIELDS.to_vec();
    expected_bigints.sort_unstable();
    assert_eq!(
        bigints, expected_bigints,
        "the five bigint columns the bind covers are the schema's"
    );
    assert_eq!(declared.len() - STRUCTURAL.len(), 33);
}

/// A lookup past the bound is refused, and the row that crossed it is not
/// returned. This needs no C#: the bound is Ferroan's. It writes a private copy
/// of the migrated schema, so it neither reads nor disturbs the cross-read's
/// table and the two run in either order.
#[tokio::test]
async fn postgres_regions_lookup_bound_refuses_the_extra_row() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; the regions lookup bound was not tested");
        return;
    };
    let db = Pool::connect_sqlx_url(&url).await.unwrap();
    let pool = db.postgres().unwrap().clone();
    if !table_exists(&pool, "regions").await {
        eprintln!("the database has no regions table; cargo xtask grid cross postgres builds one");
        db.close().await;
        return;
    }
    // A per-run realm name, as `cross_realm` derives its own: a fixed name
    // would drop and recreate whatever `regionsbound` a shared database
    // already holds, and two concurrent runs would collide on it. The
    // trailing DROP is this run's cleanup; a name no other run can hold
    // needs no leading DROP.
    let realm = format!("regionsbound{}", Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE TABLE {realm} (LIKE regions INCLUDING ALL)"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let store = PgsqlRegionData::new(pool.clone(), &realm).await.unwrap();

    let scope = Uuid::new_v4();
    let mut insert = sqlx::QueryBuilder::new(format!(
        "INSERT INTO {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", \"locX\", \
         \"locY\", \"sizeX\", \"sizeY\", flags) "
    ));
    insert.push_values(0..=MAX_RESULTS, |mut values, index| {
        values
            .push_bind(Uuid::new_v4())
            .push_bind(format!("bound-{index}"))
            .push_bind("token")
            .push_bind(scope)
            .push_bind(4200i32)
            .push_bind(4200i32)
            .push_bind(256i32)
            .push_bind(256i32)
            .push_bind(1i32);
    });
    insert.build().execute(&pool).await.unwrap();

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
    // the table having just been cleared of that name, so the refusal above
    // pins one side of the boundary and this the other.
    match store.get_specific(&"w".repeat(MAX_ROW_BYTES), scope).await {
        Ok(found) => assert!(found.is_none()),
        other => panic!("expected the cap-length name to be accepted, got {other:?}"),
    }

    // A row wider than the bound is refused on the way back, not only on the
    // way in. No column of the shipped schema can hold one, so the private
    // copy widens `Token` to a text column, which the row-size limit does not
    // count against the schema.
    sqlx::query(&format!(
        "ALTER TABLE {realm} ALTER COLUMN \"Token\" TYPE text"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(&format!(
        "INSERT INTO {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", \"locX\", \
         \"locY\", \"sizeX\", \"sizeY\", flags) \
         values ($1, 'Wide Region', $2, $3, 4200, 4200, 256, 256, 1)"
    ))
    .bind(Uuid::new_v4())
    .bind("w".repeat(MAX_ROW_BYTES + 1))
    .bind(scope)
    .execute(&pool)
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

    // The bound is the first thing a row meets. This one is past the byte
    // bound and has no position, which `decode` refuses as a malformed row;
    // the row above is well-formed and reaches the bound only after its
    // cells are read. The bound's refusal answering here is what says the
    // measured column is read before any cell is copied.
    sqlx::query(&format!(
        "INSERT INTO {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", flags) \
         values ($1, 'Bound Before Cells', $2, $3, 1)"
    ))
    .bind(Uuid::new_v4())
    .bind("w".repeat(MAX_ROW_BYTES + 1))
    .bind(scope)
    .execute(&pool)
    .await
    .unwrap();
    match store.get_specific("Bound Before Cells", scope).await {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.row-bytes");
            assert!(limit.observed > MAX_ROW_BYTES);
        }
        other => panic!("expected the bound before the cells were read, got {other:?}"),
    }

    // The measure and the aggregate budget are the same number, term for term:
    // the name, the constant 72, both ids as the nil UUID spells, the 33 field
    // keys and the values the rows carry. The first row sits exactly on the cap
    // and is read; the second is a byte wider and is refused at exactly
    // cap + 1. The first also pins the two position columns out of the
    // measure, because a measure that charged them would refuse a row the
    // budget allows, and the second's NULL `ScopeID` pins the nil UUID's
    // floor, because the measure would otherwise under-report it by 36 and
    // read a row the budget refuses.
    const NAME: &str = "Boundary One";
    const NAME_OVER: &str = "Boundary Two";
    assert_eq!(
        NAME.len(),
        NAME_OVER.len(),
        "the two rows carry the same name length"
    );
    let keys: usize = COLUMNS
        .iter()
        .filter(|name| !STRUCTURAL.contains(name))
        .map(|name| name.len())
        .sum();
    // The nil UUID is 36 characters, and the rows carry sizeX, sizeY and flags
    // as 256, 256 and 1; the other 29 columns are NULL and read as the empty
    // string, and Token's own width is what the two rows vary. Five columns
    // are left to the schema's defaults and are part of the total:
    // `owner_uuid`, `originUUID` and `PrincipalID` spell the nil UUID, and
    // `access` and `last_seen` are 0.
    let fixed: usize = NAME.len() + 72 + 36 + 36 + keys + 3 + 3 + 1 + 36 + 36 + 1 + 1 + 36;
    assert!(
        MAX_ROW_BYTES > fixed,
        "the boundary rows have room for a Token"
    );
    let token = MAX_ROW_BYTES - fixed;
    sqlx::query(&format!(
        "INSERT INTO {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", \"locX\", \
         \"locY\", \"sizeX\", \"sizeY\", flags) \
         values ($1, $2, $3, $4, 2147483647, 2147483647, 256, 256, 1)"
    ))
    .bind(Uuid::new_v4())
    .bind(NAME)
    .bind("w".repeat(token))
    .bind(scope)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(&format!(
        "INSERT INTO {realm} (uuid, \"regionName\", \"Token\", \"ScopeID\", \"locX\", \
         \"locY\", \"sizeX\", \"sizeY\", flags) \
         values ($1, $2, $3, NULL, 2147483647, 2147483647, 256, 256, 1)"
    ))
    .bind(Uuid::new_v4())
    .bind(NAME_OVER)
    .bind("w".repeat(token + 1))
    .execute(&pool)
    .await
    .unwrap();
    match store.get_specific(NAME, scope).await {
        Ok(found) => assert!(found.is_some(), "the row sitting on the cap is read"),
        other => panic!("expected the cap-length row to be read, got {other:?}"),
    }
    match store.get_specific(NAME_OVER, Uuid::nil()).await {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.row-bytes");
            assert_eq!(limit.observed, MAX_ROW_BYTES + 1);
        }
        other => panic!("expected the byte-wider row to be refused, got {other:?}"),
    }

    sqlx::query(&format!("DROP TABLE IF EXISTS {realm}"))
        .execute(&pool)
        .await
        .unwrap();
    db.close().await;
}

/// A caller's map that reduces to nothing once `Store` removes the reserved
/// keys. The pinned `Store` joins the field names into the column list and the
/// value list with the separators inside each fragment (`PGSQLRegionData.cs`
/// 344–346), so an empty list leaves a zero-length delimited identifier in the
/// column list and a trailing comma and colon in the value list: PostgreSQL
/// refuses the statement, the inner catch swallows it, and `Store` answers true
/// with the row absent (TB282 — PostgreSQL's counterpart of MySQL's false,
/// TB269). The plugin's seed phase checks the same shape from the other side;
/// this pins it on the code under test, where an insert built as valid SQL —
/// which writes the row and still answers true from its own row count — goes
/// red. It needs no C#: it writes a private copy of the migrated schema, so it
/// neither reads nor disturbs the cross-read's table.
#[tokio::test]
async fn postgres_regions_store_of_an_empty_field_list_writes_nothing() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; the empty field list was not tested");
        return;
    };
    let db = Pool::connect_sqlx_url(&url).await.unwrap();
    let pool = db.postgres().unwrap().clone();
    if !table_exists(&pool, "regions").await {
        eprintln!("the database has no regions table; cargo xtask grid cross postgres builds one");
        db.close().await;
        return;
    }
    // A per-run realm name, as the lookup bound derives its own, so a shared
    // database and two concurrent runs cannot collide on it.
    let realm = format!("regionsempty{}", Uuid::new_v4().simple());
    sqlx::query(&format!(
        "CREATE TABLE {realm} (LIKE regions INCLUDING ALL)"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let store = PgsqlRegionData::new(pool.clone(), &realm).await.unwrap();

    // The nine reserved keys and nothing else: `remove_reserved_fields` leaves
    // an empty map, so the update carries no field columns, matches nothing,
    // and falls through to the insert whose column list is empty.
    let mut only_reserved = BTreeMap::new();
    for key in RESERVED_FIELDS {
        only_reserved.insert((*key).to_owned(), Some("stale".to_owned()));
    }
    let id = Uuid::new_v4();
    let warnings = Arc::new(Mutex::new(Vec::new()));
    let capture = tracing::subscriber::set_default(WarnStore(Arc::clone(&warnings)));
    let answered = store
        .store(row(
            id,
            "Empty Fields Region",
            7000,
            4200,
            256,
            256,
            Uuid::nil(),
            only_reserved,
        ))
        .await
        .unwrap();
    drop(capture);

    assert!(
        answered,
        "the refused insert still answers true, as the pin's catch does"
    );
    assert!(
        store.get_by_id(id, Uuid::nil()).await.unwrap().is_none(),
        "and the row was not written"
    );
    // The refusal came from the server refusing the statement the pin also
    // sends, not from a store that never built one: the insert's catch logged
    // it. An insert built as valid SQL writes the row and logs nothing.
    let insert_failures = warnings
        .lock()
        .unwrap()
        .iter()
        .filter(|message| message.contains("insert failed"))
        .count();
    assert_eq!(
        insert_failures, 1,
        "exactly one insert-failure warning fired"
    );

    sqlx::query(&format!("DROP TABLE IF EXISTS {realm}"))
        .execute(&pool)
        .await
        .unwrap();
    db.close().await;
}

/// The bind coercions the pin's `CreateParameterValue` performs: an integer
/// cell is `int.TryParse` of its text — whitespace and a leading sign allowed,
/// zero on any failure — a `bigint` cell is `long.TryParse` of its text, zero
/// on any failure (TB281's fix, D175), and a uuid cell is `UUID.TryParse` —
/// hyphenated or 32 hex characters, ASCII spaces padded, the nil UUID on any
/// failure. Both integer branches take every spelling and every expected value
/// from
/// [fixtures/friends/dotnet-parse.json](../../../../fixtures/friends/dotnet-parse.json),
/// which `cargo xtask friends parse-generate` writes by asking the pin's own
/// ladder and `parse-verify` re-derives, so neither holds a transcribed
/// number; the uuid, text and unknown-type rows are the coercion matrix this
/// item measured on .NET 10.0.114 with Npgsql 10.0.4. A text cell is the value
/// itself, a cell the map holds nothing for is the empty string, and a type
/// outside the version 10 schema binds as text, as both of the pin's ladders
/// fall back to `Varchar`.
#[test]
fn the_pg_field_binds_fold_where_the_pins_create_parameter_folds() {
    // The integer fold: the pin's ladder answers `int.TryParse` of the cell's
    // text and zero on any failure, for the eleven `integer` columns the
    // version 10 `regions` table carries. Every spelling, every expected value
    // and the branch the answer came from are read from the `integer_cases`
    // block of the recording `cargo xtask friends parse-generate` writes by
    // calling the pin's own `PGSQLManager.CreateParameterValue`, so this test
    // holds no transcribed number. The twenty spellings and answers are the
    // ones this test carried by hand before the recording covered them, in the
    // same order; the comparison that established it is recorded in
    // [docs/found/Q29b.md](../../../../docs/found/Q29b.md).
    //
    // The values sit inside the `Int32` range on purpose. Past it the runtime's
    // two integer parsers answer the same zero, so an edge character wrapped
    // around an out-of-range value proves nothing about the strip, which is why
    // the `bigint` block below cannot cover this ground however many spellings
    // it grew.
    //
    // The four assertions before the loop are what makes the recording load
    // bearing rather than assumed, for the reason the `bigint` test's three
    // are: a recording of nothing but refusals, or of nothing the two parsers
    // part company on, would match a fold that is wrong in a way the loop
    // cannot see.
    let integer_folds = crate::dotnet::recorded_integer_folds();
    assert!(
        integer_folds.iter().any(|fold| !fold.ok),
        "the recording holds no refusal, so a fold that answered a value \
         where the pin answers zero would match"
    );
    assert!(
        integer_folds
            .iter()
            .any(|fold| !fold.ok && fold.spelling.parse::<i64>().is_ok()),
        "the recording holds no spelling past the Int32 range that the pin \
         refuses, so a fold through long.TryParse would match"
    );
    assert!(
        integer_folds
            .iter()
            .any(|fold| !fold.ok && fold.spelling.trim().parse::<i32>().is_ok()),
        "the recording holds no spelling Rust's trim accepts and the pin \
         refuses, so a trim-based fold would match"
    );
    assert!(
        integer_folds
            .iter()
            .any(|fold| fold.ok && fold.spelling.contains('\0'))
            && integer_folds
                .iter()
                .any(|fold| !fold.ok && fold.spelling.starts_with('\0')),
        "the recording holds no NUL on both sides of the rule, so a strip \
         that loops or one that refuses every NUL would match"
    );
    for fold in &integer_folds {
        let recorded = if fold.ok { fold.value } else { 0 };
        // The reader holds the block to `System.Int32`, so the recorded value
        // is one; narrowing it here is the other half of that claim, and a
        // recording that grew a wider value fails on its own label.
        let expected = i32::try_from(recorded).unwrap_or_else(|error| {
            panic!("{}: the recorded value is no Int32: {error}", fold.label)
        });
        assert_eq!(
            dotnet_parse_i32(&fold.spelling),
            expected,
            "the integer fold of the recorded spelling {}",
            fold.label
        );
        assert!(
            matches!(
                field_bind(Some("integer"), Some(&fold.spelling)),
                Bind::Int(value) if value == expected
            ),
            "and the bind the store sends for the recorded spelling {}",
            fold.label
        );
    }
    // A cell the map holds nothing for is the empty string, as `CreateParameter`'s
    // null hack turns it, and the recording's own empty spelling answers zero;
    // the missing cell is not a spelling, so it is asked here.
    assert!(matches!(field_bind(Some("integer"), None), Bind::Int(0)));
    assert!(matches!(
        field_bind(Some("uuid"), Some(COMPACT_UUID)),
        Bind::Id(id) if id == Uuid::parse_str(HYPHENATED_UUID).unwrap()
    ));
    assert!(matches!(
        field_bind(
            Some("uuid"),
            Some(&format!("  {HYPHENATED_UUID}  "))
        ),
        Bind::Id(id) if id == Uuid::parse_str(HYPHENATED_UUID).unwrap()
    ));
    // A tab does not pad, as only ASCII spaces do.
    assert!(matches!(
        field_bind(Some("uuid"), Some(&format!("\t{HYPHENATED_UUID}"))),
        Bind::Id(id) if id.is_nil()
    ));
    assert!(matches!(
        field_bind(Some("uuid"), Some("not-a-uuid")),
        Bind::Id(id) if id.is_nil()
    ));
    assert!(matches!(field_bind(Some("uuid"), None), Bind::Id(id) if id.is_nil()));
    assert!(matches!(
        field_bind(Some("character varying"), Some("text")),
        Bind::Text(value) if value == "text"
    ));
    assert!(matches!(
        field_bind(Some("character"), None),
        Bind::Text(value) if value.is_empty()
    ));
    // A type the catalog reports that neither ladder names binds as text.
    assert!(matches!(
        field_bind(Some("timestamp with time zone"), Some("now")),
        Bind::Text(value) if value == "now"
    ));
    // The bigint fold (TB281's fix, D175): the pin's ladder answers
    // `long.TryParse` of the cell's text and zero on any failure. Every
    // spelling and every expected value comes from the recording
    // `cargo xtask friends parse-generate` writes by calling the pin's own
    // `PGSQLManager.CreateParameterValue`, so neither this test nor `dotnet.rs`'s
    // holds a transcribed number. The bind the store actually sends is checked
    // against the same recording, all 29 spellings, rather than against the four
    // cells picked by hand.
    let folds = crate::dotnet::recorded_bigint_folds();
    for fold in &folds {
        let expected = if fold.ok { fold.value } else { 0 };
        assert_eq!(
            dotnet_parse_i64(&fold.spelling),
            expected,
            "the bigint fold of the recorded spelling {}",
            fold.label
        );
        assert!(
            matches!(
                field_bind(Some("bigint"), Some(&fold.spelling)),
                Bind::Big(value) if value == expected
            ),
            "and the bind the store sends for the recorded spelling {}",
            fold.label
        );
    }
    // A cell the map holds nothing for is the empty string, as `CreateParameter`'s
    // null hack turns it, and the recording's own empty spelling answers zero;
    // the missing cell is not a spelling, so it is asked here.
    assert!(matches!(field_bind(Some("bigint"), None), Bind::Big(0)));

    assert!(matches!(
        field_bind(None, Some("x")),
        Bind::Text(value) if value == "x"
    ));
}

async fn names(store: &PgsqlRegionData, pattern: &str, scope: Uuid) -> Vec<String> {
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

/// Whether one table is in the database the pool is connected to.
async fn table_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query(
        "SELECT 1 FROM information_schema.tables WHERE table_schema = 'public' \
         AND table_name = $1 LIMIT 1",
    )
    .bind(name)
    .fetch_optional(pool)
    .await
    .unwrap()
    .is_some()
}

// The warning capture the ossl gate oracle uses: a `tracing::Subscriber`
// that keeps every WARN-level message it sees, so a test can assert on the
// refusal a swallowed failure only leaves behind.

#[derive(Clone)]
struct WarnStore(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for WarnStore {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = String::new();
        event.record(&mut Message(&mut message));
        if let Ok(mut guard) = self.0.lock() {
            guard.push(message);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

struct Message<'a>(&'a mut String);

impl tracing::field::Visit for Message<'_> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0.push_str(&format!("{value:?}"));
        }
    }
}
