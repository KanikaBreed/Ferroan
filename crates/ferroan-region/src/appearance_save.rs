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
//   Source/OpenSim.Region.CoreModules/Avatar/AvatarFactory/AvatarFactoryModule.cs
//     (SaveAppearance 884, SetAppearanceAssets 940)
//   Source/OpenSim.Services.Connectors/Avatar/AvatarServicesConnector.cs
//     (SetAppearance 93, SetAvatar 142, the `setavatar` form)
//   Source/OpenSim.Services.Interfaces/IAvatarService.cs (AvatarData 139,
//     ToKeyValuePairs, ToAvatarAppearance)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's appearance save worker (Q52, P2.3c2).
//!
//! One task drains the save channel the frame's appearance timer fills, the way
//! `take_drive` drains the copy channel. Each job is one agent's deferred row
//! write (`SaveAppearance`): the worker re-reads the stored appearance
//! (`getavatar`), replaces its visual parameters and height with the look's
//! values when the save fired, and writes the row back through `setavatar`
//! (`AvatarServicesConnector.SetAvatar`'s form).
//!
//! C# resolves the `ScenePresence` when the timer fires and saves the appearance
//! it holds, resolving each worn item's asset id through the inventory service
//! first (`SetAppearanceAssets`). Ferroan keeps no per-agent record, so it reads
//! the stored row at save time instead; for the default wearable set the
//! inventory resolution changes nothing, and the row it writes is the row C#
//! writes. A failed read or write is logged and the worker keeps draining, as
//! C# ignores the `SetAppearance` result. Shutdown abandons a write in flight,
//! as it abandons a take copy.

use ferroan_http::{Field, FieldMap};
use ferroan_scene::set_appearance::AppearanceSave;
use ferroan_services::avatar::{AvatarAppearance, AvatarData};

use crate::grid::{GridError, service_fields, service_form};

/// One save job that could not be written. The worker logs it and continues.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error(transparent)]
    Http(#[from] GridError),
    #[error("avatar service reply has no appearance record")]
    Record,
    #[error("avatar service refused the row")]
    Refused,
}

/// Spawn the save worker. It drains `inbox` until the frame drops its sender,
/// then stops.
pub fn spawn(
    inbox: tokio::sync::mpsc::Receiver<AppearanceSave>,
    uri: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move { run(inbox, uri).await })
}

async fn run(mut inbox: tokio::sync::mpsc::Receiver<AppearanceSave>, uri: String) {
    while let Some(job) = inbox.recv().await {
        if let Err(error) = save(&uri, &job).await {
            tracing::warn!("ferroan-region: appearance save for {}: {error}", job.agent);
        }
    }
}

/// `SaveAppearance` for one agent: read the stored row, apply the change, write
/// it back. The endpoint is the same `/avatar` the login `getavatar` uses.
async fn save(uri: &str, job: &AppearanceSave) -> Result<(), SaveError> {
    let endpoint = format!("{}/avatar", uri.trim_end_matches('/'));
    let mut appearance = stored(&endpoint, job.agent).await?;
    appearance.visual_params = job.visual_params.clone();
    appearance.height = job.height;
    let data = AvatarData::from_appearance(&appearance).map_err(|_| SaveError::Record)?;
    let mut fields = service_fields("setavatar");
    fields.insert("UserID".into(), Field::Str(job.agent.to_string()));
    fields.insert(
        "AvatarType".into(),
        Field::Str(data.avatar_type.to_string()),
    );
    for (name, value) in &data.fields {
        fields.insert(name.clone(), Field::Str(value.clone()));
    }
    let reply = service_form(&endpoint, &fields).await?;
    match reply.get("result") {
        Some(Field::Str(result)) if result.eq_ignore_ascii_case("success") => Ok(()),
        _ => Err(SaveError::Refused),
    }
}

/// `GetAvatar` (`AvatarServicesConnector.GetAvatar`) read back as the appearance
/// record, so the write replaces only the visual parameters and height.
async fn stored(endpoint: &str, agent: uuid::Uuid) -> Result<AvatarAppearance, SaveError> {
    let mut fields = service_fields("getavatar");
    fields.insert("UserID".into(), Field::Str(agent.to_string()));
    let reply = service_form(endpoint, &fields).await?;
    record(&reply)
}

/// The `result` map of a `getavatar` reply, through the avatar service's own
/// reader so the row Ferroan writes is the row the service stores.
fn record(reply: &FieldMap) -> Result<AvatarAppearance, SaveError> {
    let Some(Field::Map(data)) = reply.get("result") else {
        return Err(SaveError::Record);
    };
    let avatar_type = match data.get("AvatarType") {
        Some(field) => field_text(field)?.trim().parse().unwrap_or(1),
        None => 1,
    };
    let mut fields = Vec::with_capacity(data.len());
    for (name, field) in data {
        if name == "AvatarType" {
            continue;
        }
        fields.push((name.clone(), field_text(field)?));
    }
    let data = AvatarData {
        avatar_type,
        fields,
    };
    data.to_appearance()
        .map_err(|_| SaveError::Record)?
        .ok_or(SaveError::Record)
}

fn field_text(field: &Field) -> Result<String, SaveError> {
    match field {
        Field::Str(text) => Ok(text.clone()),
        Field::Int(number) => Ok(number.to_string()),
        Field::Uuid(text) => Ok(text.clone()),
        _ => Err(SaveError::Record),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `result` map a `getavatar` reply carries, with the six default
    /// wearables Robust gives a new account, is read back as the record.
    #[test]
    fn a_getavatar_reply_reads_as_the_stored_record() {
        let reply: FieldMap = FieldMap::from([(
            "result".into(),
            Field::Map(FieldMap::from_iter([
                ("AvatarType".into(), Field::Str("1".into())),
                ("Serial".into(), Field::Str("0".into())),
                ("AvatarHeight".into(), Field::Str("1.9".into())),
                (
                    "VisualParams".into(),
                    Field::Str("128,128,128,64,32,16,8,4,2,1,0,0,0,0,0,0,0,0,0,0,0".into()),
                ),
                (
                    "Wearable 0:0".into(),
                    Field::Str(
                        "66c41e39-38f9-f75a-024e-585989bfaba9:66c41e39-38f9-f75a-024e-585989bfab73"
                            .into(),
                    ),
                ),
            ])),
        )]);
        let appearance = record(&reply).unwrap();
        assert_eq!(appearance.serial, 0);
        assert_eq!(appearance.height, 1.9);
        assert_eq!(appearance.wearables[0].items().len(), 1);
        assert!(!appearance.visual_params.is_empty());
    }

    /// A reply with no `result` map, or one the service cannot read, is a record
    /// error the worker logs; it never panics on the reply.
    #[test]
    fn a_malformed_reply_is_a_record_error() {
        let empty: FieldMap = FieldMap::new();
        assert!(matches!(record(&empty), Err(SaveError::Record)));
        let null: FieldMap = FieldMap::from([("result".into(), Field::Null)]);
        assert!(matches!(record(&null), Err(SaveError::Record)));
    }
}
