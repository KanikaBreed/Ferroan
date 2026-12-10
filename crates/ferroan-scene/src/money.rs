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
//   Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs
//     (the module `Name` 238–241, `ReadConfigAndPopulate` 248–284, the charge
//      properties `UploadCharge`/`GroupCreationCharge` 110–118,
//      `EconomyDataRequestHandler` 698–706, `SendMoneyBalance` 327–348,
//      `GetFundsForAgentID` 579–584, `GetBalance` 780–783,
//      `UploadCovered`/`AmountCovered` 788–795 and `doMoneyTransfer`
//      314–317)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (`SendMoneyBalance` 2320–2338 and `SendEconomyData` 3062–3088, the
//      packet writes this module's reply and economy data carry)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The ini key reads (`economymodule` then `EconomyModule`, the sixteen price
// keys and their Nini defaults) live in `ferroan-region`'s `RegionConfig`,
// which resolves the shipped `RegionServerDefaults.ini` `[Economy]` section
// into [`MoneyModuleConfig`]; this file holds the resolved module. The C#
// field-initial values (86–101) and the `GetInt`/`GetFloat`/`GetBoolean`
// defaults (268–283) differ only in `PricePublicObjectDecay` (0 against 4),
// and the field values only apply when the `[Economy]` section is absent —
// a state no real region reaches, because the region process always merges
// the master `RegionServerDefaults.ini` (`ConfigurationLoader.cs` 82), whose
// `[Economy]` section exists with every key commented out (2384–2402). The
// shipped defaults are therefore the code defaults here. `ObjectBuy` 799–862,
// `requestPayPrice` 667–680, the currency endpoints and `RegionLoaded`
// 176–190, `ValidateLandBuy`/`processLandBuy` 708–728 and
// `MoneyTransferAction` 736–738 belong to P5.36b, P5.37, P5.39, P5.10 and
// P5.38 and are not ported. `BalanceUpdate`/`ObjectGiveMoney` 212–222 and
// 396–413 wait on the give row (P5.47a); `doMoneyTransfer` is the `true`
// those rows call, kept here as [`MoneyModule::do_money_transfer`].
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's money module: which one a stock region registers, the
//! economy data it advertises and the balance reply it sends (Q614).
//!
//! Tranquillity ships [`NAME`] (`SampleMoneyModule`): a module that keeps no
//! money. It is registered when the `[Economy]` section names it or names
//! nothing, and registers nothing — no economy packet, no balance reply —
//! when the section names any other module, `None` included. The reply to a
//! `MoneyBalanceRequest` carries balance 0 and success; a request whose agent
//! or session does not match the client alerts
//! [`BALANCE_MISMATCH_ALERT`]. The mismatch branch is not reachable from the
//! wire: `MoneyBalanceRequestPacket` sets `NeedValidateIDs`, and
//! `LLUDPServer` drops a packet whose `AgentData` ids disagree with the
//! circuit's before the event fires (`LLUDPServer.cs` 1327–1330). Ferroan's
//! circuit drops those packets the same way, and the branch stays here as
//! the module's own behaviour, driven directly as the oracle drives the C#.

use uuid::Uuid;

use ferroan_protocol::msgs::{
    economy_data, money_balance_reply, EconomyData, MoneyBalanceReply,
};

/// The module `Name` the shipped region registers
/// (`SampleMoneyModule.cs` 238–241).
pub const NAME: &str = "BetaGridLikeMoneyModule";

/// The alert the balance reply's mismatch branch sends
/// (`SampleMoneyModule.cs` 346, through `LLClientView.SendAlertMessage`
/// 3186–3193 as an `AlertMessage`).
pub const BALANCE_MISMATCH_ALERT: &str = "Unable to send your money balance to you!";

