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
//   Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs
//     (EventManagerOnLandBuy 1806-1820, EventManagerOnValidateLandBuy
//     1827-1864, CanResell 1870-1874, HasGroupPowers 1878-1882, and the two
//     subscriptions AddRegion makes at 171-172)
//   Source/OpenSim.Region.CoreModules/World/Land/LandObject.cs
//     (UpdateLandSold 748-770; SellLandObjects 1872-1900 and the prim-count
//     trigger at 769 are P5.38's and Q656's, and are not ported here)
//   Source/OpenSim.Region.Framework/Scenes/EventManager.cs
//     (LandBuyArgs 1115-1146, the OnLandBuy and OnLandBuyTransfer events
//     1148-1159, TriggerLandBuy 2317-2337, TriggerValidateLandBuy
//     2339-2359)
//   Source/OpenSim.Region.Framework/Scenes/Scene.PacketHandlers.cs
//     (ProcessParcelBuy 301-313)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (HandleParcelBuyRequest 8958-8966)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The money module's two handlers, SampleMoneyModule.ValidateLandBuy and
// processLandBuy (SampleMoneyModule.cs 708-728), are P5.38's: this file
// carries the events they subscribe and the flags they write, and the
// listener list is the slot they join.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The land buy: `Scene.ProcessParcelBuy` through the two triggers into the
//! land module's two handlers (Q659, P5.10).
//!
//! The UDP `ParcelBuy` reaches this through
//! `LandManagementModule.EventManagerOnValidateLandBuy` (1827-1864), which
//! answers `landValidated` and `parcelOwnerID`, and
//! `LandManagementModule.EventManagerOnLandBuy` (1806-1820), which transfers
//! the parcel when the money module validated, the land module validated and
//! the price is covered (1808). `TriggerLandBuy` (2317-2337) runs every
//! `OnLandBuy` handler before every `OnLandBuyTransfer` handler, so a money
//! module that charges in `OnLandBuy` has set `amountDebited` by the time the
//! transfer handler reads it (1802-1804).
//!
//! The shipped money module's `ValidateLandBuy` and `processLandBuy`
//! (`SampleMoneyModule.cs` 708-728) subscribe the validate and buy events
//! with P5.38; until then [`LandBuyListener`] is the empty list production
//! keeps, and with no callback `economyValidated` and `amountDebited` stay at
//! their initial values, so nothing transfers, price 0 included. The transfer
//! handler's sends (1818-1819) and `SellLandObjects` (768) are P5.38's too,
//! so a stored parcel goes out with no packet from this row.
//!
//! The observations behind each branch are in
//! [fixtures/land-buy](../../../../fixtures/land-buy/README.md), recorded
//! by `tools/land-buy-oracle` from the pinned handlers.

use uuid::Uuid;

use super::{Parcel, edit::flags, edit::powers};

/// `EventManager.LandBuyArgs` (EventManager.cs 1115-1146).
///
/// The field initializers are the pin's: the two validators' flags start
/// false, the money module's two amounts start at zero and `parcelOwnerID`
/// starts at the nil uuid, so a buy with no callback carries all of them at
/// those values into the transfer gate (1808). The constructor at 1132-1145
/// sets the nine input fields; `ProcessParcelBuy` (Scene.PacketHandlers.cs
/// 304-306) is the only caller, and [`LandBuyArgs::default`] is its shape for
/// the five fields no input carries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LandBuyArgs {
    /// `agentId` — the buyer. `HandleParcelBuyRequest` (LLClientView.cs
    /// 8958-8966) passes the circuit's own agent id, which after the
    /// template's `NeedValidateIDs` gate is the packet's `AgentData.AgentID`.
    pub agent_id: Uuid,
    /// `groupId` — the packet's `Data.GroupID`.
    pub group_id: Uuid,
    /// `parcelOwnerID` — the validate handler's answer (1859); nil until it
    /// admits the buy. No handler in this row reads it.
    pub parcel_owner_id: Uuid,
    /// `final` — the packet's `Data.Final`, "true if buyer is in tier". No
    /// handler in this row reads it; the field is carried as the pin builds
    /// it.
    pub final_: bool,
    /// `groupOwned` — the packet's `Data.IsGroupOwned`.
    pub group_owned: bool,
    /// `removeContribution` — the packet's `Data.RemoveContribution`. No
    /// handler in this row reads it.
    pub remove_contribution: bool,
    /// `parcelLocalID` — the packet's `Data.LocalID`.
    pub parcel_local_id: i32,
    /// `parcelArea` — the packet's `ParcelData.Area`. `UpdateLandSold`'s
    /// `area` parameter is unread there too (748-770 stores no area).
    pub parcel_area: i32,
    /// `parcelPrice` — the packet's `ParcelData.Price`.
    pub parcel_price: i32,
    /// `authenticated` — `HandleParcelBuyRequest` hardcodes false (8965).
    pub authenticated: bool,
    /// `landValidated` — the land module's validate handler's answer (1860).
    pub land_validated: bool,
    /// `economyValidated` — the money module's `ValidateLandBuy`
    /// (SampleMoneyModule.cs 708-718), which P5.38 subscribes.
    pub economy_validated: bool,
    /// `transactionID` — zero. No handler in this row sets it, and
    /// `UpdateLandSold`'s `AuctionID` parameter is commented out at its one
    /// use (LandObject.cs 755), so neither stores it.
    pub transaction_id: i32,
    /// `amountDebited` — the money module's `processLandBuy`
    /// (SampleMoneyModule.cs 720-728), which P5.38 subscribes.
    pub amount_debited: i32,
}

