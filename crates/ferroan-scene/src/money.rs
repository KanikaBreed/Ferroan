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
//      `ApplyUploadCharge` 208–210, `EconomyDataRequestHandler` 698–706, `SendMoneyBalance` 327–348,
//      `GetFundsForAgentID` 579–584, `GetBalance` 780–783,
//      `UploadCovered`/`AmountCovered` 788–795, `doMoneyTransfer` 314–317,
//      the `OnRequestPayPrice` subscription 302, `LocateSceneClientIn`
//      615–627, `requestPayPrice` 667–680, `ObjectBuy`'s two gates 799–813,
//      `ValidateLandBuy`/`processLandBuy` 708–728 and the `OnValidateLandBuy`
//      and `OnLandBuy` subscriptions 168–169,
//      the `AddRegion` registration of the two currency paths and the four
//      method names 130–171, `RegionLoaded` 177–190, `processPHP` 192–195,
//      `quote_func` 468–496, `buy_func` 498–509, `preflightBuyLandPrep_func`
//      511–544 and `landBuy_func` 546–559)
//   Source/OpenSim.Framework/Util.cs (`AppendEndSlash` 2808–2815)
//   Source/OpenSim.Region.ClientStack.LindenCaps/SimulatorFeaturesModule.cs
//     (`AddOpenSimExtraFeature` 254–268, `TryGetOpenSimExtraFeature` 282–291,
//      `OpenSimExtraFeatureContains` 292–300)
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs
//     (`HandleXmlRpcRequests` 1289–1422, the dispatch `processPHP` delegates
//      to; the transport that runs it is `ferroan-region`'s `currency.rs`)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (`SendMoneyBalance` 2320–2338, `SendEconomyData` 3062–3088,
//      `HandleRequestPayPrice` 11437–11441 and `SendPayPrice` 2339–2371, the
//      packet writes this module's reply, economy data and pay price carry,
//      and `SendBlueBoxMessage` 3406–3412, the child gate the buy blue box
//      passes through)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (`PayPrice` 237, the five-value field the reply carries)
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
// shipped defaults are therefore the code defaults here. `ObjectBuy`'s two
// gates (799–813) are Q711's, ported as [`MoneyModule::object_buy`]; the rest
// of `ObjectBuy` (815–862, the scene lookup and the `BuyObject` walk) is the
// frame's buy path. The currency endpoints and `RegionLoaded` 176–190 are
// P5.39; `ValidateLandBuy`/`processLandBuy` 708–728 are P5.38 (Q713), ported
// as [`MoneyModule::validate_land_buy`] and [`MoneyModule::process_land_buy`],
// which the frame subscribes to the two events behind the same `if (m_enabled)`
// guard (132); `requestPayPrice` 667–680 is P5.36b, ported as
// [`MoneyModule::request_pay_price`].
// `MoneyTransferAction` 736–738 is P5.38's too and its body is empty at the
// pin, so a pay-avatar and a pay-object change nothing: no debit, no balance
// reply and no `OnObjectPaid` (107 declares the event and nothing raises it).
// Ferroan reaches the same outcome without a handler to leave empty — the
// circuit decodes no `MoneyTransferRequest`, the crate holds no `OnObjectPaid`
// event, and the module's give answer is [`MoneyModule::do_money_transfer`]'s
// true over [`MoneyModule::get_balance`]'s 0 — so the empty body is recorded
// here and in the oracle rather than ported as a method with no caller.
// `BalanceUpdate`/`ObjectGiveMoney` 212–222 and 396–413 wait on the give
// row (P5.47a), whose callers are `NPCAvatar.GiveMoney` 163–166 (Q637) and the
// LSL `llGiveMoney` (Q486, blocked); `doMoneyTransfer` is the `true` those rows
// call, kept here as [`MoneyModule::do_money_transfer`].
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's money module: which one a stock region registers, the
//! economy data it advertises, the balance reply it sends (Q614), the pay
//! price reply it answers with (Q615), the two gates every `ObjectBuy`
//! block passes through before the frame buys (Q711), the two currency
//! endpoints it registers and the feature key it publishes (Q709), and the
//! two land-buy handlers that answer the validate and buy phases of a
//! `ParcelBuy` (Q713).
//!
//! The land buy's money half is [`MoneyModule::validate_land_buy`] and
//! [`MoneyModule::process_land_buy`] (`SampleMoneyModule.cs` 708–728), the two
//! handlers `AddRegion` subscribes at 168–169 and the only writers of
//! `economyValidated` and `amountDebited`. The frame installs them as the
//! region's two listener lists when it installs the module, behind the same
//! `if (m_enabled)` guard (132): a region that names another module subscribes
//! neither, the flags keep their initial values and no buy transfers, price 0
//! included. `SellEnabled` is the switch [`MoneyModule::object_buy`] gates on
//! too, and the two paths do not agree about a price of 0 — TB220.
//!
//! A pay-avatar and a pay-object change nothing. `MoneyTransferAction`
//! (736–738), subscribed at 164, has an empty body, and `ObjectGiveMoney`
//! (212–222) returns `doMoneyTransfer`'s `true` (314–317) over a balance of 0
//! (`GetFundsForAgentID` 579–584, `GetBalance` 780–783) without raising
//! `OnObjectPaid` (107). Ferroan holds no `MoneyTransferRequest` handler and no
//! `OnObjectPaid` event, so the same three outcomes need no empty method here;
//! the module's halves are [`MoneyModule::do_money_transfer`] and
//! [`MoneyModule::get_balance`].
//!
//! Tranquillity ships [`NAME`] (`SampleMoneyModule`): a module that keeps no
//! money. It is registered when the `[Economy]` section names it or names
//! nothing, and registers nothing — no economy packet, no balance reply, no
//! pay price reply — when the section names any other module, `None`
//! included. The reply to a `MoneyBalanceRequest` carries balance 0 and
//! success; a request whose agent or session does not match the client
//! alerts [`BALANCE_MISMATCH_ALERT`]. The mismatch branch is not reachable
//! from the wire: `MoneyBalanceRequestPacket` sets `NeedValidateIDs`, and
//! `LLUDPServer` drops a packet whose `AgentData` ids disagree with the
//! circuit's before the event fires (`LLUDPServer.cs` 1327–1330). Ferroan's
//! circuit drops those packets the same way, and the branch stays here as
//! the module's own behaviour, driven directly as the oracle drives the C#.
//!
//! `requestPayPrice` (667–680) answers a `RequestPayPrice` with the root
//! part's `PayPrice`: the frame resolves the scene and the part and hands
//! the five values here, and [`MoneyModule::request_pay_price`] builds the
//! reply — or nothing, when the module is not registered or the price is the
//! all-zero one `SendPayPrice` skips (LLClientView 2341–2346).
//!
//! The upload cap reads three members through [`UploadMoney`] (Q708): the
//! charge an upload is priced with (`UploadCharge`), the covered check both
//! upload stages run (`UploadCovered`), and the charge the scene applies once
//! the bytes are stored (`ApplyUploadCharge`, `Scene.Inventory.cs` 591). The
//! shipped module answers 0, true and does nothing. A region that registers
//! no module holds none, and the cap prices the upload at 0 and runs neither
//! check, as the pin's null-module paths do.