/// The resolved `[Economy]` section: the shipped region's values when the
/// operator names no other module. `Default` is what a real C# region reads —
/// the master ini's `[Economy]` section exists with every key commented out,
/// so the Nini defaults apply (`SampleMoneyModule.cs` 268–283): `PriceUpload`
/// 0, `PriceGroupCreate` −1, `PricePublicObjectDecay` 4, `SellEnabled` true,
/// the rest at their defaults. TB218 is the ini comment against the group-create
/// 0: the packet carries the −1 and the charge stays 0.
#[derive(Clone, Debug, PartialEq)]
pub struct MoneyModuleConfig {
    /// False when `[Economy]` names any module other than [`NAME`], `None`
    /// included (`SampleMoneyModule.cs` 254–263). A disabled module registers
    /// nothing: `AddRegion`'s guard (132) skips the interface registration and
    /// every subscription, so no economy packet and no balance reply.
    pub enabled: bool,
    /// `EnergyEfficiency`, default 1 (278).
    pub energy_efficiency: f32,
    /// `PriceEnergyUnit`, default 0 (268).
    pub price_energy_unit: i32,
    /// `PriceGroupCreate`, default −1 (282; the field starts at −1 at 88).
    pub price_group_create: i32,
    /// `PriceObjectClaim`, default 0 (269).
    pub price_object_claim: i32,
    /// `PriceObjectRent`, default 0 (279).
    pub price_object_rent: f32,
    /// `PriceObjectScaleFactor`, default 10 (280).
    pub price_object_scale_factor: f32,
    /// `PriceParcelClaim`, default 0 (272).
    pub price_parcel_claim: i32,
    /// `PriceParcelClaimFactor`, default 1 (273).
    pub price_parcel_claim_factor: f32,
    /// `PriceParcelRent`, default 0 (281).
    pub price_parcel_rent: i32,
    /// `PricePublicObjectDecay`, default 4 (270).
    pub price_public_object_decay: i32,
    /// `PricePublicObjectDelete`, default 0 (271).
    pub price_public_object_delete: i32,
    /// `PriceRentLight`, default 0 (275).
    pub price_rent_light: i32,
    /// `PriceUpload`, default 0 (274).
    pub price_upload: i32,
    /// `TeleportMinPrice`, default 0 (276).
    pub teleport_min_price: i32,
    /// `TeleportPriceExponent`, default 2 (277).
    pub teleport_price_exponent: f32,
    /// `SellEnabled`, default true (283). The buy and land rows (P5.37,
    /// P5.10, P5.38) read it; this row only resolves it.
    pub sell_enabled: bool,
}

impl Default for MoneyModuleConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            energy_efficiency: 1.0,
            price_energy_unit: 0,
            price_group_create: -1,
            price_object_claim: 0,
            price_object_rent: 0.0,
            price_object_scale_factor: 10.0,
            price_parcel_claim: 0,
            price_parcel_claim_factor: 1.0,
            price_parcel_rent: 0,
            price_public_object_decay: 4,
            price_public_object_delete: 0,
            price_rent_light: 0,
            price_upload: 0,
            teleport_min_price: 0,
            teleport_price_exponent: 2.0,
            sell_enabled: true,
        }
    }
}

/// What the balance request's handler does: the reply, the mismatch alert, or
/// nothing when the module is not registered.
#[derive(Clone, Debug, PartialEq)]
pub enum MoneyAction {
    /// `SendMoneyBalance`'s matching branch (327–343): a `MoneyBalanceReply`
    /// the C# `SendMoneyBalance` (LLClientView 2320–2338) writes.
    Reply(MoneyBalanceReply),
    /// `SendMoneyBalance`'s mismatch branch (344–347): the alert text.
    Alert(&'static str),
    /// A disabled module: `OnNewClient` never subscribed, so the request met
    /// no handler and nothing is sent.
    None,
}

/// The shipped money module's state: the resolved `[Economy]` section and the
/// calls its handlers answer with. The module keeps no balances
/// (`GetFundsForAgentID` 579–584 returns 0 and `doMoneyTransfer` 314–317
/// moves nothing), so every charge it reports is 0 and every covered check
/// passes.
#[derive(Clone, Debug)]
pub struct MoneyModule {
    config: MoneyModuleConfig,
}

impl Default for MoneyModule {
    fn default() -> Self {
        Self::new(MoneyModuleConfig::default())
    }
}

impl MoneyModule {
    /// The module over one resolved `[Economy]` section.
    pub fn new(config: MoneyModuleConfig) -> Self {
        Self { config }
    }

    /// The resolved section.
    pub fn config(&self) -> &MoneyModuleConfig {
        &self.config
    }

    /// `IMoneyModule.Name` (238–241).
    pub fn name(&self) -> &'static str {
        NAME
    }

    /// Whether the region registered the module (`AddRegion`'s guard, 132).
    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// `GetBalance` (780–783): always 0.
    pub fn get_balance(&self) -> i32 {
        0
    }

    /// `UploadCharge` (110–113): always 0, whatever `PriceUpload` advertises.
    pub fn upload_charge(&self) -> i32 {
        0
    }