/// The region's answers to the validate handler's questions, folded by the
/// caller the way [`super::edit::EditContext`] folds the editor's.
pub struct BuyContext<'a> {
    /// `RegionSettings.AllowLandResell` (`CanResell` 1872).
    pub allow_land_resell: bool,
    /// `EstateSettings.IsEstateManagerOrOwner(parcelOwnerID)` (1873), folded
    /// for the parcel's owner: `CanResell` asks about the owner, not the
    /// buyer.
    pub estate_staff: bool,
    /// `Permissions.IsAdministrator(parcelOwnerID)` (1874), folded for the
    /// parcel's owner the way `CanEditParcelProperties` folds it for the
    /// editor: under bypass `IsGridAdministrator` (PermissionsModule.cs
    /// 641-643) answers the module's value for a non-nil user, after
    /// `IsAdministrator`'s own nil check (619-620); with no module registered
    /// the handler-less `Scene.Permissions.IsAdministrator` (911-923) answers
    /// true.
    pub administrator: bool,
    /// `HasGroupPowers`' membership (1878-1882):
    /// `IGroupsModule.GetMembershipData(groupId, agentId)`'s `GroupPowers`
    /// for the buyer. `None` is no membership, which is also what no groups
    /// module answers.
    pub memberships: &'a dyn Fn(Uuid) -> Option<u64>,
}

/// `LandManagementModule.CanResell` (1870-1874): whether land owned by the
/// parcel's owner may be sold here. Without the estate's "allow land resell"
/// only the estate owner, its managers and administrators sell land.
pub fn can_resell(ctx: &BuyContext<'_>) -> bool {
    ctx.allow_land_resell || ctx.estate_staff || ctx.administrator
}

/// `LandManagementModule.HasGroupPowers` (1878-1882): the buyer belongs to
/// the group with every one of the wanted powers.
fn has_group_powers(ctx: &BuyContext<'_>, group: Uuid, wanted: u64) -> bool {
    match (ctx.memberships)(group) {
        Some(held) => (held & wanted) == wanted,
        None => false,
    }
}

/// `LandManagementModule.EventManagerOnValidateLandBuy` (1827-1864).
///
/// `current` is the parcel `m_landList.TryGetValue` (1831-1836) found: the
/// caller does the lookup and calls this only for a parcel that exists,
/// because the handler's false branch returns without answering. The guard at
/// 1829 skips a buy another validator already admitted.
pub fn validate_land_buy(current: &Parcel, args: &mut LandBuyArgs, ctx: &BuyContext<'_>) {
    if args.land_validated {
        return;
    }
    // Only ForSale puts a parcel up for sale. "Sell objects with land"
    // (SellParcelObjects) says what goes with a sale, and the viewer's
    // "Cancel land sale" leaves it set: taken alone it would let anyone buy
    // the parcel, and the owner's objects on it, for nothing (1842-1845).
    let mut land_for_sale = (current.flags & flags::FOR_SALE) != 0;
    if land_for_sale && !can_resell(ctx) {
        land_for_sale = false;
    }
    // A purchase for a group needs the buyer's "Deed land and buy land for
    // group" ability in that group (1850-1852).
    if args.group_owned
        && (args.group_id.is_nil() || !has_group_powers(ctx, args.group_id, powers::LAND_DEED))
    {
        land_for_sale = false;
    }
    if (current.auth_buyer.is_nil() || current.auth_buyer == args.agent_id)
        && args.parcel_price >= current.sale_price
        && land_for_sale
    {
        args.parcel_owner_id = current.owner;
        args.land_validated = true;
    }
}

/// The gate at `EventManagerOnLandBuy`'s first line (1808): the economy has
/// been validated, the land has been validated, and the money module reports
/// the price as paid — `amountDebited` covering the price when the price is
/// above zero.
pub fn transfer_admitted(args: &LandBuyArgs) -> bool {
    args.economy_validated
        && args.land_validated
        && (args.parcel_price <= 0 || args.amount_debited >= args.parcel_price)
}

/// `LandObject.UpdateLandSold`'s data change (748-770): the copy, the new
/// owner and group, the claim fields, and the four sale and directory bits
/// cleared. `now` is `Util.UnixTimeSinceEpoch()` (757) for the claim date.
///
/// The pin's `SellLandObjects` (768, the body at 1872-1900) and the
/// prim-count trigger (769) are not here: the object move is P5.38's, and no
/// prim-count module is registered yet (Q656). The `AuctionID` parameter's
/// one write is commented out (755) and the `area` parameter is unread, so
/// neither stores, and `previousOwner` (766) exists only for the object move.
pub fn land_sold(current: &Parcel, args: &LandBuyArgs, now: i32) -> Parcel {
    let mut next = current.clone();
    // Land bought for a group belongs to the group, as land deeded to it
    // does (751, DeedToGroup 773-776).
    next.owner = if args.group_owned {
        args.group_id
    } else {
        args.agent_id
    };
    next.group = args.group_id;
    next.group_owned = args.group_owned;
    next.claim_date = now;
    next.claim_price = args.parcel_price;
    next.sale_price = 0;
    next.auth_buyer = Uuid::nil();
    next.flags &= !(flags::FOR_SALE
        | flags::FOR_SALE_OBJECTS
        | flags::SELL_PARCEL_OBJECTS
        | flags::SHOW_DIRECTORY);
    next
}

/// One `OnLandBuy` handler. The shipped money module's `processLandBuy`
/// (SampleMoneyModule.cs 720-728) joins this list with P5.38, and the tests
/// stand in for it; a handler only writes the args' flags.
pub type LandBuyListener = Box<dyn Fn(&mut LandBuyArgs) + Send>;

/// What one buy recorded: the args after each phase and what the transfer
/// handler stored.
#[derive(Debug, PartialEq)]
pub struct BuyOutcome {
    /// The args after `TriggerValidateLandBuy` (EventManager.cs 2339-2359)
    /// ran every `OnValidateLandBuy` handler.
    pub after_validate: LandBuyArgs,
    /// The args after `TriggerLandBuy`'s `OnLandBuy` handlers ran
    /// (2317-2337).
    pub after_buy: LandBuyArgs,
    /// The args after `TriggerLandBuy`'s `OnLandBuyTransfer` handlers ran.
    /// The transfer handler writes no flag, so these are the args the gate
    /// saw.
    pub after_transfer: LandBuyArgs,
    /// Whether the transfer gate (1808) admitted the buy.
    pub admitted: bool,
    /// The parcel `UpdateLandObject` (LandManagementModule.cs 252-275)
    /// received from `UpdateLandSold` (765) when the gate admitted and the
    /// handler's own lookup (1810-1815) found the parcel.
    pub stored: Option<Parcel>,
}