use uuid::Uuid;

use crate::features::SimulatorFeatures;
use crate::parcels::buy::LandBuyArgs;
use ferroan_protocol::msgs::{
    EconomyData, MoneyBalanceReply, PayPriceReply, economy_data, money_balance_reply,
    pay_price_reply,
};

/// The module `Name` the shipped region registers
/// (`SampleMoneyModule.cs` 238–241).
pub const NAME: &str = "BetaGridLikeMoneyModule";

/// The alert the balance reply's mismatch branch sends
/// (`SampleMoneyModule.cs` 346, through `LLClientView.SendAlertMessage`
/// 3186–3193 as an `AlertMessage`).
pub const BALANCE_MISMATCH_ALERT: &str = "Unable to send your money balance to you!";

/// The blue box the sell-disabled gate sends (`SampleMoneyModule.cs` 805).
pub const BUY_NOT_IMPLEMENTED: &str = "Buying is not implemented in this version";
/// The blue box the priced gate sends (`SampleMoneyModule.cs` 811).
pub const BUY_PRICE_NOT_IMPLEMENTED: &str =
    "Buying anything for a price other than zero is not implemented";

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

/// What a `RequestPayPrice` answer does: the reply, or nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum PayPriceAction {
    /// `SendPayPrice`'s packet (LLClientView 2339–2371): the requested
    /// object's id, `DefaultPayPrice` and the four buttons.
    Reply(PayPriceReply),
    /// Nothing is sent. A disabled module's `OnNewClient` never subscribed
    /// (the gate is `AddRegion`'s `if (m_enabled)` wiring, 130–171, so its
    /// `m_scenes` stays empty and even a direct call finds no scene), or
    /// `SendPayPrice`'s all-zero guard (2341–2346) held the packet back.
    None,
}