    /// `GroupCreationCharge` (115–118): always 0, whatever `PriceGroupCreate`
    /// advertises.
    pub fn group_creation_charge(&self) -> i32 {
        0
    }

    /// `UploadCovered` (788–791): always true. The upload path
    /// (`AssetTransactionModule.cs` 261–271) refuses only a false answer, so
    /// the shipped module never blocks an upload.
    pub fn upload_covered(&self) -> bool {
        true
    }

    /// `AmountCovered` (792–795): always true. Group create
    /// (`GroupsModule.cs` 994–1002) refuses only a false answer.
    pub fn amount_covered(&self) -> bool {
        true
    }

    /// `doMoneyTransfer` (314–317): always true, and moves nothing. The give
    /// row (P5.47a) calls it through `ObjectGiveMoney` (212–222).
    pub fn do_money_transfer(
        &self,
        _sender: Uuid,
        _receiver: Uuid,
        _amount: i32,
        _transaction_type: i32,
        _description: &str,
    ) -> bool {
        true
    }

    /// `EconomyDataRequestHandler` (698–706) over `SendEconomyData`
    /// (LLClientView 3062–3088): the `EconomyData` packet, or `None` when the
    /// module is not registered and no subscriber answers. `ObjectCapacity`
    /// is `RegionInfo.ObjectCapacity` (the scene's parcel region value) and
    /// `ObjectCount` is the module field, which nothing ever sets (86).
    pub fn economy_data(&self, object_capacity: i32) -> Option<EconomyData> {
        if !self.config.enabled {
            return None;
        }
        Some(EconomyData {
            info: economy_data::Info {
                object_capacity,
                object_count: 0,
                price_energy_unit: self.config.price_energy_unit,
                price_object_claim: self.config.price_object_claim,
                price_public_object_decay: self.config.price_public_object_decay,
                price_public_object_delete: self.config.price_public_object_delete,
                price_parcel_claim: self.config.price_parcel_claim,
                price_parcel_claim_factor: self.config.price_parcel_claim_factor,
                price_upload: self.config.price_upload,
                price_rent_light: self.config.price_rent_light,
                teleport_min_price: self.config.teleport_min_price,
                teleport_price_exponent: self.config.teleport_price_exponent,
                energy_efficiency: self.config.energy_efficiency,
                price_object_rent: self.config.price_object_rent,
                price_object_scale_factor: self.config.price_object_scale_factor,
                price_parcel_rent: self.config.price_parcel_rent,
                price_group_create: self.config.price_group_create,
            },
        })
    }

