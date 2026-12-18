// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (EventManager_OnTerrainTick 949-971, UpdateBakedMap 752-759)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (SaveTerrain 2284-2286, SaveBakedTerrain 2291-2296, m_update_terrain
//      388 and its UpdateTerrainEveryNFrames read 1158, the frame loop's
//      terrain frames 1769-1777)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//     (TerrainModule.cs is byte-identical at the Pin8 c401bceecd the Q382
//      row cites, and Scene.cs's frame loop and m_update_terrain differ
//      only in line number; the cited code was read at Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's terrain store worker (Q382, P2.0e4.4b; the baked row, Q739).
//!
//! One task drains the save channel the frame fills — the terrain tick's
//! every `UpdateTerrainEveryNFrames` frames, and one baked copy per
//! `bake` — the way `take_drive` drains the copy channel. A tick job is one
//! tainted heightmap, `EventManager_OnTerrainTick`'s body
//! (`TerrainModule.cs` 949–971 at Pin10): the worker opens the region store
//! and runs `save_terrain_on_tick`, which clears the copy's save flag and
//! replaces the region's `terrain` row, the write `Scene.SaveTerrain` makes
//! (`Scene.cs` 2284–2286), revision 23, delete then insert. A baked job is
//! `UpdateBakedMap`'s copy (`TerrainModule.cs` 752–759, Q739): the worker
//! runs `store_baked_terrain`, the `bakedterrain` row `Scene.SaveBakedTerrain`
//! makes (`Scene.cs` 2291–2296), the same revision and shape. The pin runs
//! both bodies synchronously on the calling thread — the tick under
//! `_modifyLock`, the bake on the packet job's thread; Ferroan's frame
//! thread does no I/O (D6), so the writes are this task's and the pin's
//! gate covers the hand-off instead (`frame.rs` `terrain_tick` and
//! `apply_bake_terrain`).
//!
//! A failed open or write is logged and the worker keeps draining, as the
//! pin's `TriggerTerrainTick` catch logs a failed delegate and continues
//! (`EventManager.cs` 1509–1528). The tick's save flag was cleared at the
//! hand-off, so a failed write is not retried on the next tick, as the
//! pin's is not. The worker stops when the frame drops its sender; a job
//! already queued is still stored, the channel delivering it before the
//! close.

use ferroan_db::{Backend, Pool};
use ferroan_scene::{ObjectStoreKind, TerrainSaveJob, save_terrain_on_tick, store_baked_terrain};
use uuid::Uuid;

use crate::config::ObjectStore;

/// Spawn the store worker. It drains `inbox` until the frame drops its
/// sender, then stops.
pub fn spawn(
    inbox: tokio::sync::mpsc::Receiver<TerrainSaveJob>,
    store: ObjectStore,
    region: Uuid,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move { run(inbox, store, region).await })
}

async fn run(
    mut inbox: tokio::sync::mpsc::Receiver<TerrainSaveJob>,
    store: ObjectStore,
    region: Uuid,
) {
    while let Some(job) = inbox.recv().await {
        if let Err(error) = save(&store, region, job).await {
            tracing::error!("ferroan-region: terrain save for region {region}: {error}");
        }
    }
}