/// What `ObjectBuy` (799–813) does before it touches the object: one of the
/// two blue-box refusals, the silent disabled module, or the walk on to
/// `BuySellModule.BuyObject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuyAction {
    /// `SendBlueBoxMessage`'s text (805, 811). The frame gates the box on the
    /// buyer not being a child (`LLClientView.SendBlueBoxMessage` 3408) and
    /// builds the instant message (`SendInstantMessage` 1167–1256).
    BlueBox(&'static str),
    /// A module named elsewhere registered nothing: `OnNewClient`'s
    /// `OnObjectBuy` subscription never ran (`AddRegion`'s `if (m_enabled)`
    /// guard, 130–171), so the packet met no handler and nothing is sent.
    Disabled,
    /// Both gates passed: the module looks the scene up and walks on to
    /// `BuyObject` (815–862, the frame's buy path).
    Proceed,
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

    /// `GroupCreationCharge` (115–118): always 0, whatever `PriceGroupCreate`
    /// advertises.
    pub fn group_creation_charge(&self) -> i32 {
        0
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

    /// `requestPayPrice` (667–680) over `SendPayPrice` (LLClientView
    /// 2339–2371). The frame resolves the two lookups the C# makes here —
    /// `LocateSceneClientIn`'s live-root-presence check (615–627) and
    /// `GetSceneObjectPart(objectID)`'s full-id match with the deleted-group
    /// filter (Scene.cs 5894 over SceneGraph.cs 1316–1334) — and hands the
    /// root part's `PayPrice` (`SceneObjectPart.cs` 237, the five-value
    /// field whose initial is the five −2s) as `pay_price`.
    ///
    /// The reply carries the requested object's id back and the price:
    /// `DefaultPayPrice` is `pay_price[0]`, and the four `ButtonData` blocks
    /// are `pay_price[1]` through `pay_price[4]` in order (2352–2367). An
    /// all-zero price sends nothing — `SendPayPrice` returns before the
    /// packet when all five values are 0 (2341–2346) — and a module named
    /// elsewhere registered nothing, so its arrival never subscribed the
    /// handler (302) and nothing is sent either.
    pub fn request_pay_price(&self, object_id: Uuid, pay_price: [i32; 5]) -> PayPriceAction {
        if !self.config.enabled {
            return PayPriceAction::None;
        }
        if pay_price == [0; 5] {
            return PayPriceAction::None;
        }
        PayPriceAction::Reply(PayPriceReply {
            object_data: pay_price_reply::ObjectData {
                object_id,
                default_pay_price: pay_price[0],
            },
            button_data: pay_price[1..]
                .iter()
                .map(|&pay_button| pay_price_reply::ButtonData { pay_button })
                .collect(),
            omitted_trailing_blocks: 0,
        })
    }

    /// `ObjectBuy`'s two gates (799–813), before the scene lookup: the
    /// sell-enabled switch and the zero-price check. Either refusal answers
    /// with a blue box and returns, so a priced block never touches the
    /// object. A module named elsewhere never subscribed the handler, so its
    /// blocks are silent — [`BuyAction::Disabled`]. The frame gates the blue
    /// box on the buyer's presence (`SendBlueBoxMessage` 3408); the module
    /// itself sends to the client whatever its child state is.
    pub fn object_buy(&self, sale_price: i32) -> BuyAction {
        if !self.config.enabled {
            return BuyAction::Disabled;
        }
        if !self.config.sell_enabled {
            return BuyAction::BlueBox(BUY_NOT_IMPLEMENTED);
        }
        if sale_price != 0 {
            return BuyAction::BlueBox(BUY_PRICE_NOT_IMPLEMENTED);
        }
        BuyAction::Proceed
    }

    /// `SampleMoneyModule.ValidateLandBuy` (708–718), the `OnValidateLandBuy`
    /// handler `AddRegion` subscribes at 168: the money half of the land buy's
    /// validate phase, and the only handler that writes `economyValidated`.
    ///
    /// The guard is `!m_sellEnabled && e.parcelPrice > 0` (711), so `SellEnabled`
    /// off refuses a buy with a price **above** zero and leaves the flag false,
    /// and every other price — zero included — validates. The comment at 710
    /// claims the object path does the same; it does not. `ObjectBuy` under the
    /// same switch refuses every price, 0 with it (803–807), which is TB220's
    /// false parity, and the ini comment at `RegionServerDefaults.ini`
    /// 2375–2376 says the key enables selling for 0. Both land outcomes stand
    /// if the comment is corrected later, and so does the row's: a priced buy
    /// stays unvalidated with the switch off, and price 0 is still validated.
    ///
    /// The handler reads the price and writes the flag, and looks at neither the
    /// parcel nor the buyer: it runs whatever the land half answered, and it
    /// runs for a parcel the land module could not find, because the lookup is
    /// the land handler's own (1831–1836) and this one has none. A module named
    /// elsewhere never subscribed it (`AddRegion`'s `if (m_enabled)` guard, 132),
    /// so the flag stays at its initial false and nothing transfers.
    pub fn validate_land_buy(&self, args: &mut LandBuyArgs) {
        if !self.config.sell_enabled && args.parcel_price > 0 {
            return;
        }
        args.economy_validated = true;
    }

    /// `SampleMoneyModule.processLandBuy` (720–729), the `OnLandBuy` handler
    /// `AddRegion` subscribes at 169. `TriggerLandBuy` (EventManager.cs
    /// 2317–2337) runs every `OnLandBuy` handler before every
    /// `OnLandBuyTransfer` handler, so the debit is recorded by the time the
    /// land module's transfer gate (1806–1820) reads it, whatever order the two
    /// modules were added in.
    ///
    /// The module keeps no money, so a buy it validated is paid in full:
    /// `amountDebited` becomes the parcel price and no ledger moves
    /// (`doMoneyTransfer` 314–317 returns true and stores nothing). A buy it did
    /// not validate leaves the field at what it was, which in production is the
    /// initial 0 — and the gate's coverage term (`parcelPrice <= 0 ||
    /// amountDebited >= parcelPrice`, 1808) then refuses a priced buy while
    /// still admitting a free one, which is why TB220's price-0 outcome needs
    /// the validate handler above and not this one.
    pub fn process_land_buy(&self, args: &mut LandBuyArgs) {
        if args.economy_validated {
            args.amount_debited = args.parcel_price;
        }
    }
}

/// The `IMoneyModule` members the upload cap reads (`IMoneyModule.cs` 39,
/// 42 and 46): the charge an upload is priced with, the covered check both
/// upload stages run, and the charge the scene applies once the bytes are
/// stored. The cap (`ferroan-region`'s `fetch_caps.rs`) holds this as its
/// money-module dependency, as `BunchOfCaps` takes `IMoneyModule` from the
/// scene (`BunchOfCaps.cs` 510 and 688, `Scene.Inventory.cs` 590); a region
/// that registers no module holds none, and the cap prices at 0 and runs
/// neither check, as the pin's null-module paths do.
pub trait UploadMoney: Send + Sync {
    /// `UploadCharge` (`SampleMoneyModule.cs` 110–113).
    fn upload_charge(&self) -> i32;

    /// `UploadCovered` (`SampleMoneyModule.cs` 788–791).
    fn upload_covered(&self, agent: Uuid, amount: i32) -> bool;

    /// `ApplyUploadCharge` (`SampleMoneyModule.cs` 208–210), which
    /// `Scene.AddUploadedInventoryItem` (`Scene.Inventory.cs` 591) calls with
    /// the upload's cost and the text `"Asset upload"` before it adds the
    /// inventory item (593).
    fn apply_upload_charge(&self, agent: Uuid, amount: i32, text: &str);
}

impl UploadMoney for MoneyModule {
    /// `UploadCharge` (110–113): always 0, whatever `PriceUpload` advertises.
    fn upload_charge(&self) -> i32 {
        0
    }

    /// `UploadCovered` (788–791): always true. The upload paths
    /// (`AssetTransactionModule.cs` 261–271, `BunchOfCaps.cs` 570 and 692)
    /// refuse only a false answer, so the shipped module never blocks an
    /// upload. The pin's module ignores both arguments; so does this.
    fn upload_covered(&self, _agent: Uuid, _amount: i32) -> bool {
        true
    }

    /// `ApplyUploadCharge` (208–210): empty. The shipped module keeps no
    /// ledger, so the charge the upload cap applies moves nothing; the call
    /// stays so a module that debits charges through the same path. The cap
    /// holds the instance built from the same resolved `[Economy]` section
    /// as the frame's registered module (D189): a module that debits with
    /// local state must share one instance before this path charges.
    fn apply_upload_charge(&self, _agent: Uuid, _amount: i32, _text: &str) {}
}

// P5.39 (Q709): the currency endpoints and the feature key.
//
// `AddRegion` (130–171) puts two paths and four method names on the region's
// default HTTP server when the module is registered, and `processPHP` (192–195)
// hands every request to the XML-RPC dispatch with those four names. The
// handlers themselves are the "standalone box enablers" block (466–561): the
// module keeps no ledger, so a quote answers a fixed cost and a fixed
// `confirm` string whatever it is asked for, and both buys answer success.
//
// This file holds the decision; `ferroan-region`'s `currency.rs` is the
// transport that reads the body, bounds it, writes the reply and answers the
// status the dispatch's own refusals carry.

/// The two paths `AddRegion` registers (149–150). Both take the same handler,
/// `processPHP`, and `SimpleStreamHandler` carries no verb, so either method
/// reaches it (the pin's dispatch is reached from 706 with no method check).
pub const CURRENCY_PATH: &str = "/currency.php";
pub const LAND_TOOL_PATH: &str = "/landtool.php";

/// The four method names `AddRegion` puts in `m_rpcHandlers` (143–146). A name
/// the dictionary does not hold is the fault at 1399–1404.
pub const METHOD_QUOTE: &str = "getCurrencyQuote";
pub const METHOD_BUY: &str = "buyCurrency";
pub const METHOD_LAND_PREP: &str = "preflightBuyLandPrep";
pub const METHOD_LAND_BUY: &str = "buyLandPrep";

/// `quoteResponse["confirm"]` (488), the string a quote answers.
pub const QUOTE_CONFIRM: &str = "asdfad9fj39ma9fj";

/// `retparam["confirm"]` (539), the string the land preflight answers.
pub const LAND_PREP_CONFIRM: &str = "asdfajsdkfjasdkfjalsdfjasdf";

/// `landuse["action"]` (525). The same string is put into `membershiplevels`
/// (532), a hashtable the handler builds and never answers with, as is the
/// level list at 515–520: 521's `Add` is commented out and 533 adds
/// `membershiplevels` to itself. Neither reaches the reply.
pub const LAND_PREP_ACTION: &str = "http://invaliddomaininvalid.com/";

/// The extra feature `RegionLoaded` publishes (186, 188).
pub const CURRENCY_BASE_URI: &str = "currency-base-uri";

/// `XmlRpcErrorCodes.SERVER_ERROR_METHOD`, the fault code the dispatch answers
/// for a method name it has no handler for (1401–1403). Measured at Pin10
/// through the pin's own `Library/xmlrpc.dll`: −32601.
pub const SERVER_ERROR_METHOD: i32 = -32601;

/// One value of a handler's reply, as the pin's `Hashtable` holds it. Every
/// value the four handlers write is a compile-time constant, so the text is
/// borrowed and the tree costs nothing to build.
///
/// An empty `Struct` is the pin's empty `Hashtable`: the land preflight's
/// `membership` (530, 537), which the serializer writes as `<struct />`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurrencyValue {
    /// `success` (486, 506, 535, 555) and `landuse["upgrade"]` (524).
    Bool(bool),
    /// An `int`: `estimatedCost` 0 (480, 528) and `currencyBuy` (483).
    Int(i32),
    /// A `string`: a `confirm` (488, 539) and `landuse["action"]` (525).
    Text(&'static str),
    /// A nested `Hashtable`: `currency` (487, 536), `membership` (537) and
    /// `landuse` (538).
    Struct(Vec<(&'static str, CurrencyValue)>),
}

/// One member of the request's first parameter, reduced to what `quote_func`'s
/// cast can read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestMember {
    /// An XML-RPC integer that fits an `Int32`, which `(int)` (475) unboxes.
    Int(i32),
    /// Every other shape the pin's deserializer can deliver: text, a boolean,
    /// a double, a nested struct or array, an empty `<value />`, or an integer
    /// past `Int32`. The cast throws and the `catch` at 477 leaves `amount` at
    /// 0.
    Other,
}

/// A parsed `methodCall` as the dispatch sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrencyCall<'a> {
    /// `<methodName>`, read at 1343. A null or whitespace name never reaches
    /// the dispatch: 1344–1349 answers 404 first, which is [`method_blank`].
    pub method: &'a str,
    /// The first `<param>`'s struct members, or `None` when the document
    /// carries no parameter or its first parameter is not a struct. Both make
    /// `(Hashtable) request.Params[0]` (474) throw, which the `catch` answers
    /// with `amount` 0.
    pub members: Option<&'a [(String, RequestMember)]>,
}

/// What the dispatch answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CurrencyReply {
    /// `XmlRpcResponse.Value` (494, 507, 541, 556), serialized by the pin's
    /// `XmlRpcResponseSerializer` the way 1406–1417 does it.
    Answered(CurrencyValue),
    /// The fault for a name the dictionary does not hold (1399–1404):
    /// `SetFault(SERVER_ERROR_METHOD, "Requested method [{0}] not found")`.
    Fault { code: i32, message: String },
}