    /// `SendMoneyBalance` (327–348). The C# compares the client's own agent
    /// and session ids with the request's; a match answers
    /// `GetFundsForAgentID` — always 0, and its `catch` (337–340) unreachable
    /// — and sends the reply; a mismatch alerts [`BALANCE_MISMATCH_ALERT`].
    /// The reply's `Description` is `Array.Empty<byte>()` (342) and its
    /// `ItemDescription` is `Util.StringToBytes256(String.Empty)`, which the
    /// pinned serializer writes as zero bytes; both are empty here.
    /// `SquareMetersCredit` and `SquareMetersCommitted` keep their packet
    /// defaults, 0, because `SendMoneyBalance` does not write them
    /// (LLClientView 2320–2338).
    pub fn send_money_balance(
        &self,
        client_agent: Uuid,
        client_session: Uuid,
        request_agent: Uuid,
        request_session: Uuid,
        transaction_id: Uuid,
    ) -> MoneyAction {
        if !self.config.enabled {
            return MoneyAction::None;
        }
        if client_agent != request_agent || client_session != request_session {
            return MoneyAction::Alert(BALANCE_MISMATCH_ALERT);
        }
        MoneyAction::Reply(MoneyBalanceReply {
            money_data: money_balance_reply::MoneyData {
                agent_id: client_agent,
                transaction_id,
                transaction_success: true,
                money_balance: self.get_balance(),
                square_meters_credit: 0,
                square_meters_committed: 0,
                description: Vec::new(),
            },
            transaction_info: money_balance_reply::TransactionInfo {
                transaction_type: 0,
                source_id: Uuid::nil(),
                is_source_group: false,
                dest_id: Uuid::nil(),
                is_dest_group: false,
                amount: 0,
                item_description: Vec::new(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped region: enabled, and the three values the row names.
    #[test]
    fn the_shipped_module_advertises_the_defaults() {
        let module = MoneyModule::default();
        assert!(module.enabled());
        assert_eq!(module.name(), "BetaGridLikeMoneyModule");
        let data = module.economy_data(15_000).expect("the shipped region sends it");
        assert_eq!(data.info.price_upload, 0);
        assert_eq!(data.info.price_group_create, -1);
        assert_eq!(data.info.price_public_object_decay, 4);
        assert_eq!(data.info.object_capacity, 15_000);
        assert_eq!(data.info.object_count, 0);
    }

    /// A module named elsewhere registers nothing: no economy packet, no
    /// balance reply, and the covered checks stay the module's own (the
    /// upload and group-create callers see no module at all).
    #[test]
    fn a_disabled_module_sends_nothing() {
        let module = MoneyModule::new(MoneyModuleConfig {
            enabled: false,
            ..MoneyModuleConfig::default()
        });
        assert!(!module.enabled());
        assert!(module.economy_data(15_000).is_none());
        assert_eq!(
            module.send_money_balance(
                Uuid::from_u128(1),
                Uuid::from_u128(2),
                Uuid::from_u128(1),
                Uuid::from_u128(2),
                Uuid::from_u128(3),
            ),
            MoneyAction::None
        );
    }

    /// The matching branch: balance 0, success, empty description, the
    /// client's agent and the request's transaction.
    #[test]
    fn a_matching_balance_request_replies_zero() {
        let module = MoneyModule::default();
        let agent = Uuid::from_u128(0xAA);
        let session = Uuid::from_u128(0xBB);
        let transaction = Uuid::from_u128(0xCC);
        let action =
            module.send_money_balance(agent, session, agent, session, transaction);
        let MoneyAction::Reply(reply) = action else {
            panic!("a matching request replies");
        };
        assert_eq!(reply.money_data.agent_id, agent);
        assert_eq!(reply.money_data.transaction_id, transaction);
        assert!(reply.money_data.transaction_success);
        assert_eq!(reply.money_data.money_balance, 0);
        assert_eq!(reply.money_data.square_meters_credit, 0);
        assert_eq!(reply.money_data.square_meters_committed, 0);
        assert!(reply.money_data.description.is_empty());
        assert_eq!(reply.transaction_info.transaction_type, 0);
        assert_eq!(reply.transaction_info.source_id, Uuid::nil());
        assert!(!reply.transaction_info.is_source_group);
        assert_eq!(reply.transaction_info.dest_id, Uuid::nil());
        assert!(!reply.transaction_info.is_dest_group);
        assert_eq!(reply.transaction_info.amount, 0);
        assert!(reply.transaction_info.item_description.is_empty());
    }

    /// Either id disagreeing takes the mismatch branch: the alert, and the
    /// reply nowhere.
    #[test]
    fn a_mismatched_balance_request_alerts() {
        let module = MoneyModule::default();
        let agent = Uuid::from_u128(0xAA);
        let session = Uuid::from_u128(0xBB);
        let other = Uuid::from_u128(0xDD);
        for (request_agent, request_session) in [
            (other, session),
            (agent, other),
            (other, other),
        ] {
            let action = module.send_money_balance(
                agent,
                session,
                request_agent,
                request_session,
                Uuid::from_u128(0xCC),
            );
            assert_eq!(action, MoneyAction::Alert(BALANCE_MISMATCH_ALERT));
        }
    }

    /// The charge properties stay 0 and the covered checks stay true whatever
    /// the section advertises (TB218: the packet carries the −1, the charge
    /// is 0).
    #[test]
    fn the_charges_stay_zero_whatever_the_prices_say() {
        let module = MoneyModule::new(MoneyModuleConfig {
            price_upload: 7,
            price_group_create: 3,
            ..MoneyModuleConfig::default()
        });
        assert_eq!(module.upload_charge(), 0);
        assert_eq!(module.group_creation_charge(), 0);
        assert!(module.upload_covered());
        assert!(module.amount_covered());
        assert_eq!(module.get_balance(), 0);
        assert!(module.do_money_transfer(
            Uuid::nil(),
            Uuid::nil(),
            100,
            2,
            "gift",
        ));
        let data = module.economy_data(0).expect("enabled");
        assert_eq!(data.info.price_upload, 7);
        assert_eq!(data.info.price_group_create, 3);
    }
}