/// `Scene.ProcessParcelBuy` (Scene.PacketHandlers.cs 301-313): build nothing
/// — the args arrive as the packet handler made them — then validate, then
/// buy, then transfer, in the pin's order.
///
/// `find` answers `m_landList.TryGetValue` (1831-1836, 1810-1815); the
/// handler's false branch returns without answering, so each phase looks the
/// parcel up again. `listeners` is the `OnLandBuy` delegate list
/// (EventManager.cs 1152), empty until P5.38 subscribes the money module.
/// `now` is the frame's `Util.UnixTimeSinceEpoch` (rez::unix_seconds) for
/// `UpdateLandSold`'s claim date.
///
/// The pin's per-handler try/catch (2325-2334) has no Rust counterpart: a
/// handler here is a total function, so there is no exception to isolate.
pub fn process_parcel_buy(
    find: &dyn Fn(i32) -> Option<Parcel>,
    args: LandBuyArgs,
    ctx: &BuyContext<'_>,
    listeners: &[LandBuyListener],
    now: i32,
) -> BuyOutcome {
    let mut args = args;
    // TriggerValidateLandBuy (2339-2359): the land module's validator, the
    // only OnValidateLandBuy handler until P5.38 adds the money module's
    // ValidateLandBuy (SampleMoneyModule.cs 708-718) to the same event.
    if let Some(current) = find(args.parcel_local_id) {
        validate_land_buy(&current, &mut args, ctx);
    }
    let after_validate = args.clone();
    // TriggerLandBuy (2317-2337): every OnLandBuy handler first, so a money
    // module that charges there has recorded the payment before the transfer
    // handler runs (LandManagementModule.cs 1802-1804).
    for listener in listeners {
        listener(&mut args);
    }
    let after_buy = args.clone();
    // Then every OnLandBuyTransfer handler: the land module's
    // EventManagerOnLandBuy (1806-1820), whose gate is 1808 and whose
    // transfer is UpdateLandSold (748-770). Its two sends (1818-1819) are
    // P5.38's.
    let admitted = transfer_admitted(&args);
    let stored = if admitted {
        find(args.parcel_local_id).map(|current| land_sold(&current, &args, now))
    } else {
        None
    };
    BuyOutcome {
        after_validate,
        after_buy,
        after_transfer: args,
        admitted,
        stored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parcels::{LandAccess, test_parcel_cover};
    use serde::Deserialize;
    use std::path::Path;
    use std::sync::Arc;

    fn buyer() -> Uuid {
        Uuid::from_u128(0xb1)
    }

    fn owner() -> Uuid {
        Uuid::from_u128(0xa1)
    }

    fn group() -> Uuid {
        Uuid::from_u128(0xf1)
    }

    /// The single parcel `test_parcel_cover` builds, with `flags` as its
    /// stored flags and a 500 sale price unless the test says otherwise.
    fn parcel_with(flags: u32) -> Parcel {
        let mut parcel = test_parcel_cover(owner(), flags)
            .by_local_id(1)
            .cloned()
            .unwrap();
        parcel.sale_price = 500;
        parcel
    }

    fn parcel_for_sale() -> Parcel {
        parcel_with(flags::FOR_SALE)
    }

    /// The memberships answer: only the given group, with the given powers.
    fn memberships_for(member_of: Option<(Uuid, u64)>) -> impl Fn(Uuid) -> Option<u64> {
        move |group| {
            member_of
                .as_ref()
                .filter(|(held, _)| *held == group)
                .map(|(_, powers)| *powers)
        }
    }

    fn context<'a>(
        allow_land_resell: bool,
        estate_staff: bool,
        administrator: bool,
        memberships: &'a (dyn Fn(Uuid) -> Option<u64> + 'a),
    ) -> BuyContext<'a> {
        BuyContext {
            allow_land_resell,
            estate_staff,
            administrator,
            memberships,
        }
    }

    /// The default answers: resale allowed, the owner neither estate staff
    /// nor administrator, no memberships.
    fn open_context<'a>(memberships: &'a (dyn Fn(Uuid) -> Option<u64> + 'a)) -> BuyContext<'a> {
        context(true, false, false, memberships)
    }

    fn args_for(price: i32) -> LandBuyArgs {
        LandBuyArgs {
            agent_id: buyer(),
            parcel_local_id: 1,
            parcel_price: price,
            ..Default::default()
        }
    }

    /// 1854-1861: the admitted buy sets both answers.
    #[test]
    fn the_admitted_buy_sets_land_validated_and_the_owner() {
        let parcel = parcel_for_sale();
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let mut args = args_for(500);
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(args.land_validated, "the price covers and the parcel is up");
        assert_eq!(args.parcel_owner_id, owner());
    }

    /// 1842-1845: SellParcelObjects alone is not a sale.
    #[test]
    fn sell_parcel_objects_alone_does_not_validate() {
        let mut parcel = parcel_with(flags::SELL_PARCEL_OBJECTS);
        parcel.sale_price = 0;
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let mut args = args_for(0);
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(
            !args.land_validated,
            "the objects bit is not the ForSale bit"
        );
        assert_eq!(args.parcel_owner_id, Uuid::nil());
    }

    /// 1854: the price must cover the sale price; one less refuses.
    #[test]
    fn a_short_price_does_not_validate() {
        let parcel = parcel_for_sale();
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let mut args = args_for(499);
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(!args.land_validated);
        assert_eq!(args.parcel_owner_id, Uuid::nil(), "no answer is stored");
    }

    /// 1854: an authorised buyer other than the requester refuses, and the
    /// authorised one is admitted.
    #[test]
    fn a_wrong_authorised_buyer_does_not_validate() {
        let mut parcel = parcel_for_sale();
        parcel.auth_buyer = Uuid::from_u128(0xb2);
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let mut args = args_for(500);
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(
            !args.land_validated,
            "the packet's buyer is not the authorised one"
        );

        args.agent_id = parcel.auth_buyer;
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(args.land_validated, "the authorised buyer is admitted");
    }

    /// 1847-1848 with 1870-1874: resale blocked refuses, and each of the
    /// three answers unblocks it. The questions ask about the parcel's
    /// owner, which the caller folds.
    #[test]
    fn resale_blocked_by_the_owner_answers() {
        let parcel = parcel_for_sale();
        let memberships = memberships_for(None);

        let blocked = context(false, false, false, &memberships);
        let mut args = args_for(500);
        validate_land_buy(&parcel, &mut args, &blocked);
        assert!(!args.land_validated, "the owner is nobody here");

        for ctx in [
            context(false, true, false, &memberships),
            context(false, false, true, &memberships),
            context(true, false, false, &memberships),
        ] {
            let mut args = args_for(500);
            validate_land_buy(&parcel, &mut args, &ctx);
            assert!(args.land_validated, "one of the three answers admits");
        }
    }

    /// 1850-1852: a group buy needs the LandDeed power in that group, and a
    /// zero group id refuses whatever the powers say.
    #[test]
    fn the_group_buy_needs_the_deed_power() {
        let parcel = parcel_for_sale();
        let group_args = || {
            let mut args = args_for(500);
            args.group_owned = true;
            args.group_id = group();
            args
        };

        let none = memberships_for(None);
        let mut args = group_args();
        validate_land_buy(&parcel, &mut args, &open_context(&none));
        assert!(!args.land_validated, "no membership is no powers");

        let zero = memberships_for(Some((group(), 0)));
        let mut args = group_args();
        validate_land_buy(&parcel, &mut args, &open_context(&zero));
        assert!(!args.land_validated, "a member without the power");

        let held = memberships_for(Some((group(), powers::LAND_DEED)));
        let mut args = group_args();
        validate_land_buy(&parcel, &mut args, &open_context(&held));
        assert!(args.land_validated, "the member with the power");

        // A partial power still admits: 1881 asks that every wanted bit is
        // held, and LandDeed plus another bit holds it.
        let extra = memberships_for(Some((group(), powers::LAND_DEED | 1)));
        let mut args = group_args();
        validate_land_buy(&parcel, &mut args, &open_context(&extra));
        assert!(args.land_validated);

        // The power held in another group does not carry (1880 asks the
        // membership of the group being bought for).
        let other = memberships_for(Some((Uuid::from_u128(0xf2), powers::LAND_DEED)));
        let mut args = group_args();
        validate_land_buy(&parcel, &mut args, &open_context(&other));
        assert!(
            !args.land_validated,
            "the other group's power is not this one"
        );

        // A zero group id refuses even a held power (1851).
        let mut args = args_for(500);
        args.group_owned = true;
        args.group_id = Uuid::nil();
        validate_land_buy(&parcel, &mut args, &open_context(&held));
        assert!(!args.land_validated, "the zero group is not a group");
    }

    /// 1829: a buy another validator already admitted is not re-validated.
    /// The inputs would admit, so a port that dropped the guard overwrites
    /// the earlier answer with the parcel's own owner.
    #[test]
    fn the_guard_skips_an_admitted_buy() {
        let parcel = parcel_for_sale();
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let mut args = args_for(500);
        args.land_validated = true;
        args.parcel_owner_id = Uuid::from_u128(0xb2);
        validate_land_buy(&parcel, &mut args, &ctx);
        assert!(args.land_validated);
        assert_eq!(
            args.parcel_owner_id,
            Uuid::from_u128(0xb2),
            "the earlier answer stands, not the parcel's owner"
        );
    }

    /// 1808: the gate's three terms and the price boundary.
    #[test]
    fn the_gate_reads_the_three_flags() {
        let base = |economy: bool, land: bool, price: i32, debited: i32| LandBuyArgs {
            economy_validated: economy,
            land_validated: land,
            parcel_price: price,
            amount_debited: debited,
            ..Default::default()
        };
        assert!(!transfer_admitted(&base(false, true, 0, 0)), "no economy");
        assert!(!transfer_admitted(&base(true, false, 0, 0)), "no land");
        assert!(
            transfer_admitted(&base(true, true, 0, 0)),
            "price 0 needs no debit"
        );
        assert!(
            transfer_admitted(&base(true, true, -5, 0)),
            "a negative price passes"
        );
        assert!(
            transfer_admitted(&base(true, true, 500, 500)),
            "covered exactly"
        );
        assert!(!transfer_admitted(&base(true, true, 500, 499)), "one short");
    }

    /// 748-770: the stored copy carries the new owner and group, the claim
    /// fields and the four cleared bits, and nothing else moves.
    #[test]
    fn the_sold_copy_is_the_pins() {
        let mut current = parcel_for_sale();
        current.group = group();
        current.flags |= flags::FOR_SALE_OBJECTS | flags::SHOW_DIRECTORY | flags::ALLOW_FLY;
        current.claim_price = 1;
        current.claim_date = 7;
        let mut args = args_for(500);
        args.group_owned = true;
        args.group_id = group();
        let sold = land_sold(&current, &args, 42);
        assert_eq!(sold.owner, group(), "a group buy belongs to the group");
        assert_eq!(sold.group, group());
        assert!(sold.group_owned);
        assert_eq!(sold.claim_date, 42);
        assert_eq!(sold.claim_price, 500);
        assert_eq!(sold.sale_price, 0);
        assert_eq!(sold.auth_buyer, Uuid::nil());
        assert_eq!(
            sold.flags,
            flags::ALLOW_FLY,
            "the four bits clear, the rest stay"
        );
        assert_eq!(sold.id, current.id, "the global id stays");
        assert_eq!(sold.local_id, current.local_id);
        assert_eq!(sold.area, current.area, "the area is unread at 748-770");
        assert_eq!(
            sold.auction, current.auction,
            "the auction id is commented out"
        );

        // A personal buy takes the buyer, keeps the packet's group field and
        // leaves the parcel personal.
        let mut args = args_for(500);
        args.group_id = group();
        let sold = land_sold(&current, &args, 42);
        assert_eq!(sold.owner, buyer());
        assert_eq!(
            sold.group,
            group(),
            "GroupID stores the packet's field as-is"
        );
        assert!(!sold.group_owned);
    }

    /// 301-313 through 2317-2337: the phases run in the pin's order, the
    /// listener's money is in place before the transfer handler reads it, and
    /// with no listener nothing transfers even at price 0.
    #[test]
    fn the_pipeline_runs_the_phases_in_the_pins_order() {
        // No listener: the flags keep their initial values and the gate
        // refuses, price 0 included (the row's "with no callback").
        let mut free = parcel_with(flags::FOR_SALE);
        free.sale_price = 0;
        let find = |local_id: i32| (local_id == 1).then(|| free.clone());
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let outcome = process_parcel_buy(&find, args_for(0), &ctx, &[], 42);
        assert!(
            outcome.after_validate.land_validated,
            "the land half answers"
        );
        assert!(!outcome.admitted, "no money callback, no transfer");
        assert!(outcome.stored.is_none());
        assert_eq!(outcome.after_transfer.amount_debited, 0);

        // A listener that charges stands in for processLandBuy: the money is
        // in the args before the transfer handler's gate reads them, so the
        // priced buy transfers.
        let sold = parcel_for_sale();
        let find = |local_id: i32| (local_id == 1).then(|| sold.clone());
        let listeners: Vec<LandBuyListener> = vec![Box::new(|args: &mut LandBuyArgs| {
            args.economy_validated = true;
            args.amount_debited = args.parcel_price;
        })];
        let outcome = process_parcel_buy(&find, args_for(500), &ctx, &listeners, 42);
        assert!(outcome.admitted);
        let stored = outcome.stored.expect("the transfer stores");
        assert_eq!(stored.owner, buyer());
        assert_eq!(stored.claim_price, 500);
        assert_eq!(stored.claim_date, 42);

        // The listener runs after the validate phase and before the transfer:
        // an ordering that ran the transfer first would see no debit and
        // store nothing here. A listener that validates without charging
        // leaves the priced buy untransferred.
        let priced = parcel_for_sale();
        let find = |local_id: i32| (local_id == 1).then(|| priced.clone());
        let listeners: Vec<LandBuyListener> = vec![Box::new(|args: &mut LandBuyArgs| {
            args.economy_validated = true
        })];
        let outcome = process_parcel_buy(&find, args_for(500), &ctx, &listeners, 42);
        assert!(!outcome.admitted, "validated but not paid");
        assert!(outcome.stored.is_none());
    }

    /// 1831-1836 and 1810-1815: a missing parcel answers nothing in either
    /// phase, and the listener still runs.
    #[test]
    fn a_missing_parcel_answers_nothing() {
        let memberships = memberships_for(None);
        let ctx = open_context(&memberships);
        let find = |_local_id: i32| None::<Parcel>;
        let listeners: Vec<LandBuyListener> = vec![Box::new(|args: &mut LandBuyArgs| {
            args.economy_validated = true;
            args.amount_debited = args.parcel_price;
        })];
        let outcome = process_parcel_buy(&find, args_for(0), &ctx, &listeners, 42);
        assert!(!outcome.after_validate.land_validated);
        assert!(outcome.after_buy.economy_validated, "the money phase runs");
        assert!(
            !outcome.admitted,
            "the money alone does not admit: landValidated stayed false"
        );
        assert!(outcome.stored.is_none(), "the lookup finds nothing");
    }

    // The pin's recorded callbacks: every case in
    // fixtures/land-buy/observations.json, recorded by `cargo xtask
    // land-buy generate` at the row's pin. The money half enters as the
    // recording carries it — the row's "the callback's flags are the
    // inputs" — and the port's land half, gate and stored parcel are
    // compared against the recorded phases and the stored `LandData`.

    /// `fixtures/land-buy/observations.json`, relative to this crate.
    fn fixture_path() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/land-buy/observations.json")
    }

    fn fixture() -> Fixture {
        let text = std::fs::read_to_string(fixture_path()).expect("the fixture reads");
        serde_json::from_str(&text).expect("the fixture parses")
    }

    #[derive(Deserialize)]
    struct Fixture {
        users: Users,
        cases: Vec<Row>,
    }

    #[derive(Deserialize)]
    struct Users {
        #[serde(rename = "estateOwner")]
        estate_owner: String,
        manager: String,
        #[serde(rename = "parcelOwner")]
        parcel_owner: String,
        buyer: String,
    }

    #[derive(Deserialize)]
    struct Row {
        input: Input,
        observed: Observed,
    }

    /// The case fields the replay reads. The seeded parcel (the flags, the
    /// sale price, the authorised buyer, the group) reaches the run through
    /// `observed.before`, which the oracle recorded before the buy, so the
    /// reconstruction starts from the record.
    #[derive(Deserialize)]
    struct Input {
        id: String,
        #[serde(rename = "ownerId")]
        owner_id: Option<String>,
        #[serde(rename = "ownerUserLevel")]
        owner_user_level: i32,
        #[serde(rename = "buyGroupId")]
        buy_group_id: Option<String>,
        #[serde(rename = "final")]
        final_: bool,
        #[serde(rename = "buyGroupOwned")]
        buy_group_owned: bool,
        #[serde(rename = "removeContribution")]
        remove_contribution: bool,
        #[serde(rename = "unknownParcel")]
        unknown_parcel: bool,
        area: i32,
        price: i32,
        #[serde(rename = "allowLandResell")]
        allow_land_resell: bool,
        #[serde(rename = "estateManagers")]
        estate_managers: bool,
        member: bool,
        powers: u64,
        #[serde(rename = "preValidated")]
        pre_validated: bool,
        #[serde(rename = "noPermissionsModule")]
        no_permissions_module: bool,
        settings: Option<Settings>,
    }

    /// The `[Startup]` keys the fold reads, with the oracle's `Settings`
    /// record defaults. The record writes eight keys; the other three do not
    /// move the fold.
    #[derive(Deserialize, Clone)]
    struct Settings {
        #[serde(rename = "serverside_object_permissions")]
        serverside_object_permissions: bool,
        #[serde(rename = "allow_grid_gods")]
        allow_grid_gods: bool,
        #[serde(rename = "region_owner_is_god")]
        region_owner_is_god: bool,
        #[serde(rename = "region_manager_is_god")]
        region_manager_is_god: bool,
        #[serde(rename = "force_grid_gods_only")]
        force_grid_gods_only: bool,
    }

    impl Default for Settings {
        fn default() -> Self {
            Self {
                serverside_object_permissions: true,
                allow_grid_gods: true,
                region_owner_is_god: false,
                region_manager_is_god: false,
                force_grid_gods_only: false,
            }
        }
    }

    /// The five mutable `LandBuyArgs` fields at one recorded phase.
    #[derive(Debug, Deserialize, PartialEq)]
    struct Phase {
        #[serde(rename = "landValidated")]
        land_validated: bool,
        #[serde(rename = "parcelOwnerId")]
        parcel_owner_id: String,
        #[serde(rename = "economyValidated")]
        economy_validated: bool,
        #[serde(rename = "amountDebited")]
        amount_debited: i32,
        #[serde(rename = "transactionId")]
        transaction_id: i32,
    }

    #[derive(Deserialize)]
    struct Observed {
        #[serde(rename = "afterValidate")]
        after_validate: Phase,
        #[serde(rename = "afterBuy")]
        after_buy: Phase,
        #[serde(rename = "afterTransfer")]
        after_transfer: Phase,
        #[serde(rename = "storedLocalId")]
        stored_local_id: i32,
        #[serde(rename = "claimDateUpdated")]
        claim_date_updated: bool,
        before: LandRecord,
        after: Option<LandRecord>,
    }

    /// One `LandData` as the oracle's `Record` wrote it, before and after.
    #[derive(Deserialize)]
    struct LandRecord {
        #[serde(rename = "localId")]
        local_id: i32,
        #[serde(rename = "globalId")]
        global_id: String,
        name: String,
        description: String,
        #[serde(rename = "ownerId")]
        owner_id: String,
        #[serde(rename = "groupId")]
        group_id: String,
        #[serde(rename = "isGroupOwned")]
        is_group_owned: bool,
        flags: u32,
        category: i32,
        status: i32,
        #[serde(rename = "salePrice")]
        sale_price: i32,
        #[serde(rename = "authBuyerId")]
        auth_buyer_id: String,
        #[serde(rename = "claimPrice")]
        claim_price: i32,
        #[serde(rename = "landingType")]
        landing_type: u8,
        #[serde(rename = "userLocation")]
        user_location: [f32; 3],
        #[serde(rename = "userLookAt")]
        user_look_at: [f32; 3],
        #[serde(rename = "musicUrl")]
        music_url: String,
        #[serde(rename = "mediaUrl")]
        media_url: String,
        #[serde(rename = "mediaId")]
        media_id: String,
        #[serde(rename = "mediaAutoScale")]
        media_auto_scale: u8,
        #[serde(rename = "mediaType")]
        media_type: String,
        #[serde(rename = "mediaDescription")]
        media_description: String,
        #[serde(rename = "mediaWidth")]
        media_width: i32,
        #[serde(rename = "mediaHeight")]
        media_height: i32,
        #[serde(rename = "mediaLoop")]
        media_loop: bool,
        #[serde(rename = "obscureMedia")]
        obscure_media: bool,
        #[serde(rename = "obscureMusic")]
        obscure_music: bool,
        #[serde(rename = "passPrice")]
        pass_price: i32,
        #[serde(rename = "passHours")]
        pass_hours: f32,
        dwell: f32,
        #[serde(rename = "snapshotId")]
        snapshot_id: String,
        #[serde(rename = "auctionId")]
        auction_id: u32,
        #[serde(rename = "otherCleanTime")]
        other_clean_time: i32,
        #[serde(rename = "seeAvs")]
        see_avs: bool,
        #[serde(rename = "anyAvSounds")]
        any_av_sounds: bool,
        #[serde(rename = "groupAvSounds")]
        group_av_sounds: bool,
        area: i32,
        #[serde(rename = "simwideArea")]
        simwide_area: i32,
        access: Vec<AccessRecord>,
    }

    #[derive(Deserialize)]
    struct AccessRecord {
        #[serde(rename = "agentId")]
        agent_id: String,
        flags: u32,
        expires: i32,
    }

    fn uuid(text: &str) -> Uuid {
        text.parse()
            .unwrap_or_else(|error| panic!("the fixture's {text} parses: {error}"))
    }

    /// The seeded parcel, rebuilt from the record the oracle took before the
    /// buy. The claim date is the one field the record omits — the pin stamps
    /// the epoch at the transfer (756) and no fixture may pin a wall clock —
    /// so it takes the zero the oracle seeded; the environment and the
    /// bounding box the buy reads and writes none of are neutral.
    fn parcel_from(record: &LandRecord) -> Parcel {
        Parcel {
            id: uuid(&record.global_id),
            local_id: record.local_id,
            owner: uuid(&record.owner_id),
            group: uuid(&record.group_id),
            group_owned: record.is_group_owned,
            name: record.name.clone(),
            description: record.description.clone(),
            area: record.area,
            simwide_area: record.simwide_area,
            auction: record.auction_id,
            category: record.category,
            claim_date: 0,
            claim_price: record.claim_price,
            sale_price: record.sale_price,
            status: record.status,
            flags: record.flags,
            landing_type: record.landing_type,
            media_auto_scale: record.media_auto_scale,
            media_id: uuid(&record.media_id),
            media_url: record.media_url.clone(),
            music_url: Arc::from(record.music_url.as_str()),
            pass_hours: record.pass_hours,
            pass_price: record.pass_price,
            snapshot: uuid(&record.snapshot_id),
            dwell: record.dwell,
            media_type: record.media_type.clone(),
            media_description: record.media_description.clone(),
            media_size: [record.media_width, record.media_height],
            media_loop: record.media_loop,
            obscure_media: record.obscure_media,
            obscure_music: record.obscure_music,
            see_avs: record.see_avs,
            any_av_sounds: record.any_av_sounds,
            group_av_sounds: record.group_av_sounds,
            location: record.user_location,
            look_at: record.user_look_at,
            aabb_min: [0.0; 3],
            aabb_max: [0.0; 3],
            auth_buyer: uuid(&record.auth_buyer_id),
            other_clean_time: record.other_clean_time,
            environment: None,
            environment_version: 0,
            access: record
                .access
                .iter()
                .map(|entry| LandAccess {
                    agent: uuid(&entry.agent_id),
                    flags: entry.flags,
                    expires: entry.expires,
                })
                .collect(),
        }
    }

    /// The region's answers for one case, derived the way the pin's module
    /// derives them. `CanResell` asks about the parcel's owner, so the fold
    /// folds the owner, under the region's mode: the module's rules under
    /// enforcement, the bypass value (`PermissionsModule.cs` 641-643) under
    /// `serverside_object_permissions = false`, and the handler-less
    /// `Scene.Permissions` (911-923) with no module registered — the fold
    /// `frame.rs`'s `apply_parcel_buy` makes.
    struct CaseContext {
        memberships: Box<dyn Fn(Uuid) -> Option<u64>>,
        administrator: bool,
        estate_staff: bool,
    }

    fn context_from(users: &Users, input: &Input, owner: Uuid) -> CaseContext {
        let member = input.member;
        let powers = input.powers;
        // The groups proxy answers the membership for the group the packet
        // buys for, and that group only: `HasGroupPowers` (1878-1882) asks
        // the buy's `groupId`.
        let buy_group = input.buy_group_id.as_deref().map(uuid).unwrap_or_default();
        let memberships = Box::new(move |group: Uuid| -> Option<u64> {
            (member && group == buy_group).then_some(powers)
        });

        let settings = input.settings.clone().unwrap_or_default();
        // Initialise (PermissionsModule.cs 157-168): forced grid gods only
        // also forces grid admins on and drops the two region flags.
        let allow_grid_admins = settings.force_grid_gods_only || settings.allow_grid_gods;
        let region_owner_is_admin = !settings.force_grid_gods_only && settings.region_owner_is_god;
        let region_manager_is_admin =
            !settings.force_grid_gods_only && settings.region_manager_is_god;
        // IsEstateManagerOrOwner (EstateSettings.cs 376-379): CanResell
        // (1873) asks about the parcel's owner.
        let estate_staff = owner == uuid(&users.estate_owner)
            || (input.estate_managers && owner == uuid(&users.manager));
        // IsGridAdministrator (641-660): the oracle scene holds no presence,
        // so the account service answers the owner's level.
        let grid_admin = allow_grid_admins && input.owner_user_level >= 200;
        // IsAdministrator (617-631), asked about the owner.
        let administrator = if input.no_permissions_module {
            true
        } else if settings.serverside_object_permissions {
            !owner.is_nil()
                && ((region_owner_is_admin && owner == uuid(&users.estate_owner))
                    || (region_manager_is_admin && estate_staff)
                    || grid_admin)
        } else {
            !owner.is_nil()
        };

        CaseContext {
            memberships,
            administrator,
            estate_staff,
        }
    }

    /// The `OnLandBuy` listener the recording stands in for: the money
    /// module's `processLandBuy` debit, as the recorded buy phase carries
    /// it. P5.38 subscribes the module; the production list is empty until
    /// then.
    fn debiting_listener(debit: i32) -> LandBuyListener {
        Box::new(move |args: &mut LandBuyArgs| {
            args.amount_debited = debit;
        })
    }

    /// Every fixture case: the port's three phase snapshots, its stored
    /// parcel and its claim-date move are the pin's recorded ones.
    #[test]
    fn every_recorded_case_matches_the_pin() {
        let fixture = fixture();
        assert!(
            fixture.cases.len() >= 31,
            "the fixture carries {} cases",
            fixture.cases.len()
        );
        for row in &fixture.cases {
            check_case(&fixture.users, row);
        }
    }

    fn check_case(users: &Users, row: &Row) {
        let case = &row.input.id;
        let owner = row
            .input
            .owner_id
            .as_deref()
            .map(uuid)
            .unwrap_or_else(|| uuid(&users.parcel_owner));
        let current = parcel_from(&row.observed.before);

        // The fixture's own phase order, which the port's phases mirror: the
        // validate phase debits nothing (the money module's charge runs in
        // OnLandBuy, 1802-1804), and the transfer handler writes no flag
        // (1806-1821 reads the three and stores).
        assert_eq!(
            row.observed.after_validate.amount_debited, 0,
            "{case}: the validate phase debits nothing"
        );
        assert_eq!(
            row.observed.after_buy, row.observed.after_transfer,
            "{case}: the transfer handler writes no flag"
        );

        // The args the packet handler builds (LLClientView.cs 8958-8966,
        // Scene.PacketHandlers.cs 301-313): the nine inputs and the five the
        // `LandBuyArgs` constructor leaves at their defaults. The money
        // half's validate-phase answer and the pre-validated stand-in's mark
        // enter as the recording carries them.
        let args = LandBuyArgs {
            agent_id: uuid(&users.buyer),
            group_id: row
                .input
                .buy_group_id
                .as_deref()
                .map(uuid)
                .unwrap_or_default(),
            final_: row.input.final_,
            group_owned: row.input.buy_group_owned,
            remove_contribution: row.input.remove_contribution,
            parcel_local_id: if row.input.unknown_parcel {
                99
            } else {
                current.local_id
            },
            parcel_area: row.input.area,
            parcel_price: row.input.price,
            authenticated: false,
            economy_validated: row.observed.after_validate.economy_validated,
            land_validated: row.input.pre_validated,
            ..Default::default()
        };

        let derived = context_from(users, &row.input, owner);
        let ctx = BuyContext {
            allow_land_resell: row.input.allow_land_resell,
            estate_staff: derived.estate_staff,
            administrator: derived.administrator,
            memberships: derived.memberships.as_ref(),
        };

        let listeners = vec![debiting_listener(row.observed.after_buy.amount_debited)];
        let now = 1_700_000_000;
        let found = current.clone();
        let find = move |local_id: i32| -> Option<Parcel> {
            (local_id == found.local_id).then(|| found.clone())
        };
        let outcome = process_parcel_buy(&find, args, &ctx, &listeners, now);

        assert_phase(
            &outcome.after_validate,
            &row.observed.after_validate,
            case,
            "after validate",
        );
        assert_phase(
            &outcome.after_buy,
            &row.observed.after_buy,
            case,
            "after buy",
        );
        assert_phase(
            &outcome.after_transfer,
            &row.observed.after_transfer,
            case,
            "after transfer",
        );

        // The transfer stored what the pin stored, and the claim date moved
        // exactly when it did: the pin stamps the epoch at the transfer
        // (756) and the record proves it moved; the port stamps the run's
        // own clock.
        assert_eq!(
            outcome.stored.is_some(),
            row.observed.stored_local_id != -1,
            "{case}: stored"
        );
        assert_eq!(
            outcome.stored.is_some(),
            row.observed.claim_date_updated,
            "{case}: the claim date moved with the store"
        );
        match (&row.observed.after, &outcome.stored) {
            (Some(expected), Some(parcel)) => {
                assert_eq!(
                    parcel.local_id, row.observed.stored_local_id,
                    "{case}: stored local id"
                );
                assert_eq!(parcel.claim_date, now, "{case}: claim date stamped");
                assert_record(expected, parcel, case);
            }
            (None, None) => {}
            (Some(_), None) => panic!("{case}: the pin stored a parcel, the port did not"),
            (None, Some(_)) => panic!("{case}: the port stored a parcel, the pin did not"),
        }
    }

    fn assert_phase(got: &LandBuyArgs, expected: &Phase, case: &str, phase: &str) {
        assert_eq!(
            got.land_validated, expected.land_validated,
            "{case}: {phase} land validated"
        );
        assert_eq!(
            got.parcel_owner_id,
            uuid(&expected.parcel_owner_id),
            "{case}: {phase} parcel owner"
        );
        assert_eq!(
            got.economy_validated, expected.economy_validated,
            "{case}: {phase} economy validated"
        );
        assert_eq!(
            got.amount_debited, expected.amount_debited,
            "{case}: {phase} amount debited"
        );
        assert_eq!(
            got.transaction_id, expected.transaction_id,
            "{case}: {phase} transaction id"
        );
    }

    /// Every field the record covers, compared against the stored parcel.
    fn assert_record(record: &LandRecord, parcel: &Parcel, case: &str) {
        assert_eq!(parcel.id, uuid(&record.global_id), "{case}: id");
        assert_eq!(parcel.local_id, record.local_id, "{case}: local id");
        assert_eq!(parcel.owner, uuid(&record.owner_id), "{case}: owner");
        assert_eq!(parcel.group, uuid(&record.group_id), "{case}: group");
        assert_eq!(
            parcel.group_owned, record.is_group_owned,
            "{case}: group owned"
        );
        assert_eq!(&parcel.name, &record.name, "{case}: name");
        assert_eq!(
            &parcel.description, &record.description,
            "{case}: description"
        );
        assert_eq!(parcel.area, record.area, "{case}: area");
        assert_eq!(
            parcel.simwide_area, record.simwide_area,
            "{case}: simwide area"
        );
        assert_eq!(parcel.auction, record.auction_id, "{case}: auction id");
        assert_eq!(parcel.category, record.category, "{case}: category");
        assert_eq!(parcel.status, record.status, "{case}: status");
        assert_eq!(parcel.sale_price, record.sale_price, "{case}: sale price");
        assert_eq!(
            parcel.auth_buyer,
            uuid(&record.auth_buyer_id),
            "{case}: auth buyer"
        );
        assert_eq!(
            parcel.claim_price, record.claim_price,
            "{case}: claim price"
        );
        assert_eq!(parcel.flags, record.flags, "{case}: flags");
        assert_eq!(
            parcel.landing_type, record.landing_type,
            "{case}: landing type"
        );
        assert_eq!(
            parcel.location, record.user_location,
            "{case}: landing point"
        );
        assert_eq!(parcel.look_at, record.user_look_at, "{case}: look at");
        assert_eq!(
            &*parcel.music_url,
            record.music_url.as_str(),
            "{case}: music url"
        );
        assert_eq!(&parcel.media_url, &record.media_url, "{case}: media url");
        assert_eq!(parcel.media_id, uuid(&record.media_id), "{case}: media id");
        assert_eq!(
            parcel.media_auto_scale, record.media_auto_scale,
            "{case}: media auto scale"
        );
        assert_eq!(&parcel.media_type, &record.media_type, "{case}: media type");
        assert_eq!(
            &parcel.media_description, &record.media_description,
            "{case}: media description"
        );
        assert_eq!(
            parcel.media_size,
            [record.media_width, record.media_height],
            "{case}: media size"
        );
        assert_eq!(parcel.media_loop, record.media_loop, "{case}: media loop");
        assert_eq!(
            parcel.obscure_media, record.obscure_media,
            "{case}: obscure media"
        );
        assert_eq!(
            parcel.obscure_music, record.obscure_music,
            "{case}: obscure music"
        );
        assert_eq!(parcel.pass_price, record.pass_price, "{case}: pass price");
        assert_eq!(parcel.pass_hours, record.pass_hours, "{case}: pass hours");
        assert_eq!(parcel.dwell, record.dwell, "{case}: dwell");
        assert_eq!(
            parcel.snapshot,
            uuid(&record.snapshot_id),
            "{case}: snapshot"
        );
        assert_eq!(
            parcel.other_clean_time, record.other_clean_time,
            "{case}: other clean time"
        );
        assert_eq!(parcel.see_avs, record.see_avs, "{case}: see avs");
        assert_eq!(
            parcel.any_av_sounds, record.any_av_sounds,
            "{case}: any av sounds"
        );
        assert_eq!(
            parcel.group_av_sounds, record.group_av_sounds,
            "{case}: group av sounds"
        );
        assert_eq!(
            parcel.access.len(),
            record.access.len(),
            "{case}: access count"
        );
        for (got, expected) in parcel.access.iter().zip(&record.access) {
            assert_eq!(got.agent, uuid(&expected.agent_id), "{case}: access agent");
            assert_eq!(got.flags, expected.flags, "{case}: access flags");
            assert_eq!(got.expires, expected.expires, "{case}: access expires");
        }
    }
}