/// `string.IsNullOrWhiteSpace(methodName)` (1344): the dispatch answers 404 on
/// it before it looks the name up, so a blank name is not a fault.
#[must_use]
pub fn method_blank(method: &str) -> bool {
    method.trim().is_empty()
}

/// The four names dispatched, in the order `AddRegion` adds them (143–146).
#[must_use]
pub const fn currency_methods() -> [&'static str; 4] {
    [METHOD_QUOTE, METHOD_BUY, METHOD_LAND_PREP, METHOD_LAND_BUY]
}

/// `HandleXmlRpcRequests`'s lookup over the four names (1353): the reply a
/// registered method answers, or the fault for any other name.
#[must_use]
pub fn currency_dispatch(call: &CurrencyCall<'_>) -> CurrencyReply {
    match call.method {
        METHOD_QUOTE => CurrencyReply::Answered(quote(call.members)),
        METHOD_BUY => CurrencyReply::Answered(buy()),
        METHOD_LAND_PREP => CurrencyReply::Answered(land_prep()),
        METHOD_LAND_BUY => CurrencyReply::Answered(land_buy()),
        _ => CurrencyReply::Fault {
            code: SERVER_ERROR_METHOD,
            message: format!("Requested method [{}] not found", call.method),
        },
    }
}

/// `quote_func` (468–496). `int amount = 0` (471) survives every failure of
/// the cast inside the `try` (472–477), so the reply carries the request's own
/// `currencyBuy` when it is an integer and 0 when it is not, absent, or the
/// parameter is not a struct at all. The cost is 0 whatever was asked for.
fn quote(members: Option<&[(String, RequestMember)]>) -> CurrencyValue {
    let amount = members
        .and_then(|members| members.iter().find(|(name, _)| name == "currencyBuy"))
        .and_then(|(_, value)| match value {
            RequestMember::Int(number) => Some(*number),
            RequestMember::Other => None,
        })
        .unwrap_or(0);
    CurrencyValue::Struct(vec![
        ("success", CurrencyValue::Bool(true)),
        (
            "currency",
            CurrencyValue::Struct(vec![
                ("estimatedCost", CurrencyValue::Int(0)),
                ("currencyBuy", CurrencyValue::Int(amount)),
            ]),
        ),
        ("confirm", CurrencyValue::Text(QUOTE_CONFIRM)),
    ])
}

/// `buy_func` (498–509): success, and nothing the request carried is read. The
/// three reads the handler comments out (500–502) stay comments.
fn buy() -> CurrencyValue {
    CurrencyValue::Struct(vec![("success", CurrencyValue::Bool(true))])
}

/// `preflightBuyLandPrep_func` (511–544): success, a zero cost, the empty
/// `membership`, the `landuse` pair and its own `confirm`.
fn land_prep() -> CurrencyValue {
    CurrencyValue::Struct(vec![
        ("success", CurrencyValue::Bool(true)),
        (
            "currency",
            CurrencyValue::Struct(vec![("estimatedCost", CurrencyValue::Int(0))]),
        ),
        ("membership", CurrencyValue::Struct(Vec::new())),
        (
            "landuse",
            CurrencyValue::Struct(vec![
                ("upgrade", CurrencyValue::Bool(false)),
                ("action", CurrencyValue::Text(LAND_PREP_ACTION)),
            ]),
        ),
        ("confirm", CurrencyValue::Text(LAND_PREP_CONFIRM)),
    ])
}

/// `landBuy_func` (546–559): success, and nothing the request carried is read.
fn land_buy() -> CurrencyValue {
    CurrencyValue::Struct(vec![("success", CurrencyValue::Bool(true))])
}

/// `Util.AppendEndSlash` (2808–2815): a slash is appended only when the string
/// holds more than one character and does not already end in one. The pin's
/// `--len` leaves the index of the last character, so `len > 0` means two or
/// more: an empty string and a single character come back unchanged whatever
/// they hold, and a string of two spaces gains a slash.
///
/// The count is UTF-16 units, as .NET's index is, so one character outside the
/// BMP is two units and gains the slash.
#[must_use]
pub fn append_end_slash(path: &str) -> String {
    if path.encode_utf16().count() > 1 && !path.ends_with('/') {
        let mut out = String::with_capacity(path.len() + 1);
        out.push_str(path);
        out.push('/');
        out
    } else {
        path.to_owned()
    }
}

