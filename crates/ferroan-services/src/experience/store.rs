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
//   Source/OpenSim.Data/IExperienceData.cs
//   Source/OpenSim.Data.MySQL/MySQLExperienceData.cs
//   Source/OpenSim.Data.MySQL/Resources/Experience.migrations
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `MySqlExperienceData`, the pin's only Experience store (migration version
//! 4). The SQL is the pin's, with no `ORDER BY`, so row order is MySQL's as it
//! is for C#. An empty id list is sent as `IN ()`, which MySQL rejects, and
//! the handler answers that with its failure document as C# does.
//!
//! Every multi-row read stops at `experience.list-rows`: Ferroan streams the
//! rows and refuses a result with more, without changing the SQL.

use futures_util::TryStreamExt;
use sqlx::Row;
use sqlx::mysql::{MySqlPool, MySqlRow};
use uuid::Uuid;

use super::model::ExperienceInfo;
use crate::agentprefs::model::parse_uuid;
use crate::estate::model::parse_dotnet_i32;

/// `experience.list-rows`: rows in one Experience read. The pin has no cap.
pub const LIST_ROWS: usize = 4096;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("experience store: {0}")]
    Db(#[from] sqlx::Error),
    #[error("experience store: {0}")]
    Pool(#[from] ferroan_db::DbError),
    /// A value the C# store would throw on, or one past a Ferroan bound.
    #[error("experience store: {0}")]
    Value(&'static str),
}

pub struct ExperienceStore {
    pool: ferroan_db::Pool,
}

impl ExperienceStore {
    pub fn new(pool: ferroan_db::Pool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool_occupancy(&self) -> (u32, u32) {
        self.pool.occupancy()
    }

    pub(crate) fn closer(&self) -> ferroan_db::PoolCloser {
        self.pool.closer()
    }

    fn mysql(&self) -> Result<&MySqlPool, StoreError> {
        self.pool
            .mysql()
            .ok_or(StoreError::Value("the Experience store is MySQL only"))
    }

    /// Up to [`LIST_ROWS`] rows of `query`, or a refusal past it.
    async fn rows<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>,
        context: &'static str,
    ) -> Result<Vec<MySqlRow>, StoreError> {
        let mut stream = query.fetch(self.mysql()?);
        let mut rows = Vec::new();
        while let Some(row) = stream.try_next().await? {
            if rows.len() == LIST_ROWS {
                ferroan_diag::refuse(
                    ferroan_diag::EXPERIENCE_LIST_ROWS,
                    ferroan_diag::Kind::Hard,
                    LIST_ROWS as u64,
                    LIST_ROWS as u64 + 1,
                    context,
                );
                return Err(StoreError::Value("too many experience rows"));
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// `GetExperiencePermissions`: the experience (column 0) and `allow`
    /// (column 2) of the agent's rows. A bad experience id is skipped.
    pub async fn permissions(&self, agent: Uuid) -> Result<Vec<(Uuid, bool)>, StoreError> {
        let query = sqlx::query("select * from `experience_permissions` where avatar = ?")
            .bind(agent.to_string());
        let mut out: Vec<(Uuid, bool)> = Vec::new();
        for row in self.rows(query, "experience permissions").await? {
            let experience: String = row.try_get(0)?;
            let allow: bool = row.try_get(2)?;
            if let Some(id) = parse_uuid(&experience) {
                // `Dictionary.Add` throws on a repeated key.
                if out.iter().any(|(known, _)| *known == id) {
                    return Err(StoreError::Value("repeated experience permission"));
                }
                out.push((id, allow));
            }
        }
        Ok(out)
    }

    /// `ForgetExperiencePermissions`.
    pub async fn forget_permission(
        &self,
        agent: Uuid,
        experience: Uuid,
    ) -> Result<bool, StoreError> {
        let done = sqlx::query(
            "delete from `experience_permissions` where avatar = ? AND experience = ? LIMIT 1",
        )
        .bind(agent.to_string())
        .bind(experience.to_string())
        .execute(self.mysql()?)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// `SetExperiencePermissions`.
    pub async fn set_permission(
        &self,
        agent: Uuid,
        experience: Uuid,
        allow: bool,
    ) -> Result<bool, StoreError> {
        let done = sqlx::query(
            "replace into `experience_permissions` (avatar, experience, allow) VALUES (?, ?, ?)",
        )
        .bind(agent.to_string())
        .bind(experience.to_string())
        .bind(allow)
        .execute(self.mysql()?)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// `GetExperienceInfos`. The ids are written into the SQL as quoted
    /// UUID text, as the pin does.
    pub async fn infos(&self, ids: &[Uuid]) -> Result<Vec<ExperienceInfo>, StoreError> {
        let sql = format!(
            "SELECT * FROM `experiences` WHERE public_id IN ({})",
            quoted(ids)
        );
        let rows = self.rows(sqlx::query(&sql), "experience infos").await?;
        rows.iter().map(info_row).collect()
    }

    /// `FindExperiences`: `name LIKE %search%`, wildcards included.
    pub async fn find(&self, search: &str) -> Result<Vec<ExperienceInfo>, StoreError> {
        let query = sqlx::query("SELECT * FROM `experiences` WHERE name LIKE ?")
            .bind(format!("%{search}%"));
        let rows = self.rows(query, "experience search").await?;
        rows.iter().map(info_row).collect()
    }

    /// `GetAgentExperiences`: the experiences the agent owns.
    pub async fn owned_by(&self, agent: Uuid) -> Result<Vec<Uuid>, StoreError> {
        let query =
            sqlx::query("SELECT * FROM `experiences` WHERE owner_id = ?").bind(agent.to_string());
        self.public_ids(query, "agent experiences").await
    }

    /// `GetGroupExperiences`.
    pub async fn of_group(&self, group: Uuid) -> Result<Vec<Uuid>, StoreError> {
        let query =
            sqlx::query("SELECT * FROM `experiences` WHERE group_id = ?").bind(group.to_string());
        self.public_ids(query, "group experiences").await
    }

    /// `GetExperiencesForGroups`.
    pub async fn of_groups(&self, groups: &[Uuid]) -> Result<Vec<Uuid>, StoreError> {
        let sql = format!(
            "SELECT * FROM `experiences` WHERE group_id IN ({})",
            quoted(groups)
        );
        self.public_ids(sqlx::query(&sql), "experiences for groups")
            .await
    }

    async fn public_ids<'q>(
        &self,
        query: sqlx::query::Query<'q, sqlx::MySql, sqlx::mysql::MySqlArguments>,
        context: &'static str,
    ) -> Result<Vec<Uuid>, StoreError> {
        let rows = self.rows(query, context).await?;
        rows.iter().map(|row| uuid_cell(row, "public_id")).collect()
    }

    /// `UpdateExperienceInfo`: `REPLACE INTO` every column.
    pub async fn update_info(&self, info: &ExperienceInfo) -> Result<bool, StoreError> {
        let done = sqlx::query(
            "replace into `experiences` (public_id, owner_id, name, description, group_id, logo, marketplace, slurl, maturity, properties) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(info.public_id.to_string())
        .bind(info.owner_id.to_string())
        .bind(&info.name)
        .bind(&info.description)
        .bind(info.group_id.to_string())
        .bind(info.logo.to_string())
        .bind(&info.marketplace)
        .bind(&info.slurl)
        .bind(info.maturity)
        .bind(info.properties)
        .execute(self.mysql()?)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// `SetKeyValue`.
    pub async fn set_value(
        &self,
        experience: Uuid,
        key: &str,
        value: &str,
    ) -> Result<bool, StoreError> {
        let done = sqlx::query(
            "REPLACE INTO `experience_kv` (`experience`, `key`, `value`) VALUES (?, ?, ?)",
        )
        .bind(experience.to_string())
        .bind(key)
        .bind(value)
        .execute(self.mysql()?)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    /// `GetKeyValue`.
    pub async fn value(&self, experience: Uuid, key: &str) -> Result<Option<String>, StoreError> {
        let row = sqlx::query(
            "SELECT * FROM `experience_kv` WHERE `experience` = ? AND `key` = ? LIMIT 1",
        )
        .bind(experience.to_string())
        .bind(key)
        .fetch_optional(self.mysql()?)
        .await?;
        Ok(match row {
            Some(row) => Some(row.try_get("value")?),
            None => None,
        })
    }

    /// `DeleteKey`.
    pub async fn delete_key(&self, experience: Uuid, key: &str) -> Result<bool, StoreError> {
        let done =
            sqlx::query("DELETE FROM `experience_kv` WHERE `experience` = ? AND `key` = ? LIMIT 1")
                .bind(experience.to_string())
                .bind(key)
                .execute(self.mysql()?)
                .await?;
        Ok(done.rows_affected() > 0)
    }

    /// `GetKeyCount`: `int.Parse` of the count.
    pub async fn key_count(&self, experience: Uuid) -> Result<i32, StoreError> {
        let row =
            sqlx::query("SELECT COUNT(*) AS `count` FROM `experience_kv` WHERE `experience` = ?")
                .bind(experience.to_string())
                .fetch_optional(self.mysql()?)
                .await?;
        let Some(row) = row else {
            return Ok(0);
        };
        let count: i64 = row.try_get("count")?;
        i32::try_from(count).map_err(|_| StoreError::Value("key count past int"))
    }

    /// `GetKeys`: `LIMIT start, count` with no order.
    pub async fn keys(
        &self,
        experience: Uuid,
        start: i32,
        count: i32,
    ) -> Result<Vec<String>, StoreError> {
        let query =
            sqlx::query("SELECT `key` FROM `experience_kv` WHERE `experience` = ? LIMIT ?, ?;")
                .bind(experience.to_string())
                .bind(start)
                .bind(count);
        let rows = self.rows(query, "experience keys").await?;
        // `key` is `latin1_bin`, which sqlx types as VARBINARY. The server
        // sends it in the connection's UTF-8, and MySqlConnector reads it as
        // a string; decoding checks the UTF-8.
        rows.iter()
            .map(|row| {
                row.try_get_unchecked::<String, _>("key")
                    .map_err(StoreError::from)
            })
            .collect()
    }

    /// `GetKeyValueSize`: bytes of every key and value, `int.Parse`d.
    pub async fn size(&self, experience: Uuid) -> Result<i32, StoreError> {
        let row = sqlx::query(
            "SELECT IFNULL(SUM(LENGTH(`key`) + LENGTH(`value`)), 0) AS `size` FROM `experience_kv` WHERE `experience` = ?",
        )
        .bind(experience.to_string())
        .fetch_optional(self.mysql()?)
        .await?;
        let Some(row) = row else {
            return Ok(0);
        };
        // `SUM` is a DECIMAL, which the binary protocol sends as text.
        let text: String = row.try_get_unchecked("size")?;
        parse_dotnet_i32(&text).ok_or(StoreError::Value("key value size past int"))
    }
}

fn quoted(ids: &[Uuid]) -> String {
    ids.iter()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// `UUID.Parse(result[column].ToString())`, which throws on a bad cell.
fn uuid_cell(row: &MySqlRow, column: &str) -> Result<Uuid, StoreError> {
    let text: String = row.try_get(column)?;
    parse_uuid(&text).ok_or(StoreError::Value("bad experience id"))
}

fn info_row(row: &MySqlRow) -> Result<ExperienceInfo, StoreError> {
    Ok(ExperienceInfo {
        public_id: uuid_cell(row, "public_id")?,
        owner_id: uuid_cell(row, "owner_id")?,
        group_id: uuid_cell(row, "group_id")?,
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        logo: uuid_cell(row, "logo")?,
        marketplace: row.try_get("marketplace")?,
        slurl: row.try_get("slurl")?,
        maturity: row.try_get("maturity")?,
        properties: row.try_get("properties")?,
    })
}
