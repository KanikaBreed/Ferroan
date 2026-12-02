// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The diagnostic counter is process-wide. Keep its exact-count checks in
//! this single-test executable so concurrent packet and store tests cannot add hits.

use std::error::Error;
use std::path::Path;

use ferroan_scene::load_objects;
use uuid::Uuid;

fn truncate_hits() -> Result<u64, std::num::ParseIntError> {
    let prefix = "ferroan_limit_hits_total{limit=\"object.update-field\",action=\"truncate\"} ";
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or("0")
        .parse()
}

#[tokio::test]
async fn a_stored_field_is_cut_once_at_load_without_keeping_the_text() -> Result<(), Box<dyn Error>>
{
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/regionstore/objects.db");
    let copy = std::env::temp_dir().join(format!("ferroan-stored-fields-{}.db", Uuid::new_v4()));
    std::fs::copy(source, &copy)?;
    let pool = ferroan_db::open_sqlite_file(&copy, &["RegionStore"]).await?;
    let sqlite = pool.sqlite().ok_or("expected a SQLite pool")?;
    let region = Uuid::parse_str("11111111-1111-1111-1111-111111111111")?;
    let name = "N".repeat(80);
    let item_text = "i".repeat(200);
    sqlx::query(
        "UPDATE primitems SET description = ? WHERE primID IN \
         (SELECT UUID FROM prims WHERE Name = 'no-shape')",
    )
    .bind(&item_text)
    .execute(sqlite)
    .await?;
    sqlx::query("UPDATE prims SET Name = ?, SitName = ?, TouchName = ? WHERE Name = 'no-shape'")
        .bind(&name)
        .bind("s".repeat(40))
        .bind("t".repeat(50))
        .execute(sqlite)
        .await?;

    // Each load reads the three long values from the store again. The name
    // and inventory description stay whole, and the cut respects UTF-8.
    for (description, expected) in [
        ("a".repeat(200), "a".repeat(127)),
        ("a".repeat(126) + "é" + "tail", "a".repeat(126)),
    ] {
        sqlx::query("UPDATE prims SET Description = ? WHERE Name = ?")
            .bind(description)
            .bind(&name)
            .execute(sqlite)
            .await?;
        let before = truncate_hits()?;
        let groups = load_objects(&pool, region).await?;
        let part = groups
            .iter()
            .flat_map(|group| &group.parts)
            .find(|part| part.name == name)
            .ok_or("stored prim missing")?;
        assert_eq!(part.description, expected);
        assert_eq!(part.sit_name, "s".repeat(36));
        assert_eq!(part.touch_name, "t".repeat(36));
        assert!(part.items.iter().any(|item| item.description == item_text));
        assert_eq!(truncate_hits()?, before + 3);
    }

    sqlx::query("UPDATE prims SET Description = '', SitName = '', TouchName = ? WHERE Name = ?")
        .bind("hi\0rest")
        .bind(&name)
        .execute(sqlite)
        .await?;
    let before = truncate_hits()?;
    let groups = load_objects(&pool, region).await?;
    let part = groups
        .iter()
        .flat_map(|group| &group.parts)
        .find(|part| part.name == name)
        .ok_or("stored prim missing")?;
    assert_eq!(part.touch_name, "hi");
    assert_eq!(truncate_hits()?, before);

    pool.close().await;
    std::fs::remove_file(copy)?;
    Ok(())
}