/// One job: open the region store and store the map's row — the `terrain`
/// row for a tick's tainted map, as `Scene.SaveTerrain` does, or the
/// `bakedterrain` row for a bake's copy, as `Scene.SaveBakedTerrain` does
/// (Q739). The pool is opened and closed per job, as the backup writer's is
/// (`objects.rs` `write_batch`), and the tick's answer is whether the job's
/// save flag was set: a clean map stores nothing. A baked copy always
/// stores — `UpdateBakedMap` (TerrainModule.cs 752–759) writes the row
/// unconditionally, and the copy carries the fresh taints
/// `TerrainData.Clone` (TerrainData.cs 327–333) leaves, which the store's
/// own flag never reads.
async fn save(store: &ObjectStore, region: Uuid, job: TerrainSaveJob) -> Result<bool, String> {
    let backend = match store.kind {
        ObjectStoreKind::Sqlite => Backend::Sqlite,
        ObjectStoreKind::Mysql => Backend::Mysql,
        ObjectStoreKind::Postgres => Backend::Postgres,
    };
    let pool = Pool::open(backend, &store.connection, &["RegionStore"])
        .await
        .map_err(|error| error.to_string())?;
    let result = match job {
        TerrainSaveJob::Tick(mut map) => save_terrain_on_tick(&pool, region, &mut map)
            .await
            .map_err(|error| error.to_string()),
        TerrainSaveJob::Baked(map) => store_baked_terrain(&pool, region, &map)
            .await
            .map(|()| true)
            .map_err(|error| error.to_string()),
    };
    pool.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_scene::{Heightmap, heightmap_with_pending_save};
    use std::sync::{Arc, Mutex};

    /// A copy of the committed region store, as the frame's own tests open it.
    fn copied_store(tag: &str) -> (ferroan_testkit::TempDir, ObjectStore) {
        let dir = ferroan_testkit::TempDir::new(&format!("ferroan-terrain-save-{tag}"));
        let path = dir.path().join("RegionStore.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/RegionStore.db");
        std::fs::copy(&fixture, &path).unwrap();
        (
            dir,
            ObjectStore {
                connection: format!("Data Source={};Version=3", path.display()),
                kind: ObjectStoreKind::Sqlite,
            },
        )
    }

    /// The map the frame's tick hands off: one cell changed and the save
    /// flag raised.
    fn carrier() -> Heightmap {
        heightmap_with_pending_save(16, 16, 3, 4, 22.0)
    }

    /// The `bakedterrain` rows for one region as (revision, blob), read
    /// straight from the store the worker wrote — the shape
    /// `store.rs`'s own tests read, so the baked row's revision and blob are
    /// observed facts and not the worker's answer.
    async fn baked_rows(connection: &str, region: Uuid) -> Vec<(i64, Vec<u8>)> {
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, connection, &["RegionStore"])
                .await
                .unwrap();
        let rows =
            sqlx::query_as("SELECT Revision, Heightfield FROM bakedterrain WHERE RegionUUID = ?1")
                .bind(region.as_hyphenated().to_string())
                .fetch_all(pool.sqlite().unwrap())
                .await
                .unwrap();
        pool.close().await;
        rows
    }

    /// A `MakeWriter` collecting everything the subscriber formats, as
    /// `frame.rs`'s capture harness does, so the refused job's line is an
    /// observed fact rather than a timing claim.
    #[derive(Clone)]
    struct CapturedLines(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedLines {
        type Writer = CapturedLines;

        fn make_writer(&'a self) -> CapturedLines {
            self.clone()
        }
    }

    /// Wait, bounded, for the worker's own refusal line for `region`: the
    /// failure is observed rather than timed, so the assertions after it
    /// cannot pass on a worker that has not taken job1 yet. The subscriber
    /// is this thread's default, set before the worker spawns: the test's
    /// runtime is current-thread, so the worker task is polled on this
    /// thread and its events reach this subscriber. A global install would
    /// be process-wide state shared with every other test in this binary,
    /// and one subscriber per process is all there is — `ferroan_log::`
    /// `install`'s `try_init`, which the region's serve path takes, answers
    /// `AlreadyInstalled` once a slot is filled.
    async fn wait_for_refusal(lines: &Arc<Mutex<Vec<u8>>>, region: Uuid) -> String {
        let needle = format!("terrain save for region {region}");
        let start = tokio::time::Instant::now();
        loop {
            let out = String::from_utf8(
                lines
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .clone(),
            )
            .expect("the subscriber formats UTF-8");
            if out.contains(&needle) {
                return out;
            }
            if start.elapsed() > std::time::Duration::from_secs(10) {
                panic!("the worker never logged the refused job within 10 s; captured:\n{out}");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// The worker stores the row the tick handed off, and the row is the
    /// map's: the changed cell and the flat ground, read back from the store
    /// the worker wrote.
    #[tokio::test]
    async fn the_worker_stores_the_row_the_tick_handed_off() {
        let (_dir, store) = copied_store("stored");
        let region = Uuid::from_u128(0x382);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let worker = spawn(rx, store.clone(), region);
        tx.send(TerrainSaveJob::Tick(carrier())).await.unwrap();
        drop(tx);
        worker.await.unwrap();
        let written =
            ferroan_scene::open_terrain(&store.connection, region, 16, 16, ObjectStoreKind::Sqlite)
                .await
                .unwrap()
                .expect("the row is there");
        assert_eq!(written.cells()[4 * 16 + 3], 22.0, "the changed cell");
        assert_eq!(written.cells()[0], 21.0, "the flat ground");
    }

    /// The worker stores the `bakedterrain` row a bake handed off (Q739):
    /// `UpdateBakedMap`'s copy rides the same channel as the tick's map and
    /// lands as `StoreBakedTerrain` (`Scene.cs` 2291–2296) — revision 23,
    /// delete then insert, the region's row replaced — while the `terrain`
    /// row is left alone, as the pin's bake does not write it. A baked job
    /// with a clear save flag still stores: the pin writes the row
    /// unconditionally, and the copy carries the fresh taints
    /// `TerrainData.Clone` (TerrainData.cs 327–333) leaves.
    ///
    /// The row's region is this test's claim, read back from the store the
    /// worker wrote rather than compared against a constant: the pin's
    /// `SaveBakedTerrain` stores under `RegionInfo.RegionID`
    /// (`Scene.cs` 2291-2296), and Ferroan's worker stamps the row with the
    /// region id captured at `spawn` — the region's configured id, which the
    /// serve wiring passes (`main.rs`). The read-back below queries
    /// `WHERE RegionUUID` with the id handed to `spawn`, so a worker that
    /// stamps any other id finds no row and reddens the length assertion.
    /// The id's value is the file's convention — the row's number — not the
    /// fixture scene's; the claim reads the flow, not the value.
    #[tokio::test]
    async fn the_worker_stores_the_baked_row_a_bake_handed_off() {
        let (_dir, store) = copied_store("baked");
        let region = Uuid::from_u128(0x739);
        // A distinctive baked map: the 22.0 at (3, 4) the tick's carrier
        // paints, over the 21.0 ground, so a row that is the live map's or
        // the fixture's own cannot pass for it. The blob round trip clears
        // the save flag and the taints the way a decoded row does, so this
        // is the clear-flag copy `UpdateBakedMap`'s `TerrainData.Clone`
        // (TerrainData.cs 327–333) leaves — and the worker stores it anyway.
        let baked = {
            let (revision, blob) = heightmap_with_pending_save(16, 16, 3, 4, 22.0)
                .to_blob()
                .unwrap();
            Heightmap::from_blob(revision, &blob, 16, 16).unwrap()
        };
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let worker = spawn(rx, store.clone(), region);
        tx.send(TerrainSaveJob::Baked(baked)).await.unwrap();
        drop(tx);
        worker.await.unwrap();
        let rows = baked_rows(&store.connection, region).await;
        assert_eq!(rows.len(), 1, "one bakedterrain row, delete then insert");
        assert_eq!(rows[0].0, 23, "the pin's revision");
        let stored = Heightmap::from_blob(
            i32::try_from(rows[0].0).expect("the revision fits"),
            &rows[0].1,
            16,
            16,
        )
        .expect("the blob decodes");
        assert_eq!(stored.cells()[4 * 16 + 3], 22.0, "the baked cell");
        assert_eq!(stored.cells()[0], 21.0, "the baked ground");
        // The bake wrote no `terrain` row: the pin's `SaveBakedTerrain`
        // touches only `bakedterrain`, and the live map's next tick still
        // writes the `terrain` row of its own.
        let terrain =
            ferroan_scene::open_terrain(&store.connection, region, 16, 16, ObjectStoreKind::Sqlite)
                .await
                .unwrap();
        assert!(terrain.is_none(), "the bake wrote no terrain row");
    }

    /// A clean map stores nothing: the copy's save flag is clear, so
    /// `save_terrain_on_tick` answers false and no row is written — the
    /// pin's `if (m_tainted)` (`TerrainModule.cs` 955). The clean map is
    /// the carrier's own cells through the blob round trip, which clears
    /// the flag the way a decoded row does.
    #[tokio::test]
    async fn a_clean_map_stores_nothing() {
        let (_dir, store) = copied_store("clean");
        let region = Uuid::from_u128(0x383);
        let clean = {
            let map = carrier();
            let (revision, blob) = map.to_blob().unwrap();
            Heightmap::from_blob(revision, &blob, 16, 16).unwrap()
        };
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let worker = spawn(rx, store.clone(), region);
        tx.send(TerrainSaveJob::Tick(clean)).await.unwrap();
        drop(tx);
        worker.await.unwrap();
        let after =
            ferroan_scene::open_terrain(&store.connection, region, 16, 16, ObjectStoreKind::Sqlite)
                .await
                .unwrap();
        assert!(after.is_none(), "a clean map stored nothing");
    }

    /// A worker whose store cannot be opened logs the failure and keeps
    /// draining: the job sent while the file is missing is lost, and the job
    /// sent once the store exists is stored. The pin's catch logs a failed
    /// delegate and continues (`EventManager.cs` 1520–1525). The refusal is
    /// waited for on the worker's own log line and the store file's absence,
    /// not on a fixed sleep, so the kill of a worker that stopped on the
    /// first error does not depend on how fast the host schedules the task:
    /// a worker that returns on the error either finishes here (the
    /// `is_finished` panic) or leaves job2 unstored (the row expectation).
    #[tokio::test]
    async fn a_failed_save_does_not_stop_the_worker() {
        let dir = ferroan_testkit::TempDir::new("ferroan-terrain-save-retry");
        let path = dir.path().join("RegionStore.db");
        let store = ObjectStore {
            connection: format!("Data Source={};Version=3", path.display()),
            kind: ObjectStoreKind::Sqlite,
        };
        let region = Uuid::from_u128(0x384);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let lines = Arc::new(Mutex::new(Vec::<u8>::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_writer(CapturedLines(Arc::clone(&lines)))
            .finish();
        // This thread's default, set before the worker spawns; the
        // current-thread runtime polls the worker on this thread.
        let _guard = tracing::subscriber::set_default(subscriber);
        let worker = spawn(rx, store.clone(), region);
        // The file does not exist yet: Ferroan never creates a store (the
        // pool opens with `create_if_missing(false)`), so job1's open fails
        // and the worker logs it and keeps draining.
        tx.send(TerrainSaveJob::Tick(carrier())).await.unwrap();
        // The refusal, observed: the worker's own error line for this region
        // proves job1 was refused while the file was still missing, and the
        // assert proves the refused job created nothing — the
        // `create_if_missing(false)` behaviour the test depends on.
        wait_for_refusal(&lines, region).await;
        assert!(
            !path.exists(),
            "the refused job created the store file the pin never creates"
        );
        if worker.is_finished() {
            panic!("the worker stopped on the failed save instead of draining");
        }
        // The store appears; the worker is still draining.
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/RegionStore.db");
        std::fs::copy(&fixture, &path).unwrap();
        tx.send(TerrainSaveJob::Tick(carrier())).await.unwrap();
        drop(tx);
        worker.await.unwrap();
        let written =
            ferroan_scene::open_terrain(&store.connection, region, 16, 16, ObjectStoreKind::Sqlite)
                .await
                .unwrap()
                .expect("the second job stored the row");
        assert_eq!(written.cells()[4 * 16 + 3], 22.0);
    }
}