/// What `RegionLoaded` (177–190) publishes for the region's own server URI, or
/// `None` when it leaves the key alone.
///
/// The four guards, in the pin's order:
///
/// 1. `if (!m_enabled) return;` (179–180). A module named elsewhere registers
///    nothing, so it publishes nothing.
/// 2. `if (scene.SceneGridInfo != null && !string.IsNullOrEmpty(scene.SceneGridInfo.EconomyURL))
///    return;` (181–182). A region whose config supplies an economy URL owns
///    the key: `SceneGridInfo` is never null — `Scene.cs` 948 builds it from
///    the region's own config — and `Scene.AllModulesLoaded` (1374–1378) then
///    publishes that URL itself, because it runs after every module's
///    `RegionLoaded` and guards its own write with `OpenSimExtraFeatureContains`.
///    An empty economy URL is not a grid URL and the module publishes anyway.
/// 3. `fm != null` (183–184). Ferroan's region owns one features store, so
///    this guard cannot fail here; [`SimulatorFeatures`] stands in for the
///    module.
/// 4. `!string.IsNullOrWhiteSpace(m_localEconomyURL)` (184), where
///    `m_localEconomyURL` is `scene.RegionInfo.ServerURI` (141), and then
///    `if (fm.TryGetOpenSimExtraFeature("currency-base-uri", out tmp)) return;`
///    (186–187): a key another module published first is left alone.
///
/// What is published is [`append_end_slash`] of the server URI (188).
///
/// `grid_economy_url` is the region's configured economy URL, and production
/// passes it: the pin's `SceneGridInfo` is never null — `Scene.cs` 948 builds
/// it from the region's own config — and its `EconomyURL` reads `economy`
/// from `[Economy]`, then `[GridInfo]`, the later section overwriting
/// (`GridInfo.cs` 507, `Util.cs` 2135–2173), which the region config's
/// `grid_economy_url` field reproduces. `None` is the unset key; the guard
/// treats it and an empty `Some` alike, as the pin's `IsNullOrEmpty` treats
/// null and "". The tests and the oracle's `feature-grid-economy-url` case
/// exercise the guard, and the oracle's `=== economy` block measures the
/// config read over the pin's own Nini and `Util`.
#[must_use]
pub fn currency_base_uri(
    enabled: bool,
    grid_economy_url: Option<&str>,
    server_uri: &str,
    features: &SimulatorFeatures,
) -> Option<String> {
    if !enabled {
        return None;
    }
    if grid_economy_url.is_some_and(|url| !url.is_empty()) {
        return None;
    }
    if server_uri.trim().is_empty() {
        return None;
    }
    if features.open_sim_extra_feature_contains(CURRENCY_BASE_URI) {
        return None;
    }
    Some(append_end_slash(server_uri))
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
        let data = module
            .economy_data(15_000)
            .expect("the shipped region sends it");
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
        let action = module.send_money_balance(agent, session, agent, session, transaction);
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
        for (request_agent, request_session) in [(other, session), (agent, other), (other, other)] {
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
        assert!(module.upload_covered(Uuid::nil(), 0));
        assert!(module.amount_covered());
        // `ApplyUploadCharge` 208–210 is empty: the charge moves nothing and
        // leaves the balance where it was.
        module.apply_upload_charge(Uuid::nil(), 100, "Asset upload");
        assert_eq!(module.get_balance(), 0);
        assert!(module.do_money_transfer(Uuid::nil(), Uuid::nil(), 100, 2, "gift",));
        let data = module.economy_data(0).expect("enabled");
        assert_eq!(data.info.price_upload, 7);
        assert_eq!(data.info.price_group_create, 3);
    }

    /// Q615: the shipped field initial is the five −2s
    /// (`SceneObjectPart.cs` 237), and the all-zero guard (2341–2346) skips
    /// only an all-zero price — so a part that never set one still answers,
    /// with the requested object's id echoed back.
    #[test]
    fn a_default_pay_price_answers() {
        let module = MoneyModule::default();
        let object = Uuid::from_u128(0xAA);
        let PayPriceAction::Reply(reply) = module.request_pay_price(object, [-2; 5]) else {
            panic!("the default price answers");
        };
        assert_eq!(reply.object_data.object_id, object);
        assert_eq!(reply.object_data.default_pay_price, -2);
        assert_eq!(reply.button_data.len(), 4);
        for button in &reply.button_data {
            assert_eq!(button.pay_button, -2);
        }
        assert_eq!(reply.omitted_trailing_blocks, 0);
    }

    /// A priced part: `DefaultPayPrice` is the first value and the four
    /// buttons follow in order, whichever part's id was requested — the C#
    /// passes the requested `objectID` through to `SendPayPrice` (679).
    #[test]
    fn a_priced_part_answers_with_its_price() {
        let module = MoneyModule::default();
        let object = Uuid::from_u128(0xBB);
        let PayPriceAction::Reply(reply) = module.request_pay_price(object, [7, 8, 9, 10, 11])
        else {
            panic!("a priced part answers");
        };
        assert_eq!(reply.object_data.object_id, object);
        assert_eq!(reply.object_data.default_pay_price, 7);
        let buttons: Vec<i32> = reply.button_data.iter().map(|b| b.pay_button).collect();
        assert_eq!(buttons, [8, 9, 10, 11]);
    }

    /// The all-zero guard: `SendPayPrice` returns before the packet when all
    /// five values are 0 (2341–2346). One non-zero value answers.
    #[test]
    fn an_all_zero_pay_price_sends_nothing() {
        let module = MoneyModule::default();
        assert_eq!(
            module.request_pay_price(Uuid::from_u128(0xCC), [0; 5]),
            PayPriceAction::None
        );
        assert!(matches!(
            module.request_pay_price(Uuid::from_u128(0xCC), [0, 0, 0, 0, 1]),
            PayPriceAction::Reply(_)
        ));
    }

    /// A module named elsewhere registered nothing: its arrival never
    /// subscribed the handler (302), so nothing is sent whatever the price.
    #[test]
    fn a_disabled_module_answers_nothing() {
        let module = MoneyModule::new(MoneyModuleConfig {
            enabled: false,
            ..MoneyModuleConfig::default()
        });
        assert_eq!(
            module.request_pay_price(Uuid::from_u128(0xDD), [-2; 5]),
            PayPriceAction::None
        );
        assert_eq!(
            module.request_pay_price(Uuid::from_u128(0xDD), [1, 2, 3, 4, 5]),
            PayPriceAction::None
        );
    }

    /// Q711: the shipped module walks a zero-price block on to the buy.
    #[test]
    fn a_zero_price_block_proceeds() {
        let module = MoneyModule::default();
        assert_eq!(module.object_buy(0), BuyAction::Proceed);
    }

    /// Q711: a priced block — positive or negative — takes the price blue
    /// box (811).
    #[test]
    fn a_priced_block_takes_the_price_blue_box() {
        let module = MoneyModule::default();
        assert_eq!(
            module.object_buy(1),
            BuyAction::BlueBox(BUY_PRICE_NOT_IMPLEMENTED)
        );
        assert_eq!(
            module.object_buy(-5),
            BuyAction::BlueBox(BUY_PRICE_NOT_IMPLEMENTED)
        );
    }

    /// Q711: `SellEnabled = false` takes the sell blue box (805), and its
    /// gate runs before the price gate — a priced block in a sell-disabled
    /// module still answers "not implemented" (the fixture's
    /// sell-disabled-and-priced case, beside sell-disabled-refused and
    /// price-nonzero-refused).
    #[test]
    fn the_sell_gate_runs_before_the_price_gate() {
        let module = MoneyModule::new(MoneyModuleConfig {
            sell_enabled: false,
            ..MoneyModuleConfig::default()
        });
        assert_eq!(
            module.object_buy(0),
            BuyAction::BlueBox(BUY_NOT_IMPLEMENTED)
        );
        assert_eq!(
            module.object_buy(7),
            BuyAction::BlueBox(BUY_NOT_IMPLEMENTED)
        );
    }

    /// Q711: a module named elsewhere never subscribed the handler, so the
    /// buy is silent whatever the price and the sell switch.
    #[test]
    fn a_disabled_module_silences_the_buy() {
        let module = MoneyModule::new(MoneyModuleConfig {
            enabled: false,
            ..MoneyModuleConfig::default()
        });
        assert_eq!(module.object_buy(0), BuyAction::Disabled);
        assert_eq!(module.object_buy(7), BuyAction::Disabled);
        let disabled_and_unsellable = MoneyModule::new(MoneyModuleConfig {
            enabled: false,
            sell_enabled: false,
            ..MoneyModuleConfig::default()
        });
        assert_eq!(disabled_and_unsellable.object_buy(0), BuyAction::Disabled);
    }

    // ---- P5.39 (Q709): the currency endpoints and the feature key ----
    //
    // Every expected value here is one the money oracle recorded from the
    // pinned handlers at Pin10 in `fixtures/money/currency.txt`, and the case
    // it came from is named on the test. The byte-for-byte comparison of the
    // serialized replies, and the statuses the dispatch's refusals carry, are
    // in `crates/ferroan-region/tests/currency_endpoints.rs`; these are the
    // decisions the transport carries.

    /// The two paths and the four names `AddRegion` registers (143–150), in the
    /// order it adds them, and the fault code the dispatch answers for a name
    /// the dictionary does not hold. The fixture's `registered paths`,
    /// `registered methods` and `fault_code` lines are the same values.
    #[test]
    fn the_registration_is_the_two_paths_and_the_four_names() {
        assert_eq!(CURRENCY_PATH, "/currency.php");
        assert_eq!(LAND_TOOL_PATH, "/landtool.php");
        assert_eq!(
            currency_methods(),
            [
                "getCurrencyQuote",
                "buyCurrency",
                "preflightBuyLandPrep",
                "buyLandPrep"
            ]
        );
        // `XmlRpcErrorCodes.SERVER_ERROR_METHOD`, measured through the pin's own
        // `Library/xmlrpc.dll`.
        assert_eq!(SERVER_ERROR_METHOD, -32601);
        assert_eq!(CURRENCY_BASE_URI, "currency-base-uri");
    }

    /// `quote-no-params`, `quote-param-not-a-struct` and `quote-empty-struct`:
    /// all three answers are the same bytes, because every failure of
    /// `(Hashtable) request.Params[0]` (474) lands in the `catch` (477) and
    /// leaves `int amount = 0` (471). The cost is 0 whatever was asked for.
    #[test]
    fn a_quote_with_no_readable_parameter_answers_zero() {
        // `None` is both "no parameter at all" and "the first parameter is not a
        // struct": `(Hashtable) request.Params[0]` throws on either and the
        // transport hands the dispatch the same `None`.
        let empty: Vec<(String, RequestMember)> = Vec::new();
        for members in [None, Some(empty.as_slice())] {
            assert_eq!(
                currency_dispatch(&CurrencyCall {
                    method: METHOD_QUOTE,
                    members,
                }),
                CurrencyReply::Answered(quote_reply(0)),
                "a document with no readable currencyBuy answers 0"
            );
        }
    }

    /// `quote-int`, `quote-negative-int`, `quote-zero-int` and `quote-max-int`
    /// echo the integer; `quote-string`, `quote-bool`, `quote-double` and
    /// `quote-missing-member` are casts the pin throws and the `catch` answers
    /// with 0. The confirm string and the zero cost do not move with either.
    #[test]
    fn a_quote_echoes_an_integer_and_zeroes_every_other_shape() {
        for (amount, shape) in [
            (5, RequestMember::Int(5)),
            (-3, RequestMember::Int(-3)),
            (0, RequestMember::Int(0)),
            (i32::MAX, RequestMember::Int(i32::MAX)),
            (0, RequestMember::Other),
        ] {
            let label = format!("{shape:?}");
            let members = vec![("currencyBuy".to_owned(), shape)];
            assert_eq!(
                currency_dispatch(&CurrencyCall {
                    method: METHOD_QUOTE,
                    members: Some(&members),
                }),
                CurrencyReply::Answered(quote_reply(amount)),
                "the shape {label} answers {amount}"
            );
        }
        // A member under another name is not `currencyBuy`, so the read at 475
        // finds nothing and the cast throws on null.
        let members = vec![("other".to_owned(), RequestMember::Int(5))];
        assert_eq!(
            currency_dispatch(&CurrencyCall {
                method: METHOD_QUOTE,
                members: Some(&members),
            }),
            CurrencyReply::Answered(quote_reply(0))
        );
    }

    /// `buy-currency` and `land-buy-prep`: one member each, success, and the
    /// same bytes. A buy reads nothing the request carried — the three reads
    /// `buy_func` comments out (500–502) stay comments — so a price in the
    /// request does not change the answer.
    #[test]
    fn the_two_buys_answer_success_and_nothing_else() {
        let success = CurrencyReply::Answered(CurrencyValue::Struct(vec![(
            "success",
            CurrencyValue::Bool(true),
        )]));
        let members = vec![("currencyBuy".to_owned(), RequestMember::Int(7))];
        for method in [METHOD_BUY, METHOD_LAND_BUY] {
            assert_eq!(
                currency_dispatch(&CurrencyCall {
                    method,
                    members: Some(&members),
                }),
                success,
                "{method} answers success"
            );
            assert_eq!(
                currency_dispatch(&CurrencyCall {
                    method,
                    members: None,
                }),
                success,
                "{method} answers success with no parameter"
            );
        }
    }

    /// `buy-land-prep`: the five members, the empty `membership`, the
    /// `landuse` pair and its own confirm. The `levels` list and the
    /// self-referential `membershiplevels` the handler builds (515–533) are not
    /// in the reply: 521's `Add` is commented out and nothing puts
    /// `membershiplevels` into `retparam`.
    #[test]
    fn the_land_preflight_answers_the_five_members() {
        assert_eq!(
            currency_dispatch(&CurrencyCall {
                method: METHOD_LAND_PREP,
                members: None,
            }),
            CurrencyReply::Answered(CurrencyValue::Struct(vec![
                ("success", CurrencyValue::Bool(true)),
                (
                    "currency",
                    CurrencyValue::Struct(vec![("estimatedCost", CurrencyValue::Int(0))]),
                ),
                ("membership", CurrencyValue::Struct(Vec::new())),
                (
                    "landuse",
                    CurrencyValue::Struct(vec![
                        ("upgrade", CurrencyValue::Bool(false)),
                        ("action", CurrencyValue::Text(LAND_PREP_ACTION)),
                    ]),
                ),
                ("confirm", CurrencyValue::Text(LAND_PREP_CONFIRM)),
            ]))
        );
        assert_eq!(LAND_PREP_ACTION, "http://invaliddomaininvalid.com/");
        assert_eq!(LAND_PREP_CONFIRM, "asdfajsdkfjasdkfjalsdfjasdf");
        assert_eq!(QUOTE_CONFIRM, "asdfad9fj39ma9fj");
    }

    /// `unknown-method`: a name one character short of `getCurrencyQuote` is
    /// the `-32601` fault with the pin's own text, and every registered name
    /// answers instead. A blank name never reaches the dispatch: 1344–1349
    /// answers 404 first.
    #[test]
    fn an_unknown_method_is_the_fault_and_a_blank_name_is_not() {
        assert_eq!(
            currency_dispatch(&CurrencyCall {
                method: "getCurrencyQuot",
                members: None,
            }),
            CurrencyReply::Fault {
                code: SERVER_ERROR_METHOD,
                message: "Requested method [getCurrencyQuot] not found".to_owned(),
            }
        );
        for method in currency_methods() {
            assert!(
                !matches!(
                    currency_dispatch(&CurrencyCall {
                        method,
                        members: None,
                    }),
                    CurrencyReply::Fault { .. }
                ),
                "{method} is registered"
            );
        }
        for blank in ["", " ", "\t", "\n", "  \t "] {
            assert!(method_blank(blank), "{blank:?} is blank");
        }
        for name in currency_methods() {
            assert!(!method_blank(name), "{name} is not blank");
        }
    }

    /// `Util.AppendEndSlash` (2808–2815), measured on the pin's own. The
    /// fixture's eleven `append_end_slash` lines are these pairs.
    #[test]
    fn append_end_slash_is_the_pins_own() {
        for (input, expected) in [
            ("", ""),
            ("a", "a"),
            ("ab", "ab/"),
            ("/", "/"),
            ("//", "//"),
            (" ", " "),
            ("  ", "  /"),
            ("abc/", "abc/"),
            ("abc", "abc/"),
            ("http://host.example:9000/", "http://host.example:9000/"),
            ("http://host.example:9000", "http://host.example:9000/"),
        ] {
            assert_eq!(append_end_slash(input), expected, "the input {input:?}");
        }
        // One character outside the BMP is two UTF-16 units, as .NET's index
        // counts, so it gains the slash where a single Latin character does not.
        assert_eq!(append_end_slash("🦊"), "🦊/");
    }

    /// `RegionLoaded`'s four guards (177–190), over the nine cases the oracle
    /// recorded. A grid economy URL, a key already published, a blank server
    /// URI and a module that is not registered each leave the key alone; the
    /// rest publish the server URI with its trailing slash.
    #[test]
    fn the_feature_key_follows_the_pins_four_guards() {
        let uri = "http://host.example:9000/";
        // feature-shipped, feature-trailing-slash, feature-grid-economy-url-empty
        assert_eq!(
            currency_base_uri(true, None, uri, &SimulatorFeatures::new()),
            Some(uri.to_owned())
        );
        assert_eq!(
            currency_base_uri(
                true,
                None,
                "http://host.example:9000/",
                &SimulatorFeatures::new()
            ),
            Some(uri.to_owned())
        );
        // feature-grid-economy-url-empty: an empty economy URL is not a grid URL.
        assert_eq!(
            currency_base_uri(true, Some(""), uri, &SimulatorFeatures::new()),
            Some(uri.to_owned())
        );
        // feature-no-trailing-slash: the slash is appended, not assumed.
        assert_eq!(
            currency_base_uri(
                true,
                None,
                "http://host.example:9000",
                &SimulatorFeatures::new()
            ),
            Some(uri.to_owned())
        );
        // feature-grid-economy-url: a grid economy URL owns the key.
        assert_eq!(
            currency_base_uri(
                true,
                Some("http://economy.example/"),
                uri,
                &SimulatorFeatures::new()
            ),
            None
        );
        // feature-already-set: the value another module published survives.
        let mut features = SimulatorFeatures::new();
        features.add_open_sim_extra_feature(CURRENCY_BASE_URI, "http://preset.example/");
        assert_eq!(
            currency_base_uri(true, None, "http://host.example:9000", &features),
            None
        );
        assert_eq!(
            features
                .try_get_open_sim_extra_feature(CURRENCY_BASE_URI)
                .expect("left alone"),
            "http://preset.example/"
        );
        // feature-unset-local-uri and feature-blank-local-uri.
        assert_eq!(
            currency_base_uri(true, None, "", &SimulatorFeatures::new()),
            None
        );
        assert_eq!(
            currency_base_uri(true, None, "   ", &SimulatorFeatures::new()),
            None
        );
        // feature-disabled-module.
        assert_eq!(
            currency_base_uri(false, None, uri, &SimulatorFeatures::new()),
            None
        );
    }

    /// The blank-URI guard against the pin's recorded verdicts: the oracle's
    /// `blank_uri_guard` lines carry `string.IsNullOrWhiteSpace` (the guard at
    /// 184) and `Util.AppendEndSlash` (188) over the characters that decide
    /// the guard - every character of the Unicode White_Space property .NET's
    /// documented set spans, plus the ones that could divide the runtimes
    /// (NUL, the separators U+001C-U+001F, U+180E and U+200B). The test reads
    /// the verdicts from the fixture instead of hard-coding literals, so a
    /// pin move re-checks both sides; it replaced hard-coded expectations
    /// that rested on a hand-run probe no committed artifact kept (Q709's
    /// self-review), and the "measured character by character" claim in
    /// [docs/found/Q709.md](../../../docs/found/Q709.md) now has that
    /// artifact behind it. A production server URI can never reach the
    /// interesting end at all - `config.rs` rejects a whitespace
    /// `ExternalHostName` and builds `http://{host}:{port}/`, so the URI is
    /// never wholly blank - but the function is public and its guard mirrors
    /// the pin's for whatever it is given.
    #[test]
    fn the_blank_uri_guard_matches_the_pins_whitespace_set() {
        let features = SimulatorFeatures::new();
        let table = include_str!("../../../fixtures/money/currency.txt");
        let mut checked = 0;
        for line in table.lines() {
            let Some(rest) = line.strip_prefix("blank_uri_guard ") else {
                continue;
            };
            // `<hex units> is_null_or_whitespace <bool> all_chars_whitespace
            // <bool> append_end_slash <hex units>`: the hex fields hold only
            // digits and spaces, so a separator cannot occur inside one.
            let (cps, rest) = rest
                .split_once(" is_null_or_whitespace ")
                .expect("the oracle writes every guard line whole");
            let (verdict, rest) = rest
                .split_once(" all_chars_whitespace ")
                .expect("the oracle writes every guard line whole");
            let (_, slash) = rest
                .split_once(" append_end_slash ")
                .expect("the oracle writes every guard line whole");
            let candidate = from_hex_units(cps);
            assert_eq!(
                verdict == "true",
                candidate.chars().all(char::is_whitespace),
                "{cps}: the pin's string-level and character-level verdicts agree"
            );
            let published = currency_base_uri(true, None, &candidate, &features);
            if verdict == "true" {
                assert_eq!(
                    published, None,
                    "{cps} is whitespace to the pin (184), so the guard leaves the key alone"
                );
            } else {
                assert_eq!(
                    published,
                    Some(from_hex_units(slash)),
                    "{cps} is not whitespace to the pin, so the guard publishes its recorded AppendEndSlash"
                );
            }
            checked += 1;
        }
        assert_eq!(checked, 33, "the fixture records every candidate");
    }

    /// The fixture's hex spelling of a string's UTF-16 code units back into
    /// the string. Every candidate is BMP, so its units are its code points.
    fn from_hex_units(hex: &str) -> String {
        let units: Vec<u16> = hex
            .split(' ')
            .map(|unit| u16::from_str_radix(unit, 16).expect("the fixture's hex is hex"))
            .collect();
        String::from_utf16(&units).expect("BMP units are valid UTF-16")
    }

    /// The quote's reply tree, spelled out once so a test above cannot agree
    /// with a wrong implementation by repeating it.
    fn quote_reply(amount: i32) -> CurrencyValue {
        CurrencyValue::Struct(vec![
            ("success", CurrencyValue::Bool(true)),
            (
                "currency",
                CurrencyValue::Struct(vec![
                    ("estimatedCost", CurrencyValue::Int(0)),
                    ("currencyBuy", CurrencyValue::Int(amount)),
                ]),
            ),
            ("confirm", CurrencyValue::Text(QUOTE_CONFIRM)),
        ])
    }
    /// `ValidateLandBuy` (708–718): `SellEnabled` off refuses a price above
    /// zero and leaves `economyValidated` false; every other price — zero and
    /// negative included — validates. TB220's land half, and the guard's shape
    /// is the whole of it: `!m_sellEnabled && e.parcelPrice > 0` (711).
    #[test]
    fn the_land_buy_validate_handler_reads_the_price_and_the_switch() {
        let on = MoneyModule::default();
        for price in [0, 500, -1] {
            let mut args = LandBuyArgs {
                parcel_price: price,
                ..Default::default()
            };
            on.validate_land_buy(&mut args);
            assert!(
                args.economy_validated,
                "price {price} validates with the switch on"
            );
            assert_eq!(
                args.amount_debited, 0,
                "the validate handler writes no debit"
            );
        }

        let off = MoneyModule::new(MoneyModuleConfig {
            sell_enabled: false,
            ..Default::default()
        });
        let mut priced = LandBuyArgs {
            parcel_price: 500,
            ..Default::default()
        };
        off.validate_land_buy(&mut priced);
        assert!(
            !priced.economy_validated,
            "a priced buy stays unvalidated with the switch off (711)"
        );

        let mut free = LandBuyArgs::default();
        off.validate_land_buy(&mut free);
        assert!(
            free.economy_validated,
            "price 0 is still validated with the switch off (TB220)"
        );

        let mut negative = LandBuyArgs {
            parcel_price: -1,
            ..Default::default()
        };
        off.validate_land_buy(&mut negative);
        assert!(
            negative.economy_validated,
            "the guard is `> 0`, so a negative price passes too (711)"
        );
    }

    /// `processLandBuy` (720–729): the module keeps no money, so a buy it
    /// validated is paid in full and one it did not validate leaves the debit
    /// where it was. The gate's coverage term (1808) then reads 0 for the
    /// refused buy and the price for the admitted one.
    #[test]
    fn the_land_buy_process_handler_debits_what_it_validated() {
        let module = MoneyModule::default();

        let mut validated = LandBuyArgs {
            parcel_price: 500,
            economy_validated: true,
            ..Default::default()
        };
        module.process_land_buy(&mut validated);
        assert_eq!(
            validated.amount_debited, 500,
            "a validated buy is paid in full"
        );

        let mut refused = LandBuyArgs {
            parcel_price: 500,
            ..Default::default()
        };
        module.process_land_buy(&mut refused);
        assert_eq!(
            refused.amount_debited, 0,
            "an unvalidated buy records no debit"
        );

        let mut kept = LandBuyArgs {
            parcel_price: 500,
            amount_debited: 700,
            ..Default::default()
        };
        module.process_land_buy(&mut kept);
        assert_eq!(
            kept.amount_debited, 700,
            "the handler writes nothing when it did not validate"
        );

        let mut free = LandBuyArgs {
            economy_validated: true,
            ..Default::default()
        };
        module.process_land_buy(&mut free);
        assert_eq!(free.amount_debited, 0, "a free buy debits nothing");
    }
}
