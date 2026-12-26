//! Cycling a villager's open trade for native server mods: the server side of
//! `mod_api::TradeCycling` (`ServerHost::can_cycle_trades` / `cycle_trades`).
//!
//! A mod asks whether the player's open trading screen is with a live villager
//! that still has its job site and has gained no experience (`xp <= 0`), then
//! rerolls the offers of the current level. Vanilla's `setOffers(null)` +
//! `getOffers()` rolls the level's trade set from the world's `RandomSequences`
//! (`Villager.updateTrades` / `AbstractVillager.addOffersFromTradeSet`); this
//! module does the same and puts the new offers into the live session, so the
//! screen the player is looking at refreshes without being reopened: a LAN
//! guest is sent the new offers and slots, and the host's own open window in
//! `Game::station` is updated in place.
//!
//! Two places hold an open trade:
//! - a LAN guest's screen (the integrated server's owner trades as its
//!   connection, so single player is here too) in `lan.play[conn].merchant`;
//! - the host player's own screen, opened on this game, in `Game::station`.
//! Both are found for a current `PlayerRef` (`player_handle_read`); a stale or
//! unknown handle, a player with no open trade, or a trade whose mob or
//! session does not qualify reads as "cannot cycle".
use super::Game;
use horizon_client::mobs::Species;
use horizon_client::merchant::{self, MerchantOffer};
use mod_api::PlayerRef;

/// The open trading screen a cycle would replace, with what the new offers are
/// rolled from. Built by a read-only pass over the live session.
struct CycleTarget {
    /// The LAN guest's connection; `None` for the host player's own window.
    conn: Option<u32>,
    /// The trade set of the session's profession and level.
    set: String,
    /// The session's villager type (`minecraft:plains`, ...).
    variant: String,
    /// The merchant's position for the trade context's origin.
    origin: [f64; 3],
}

/// Puts freshly rolled `offers` into a live session: the menu's selection hint
/// (and the active offer and predicted experience it points at) stay inside
/// the new list, the trading player's special prices are recomputed, and the
/// refresh event is queued for whoever applies the session.
fn refresh_session(session: &mut merchant::Session, offers: Vec<MerchantOffer>) {
    session.offers = offers;
    session.selection_hint = session
        .selection_hint
        .min(session.offers.len().saturating_sub(1));
    // The active offer and the predicted experience indexed the old list.
    session.active = None;
    session.future_xp = 0;
    session.update_special_prices();
    session.events.push(merchant::Event::OffersRefreshed);
}

impl Game<'_> {
    /// The host player's UUID, when this server has a local host (the single
    /// player / LAN world's owner); a dedicated server has none.
    fn host_player_uuid(&self) -> Option<u128> {
        self.level
            .player_uuid
            .map(horizon_client::lan::playerdata::ints_uuid)
    }

    /// The validated open trade for `player`, or None when there is nothing to
    /// cycle. Read-only: no random draw and no write.
    ///
    /// A LAN guest's trade is found by their UUID among the play states with an
    /// open merchant; the host's own trade is `self.station`'s merchant when
    /// `player` names the local host. The trading mob must be a live,
    /// unremoved villager with its JOB_SITE memory (`extra.home`), the session
    /// must be a villager's (not a wandering trader's), no experience may have
    /// been gained yet (`xp <= 0`).
    fn trade_cycling_target(&self, player: PlayerRef) -> Option<CycleTarget> {
        // Trade cycling is the server's: a client's screen is a copy, and its
        // station has no trading mob to validate.
        if !self.is_logical_server() {
            return None;
        }
        // Reject a stale or unknown handle before reading anything about it.
        self.player_handle_read(player)?;
        let uuid = player.uuid();
        if let Some(host) = self.lan.as_ref() {
            for (conn, play) in &host.play {
                let Some(gm) = play.merchant.as_ref() else {
                    continue;
                };
                if host.hub.guest(*conn).is_none_or(|guest| guest.uuid != uuid) {
                    continue;
                }
                return self.trade_cycling_target_for(Some(*conn), &gm.merchant);
            }
        }
        if self.host_player_uuid() == Some(uuid)
            && let Some(state) = self.station.as_ref().and_then(|s| s.merchant.as_deref())
        {
            return self.trade_cycling_target_for(None, state);
        }
        None
    }

    /// Validates one open `MerchantState` (the guest's or the host's) and takes
    /// the trade set its offers come from. None, changing nothing, for a
    /// wandering trader, another species, a dead or removed mob, a villager
    /// without its job site, experience already earned, or a session whose
    /// profession and level have no trade set.
    fn trade_cycling_target_for(
        &self,
        conn: Option<u32>,
        state: &super::trading::MerchantState,
    ) -> Option<CycleTarget> {
        let mob = state.mob.and_then(|id| {
            self.mobs
                .iter()
                .find(|m| m.id == id && !m.removed)
        })?;
        // A wandering trader has offers but no job site and cannot be cycled;
        // a dead (or removed) villager closes its screen and cannot either.
        if !mob.alive() || mob.species() != Species::Villager || mob.extra.home.is_none() {
            return None;
        }
        let session = &state.session;
        // `session.villager` is false for a wandering trader; `xp > 0` means the
        // villager has been traded with, so its offers are no longer the
        // untouched first roll.
        if !session.villager || session.xp > 0 {
            return None;
        }
        // `AbstractVillager.getOffers`'s trade set for the session's profession
        // and level. A session with no set (a nitwit, an unknown profession) has
        // nothing to roll, as vanilla's `getOffers` would roll nothing.
        let set = self
            .stations()
            .trades
            .set_for(&session.profession, session.level);
        Some(CycleTarget {
            conn,
            set,
            variant: session.variant.clone(),
            origin: session.origin,
        })
    }

    /// `TradeCycling::can_cycle_trades`: whether `player` has an open villager
    /// trade that may be cycled now. Read-only: draws no random and writes
    /// nothing.
    pub(super) fn can_cycle_trades(&self, player: PlayerRef) -> bool {
        self.trade_cycling_target(player).is_some()
    }

    /// `TradeCycling::cycle_trades`: rerolls `player`'s open trade's current
    /// level offers as vanilla's `setOffers(null)` + `getOffers()` does (the
    /// trade set's world random sequence is drawn), then updates the live
    /// session and refreshes the open screen. The session's experience, level,
    /// profession and villager type are kept; the merchant's own random is not
    /// drawn. False, changing nothing, wherever [`Self::can_cycle_trades`] is
    /// false.
    pub(super) fn cycle_trades(&mut self, player: PlayerRef) -> bool {
        let Some(target) = self.trade_cycling_target(player) else {
            return false;
        };
        let offers = self.offers_from_set(&target.set, &target.variant, target.origin);
        match target.conn {
            // A LAN guest's screen: the edit runs through their merchant menu,
            // which resends the offers (and content) to their client. The
            // OffersRefreshed event is what makes the resend mandatory even if
            // the new offers happened to equal the old.
            Some(conn) => {
                let mut applied = false;
                let sent = self.lan_trade_edit(conn, |session| {
                    refresh_session(session, offers);
                    applied = true;
                });
                sent && applied
            }
            // The host's own window: the station's live session is what the
            // screen draws; no packet is sent.
            None => self.refresh_host_merchant(offers),
        }
    }

    /// Replaces the open host merchant's offers in `self.station` and keeps its
    /// list view inside the new offers. The station's result slot belonged to
    /// the old offers and is cleared: the menu recomputes it from the payment
    /// slots and the new offers on the next click. The mob's persisted offers
    /// follow when the screen closes, as a guest's do.
    fn refresh_host_merchant(&mut self, offers: Vec<MerchantOffer>) -> bool {
        let Some(station) = self.station.as_mut() else {
            return false;
        };
        let Some(state) = station.merchant.as_mut() else {
            return false;
        };
        refresh_session(&mut state.session, offers);
        let len = state.session.offers.len();
        // The scroller's furthest position shows the last seven offers.
        state.scroll = state.scroll.min(len.saturating_sub(7));
        // A focused button past the new list's end is a hidden, inactive one.
        if state.focused.is_some_and(|row| row + state.scroll >= len) {
            state.focused = None;
        }
        station.result = None;
        let mob = state.mob;
        let new_offers = state.session.offers.clone();
        // 2da1c007: the mob owns the live offers even while a merchant menu is
        // open (merchant_sync_out commits every menu update to it). Keep the
        // same invariant here: a save or a crash during the open screen sees
        // the cycled offers, and closing the screen does not restore the old.
        if let Some(mob) = mob
            && let Some(m) = self.mobs.iter_mut().find(|m| m.id == mob)
            && let Some(trade) = m.extra.trade.as_mut()
        {
            trade.offers = new_offers;
        }
        true
    }
}

impl mod_api::TradeCycling for Game<'_> {
    fn can_cycle_trades(&self, player: PlayerRef) -> bool {
        Game::can_cycle_trades(self, player)
    }

    fn cycle_trades(&mut self, player: PlayerRef) -> bool {
        Game::cycle_trades(self, player)
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_entity_refs::tests::with_game;
    use super::super::native_guest_turn_tests::place_host;
    use super::super::native_merchant_refs::tests::{offer, spawn};
    use super::super::integrated::tests::install_serving;
    use super::super::lan_trading::tests::open_trade;
    use super::*;
    use horizon_client::lan::Out;
    use horizon_client::mobs::villager::ProfessionState;
    use horizon_client::merchant::Trader;
    use horizon_protocol::packets::play::{self, Clientbound as C};
    use mod_api::{EntityRef, WorldEpoch};
    use std::sync::mpsc::Receiver;

    /// The host player is entity and UUID 99 (`place_host`), trading with the
    /// farmer mob 40, whose job site is set and whose offers are one rolled
    /// trade. The open screen lives in `Game::station`.
    fn open_host_trade(game: &mut Game<'_>) -> PlayerRef {
        place_host(game);
        let _villager = spawn(game, 40, "minecraft:villager");
        game.mobs[0].extra.profession = ProfessionState::from_index(5);
        game.mobs[0].extra.home = Some([0, 64, 0]);
        game.mobs[0].extra.trade = Some(Box::new(Trader {
            offers: vec![offer("minecraft:wheat", "minecraft:emerald")],
            ..Trader::default()
        }));
        assert!(game.interact_trader(0, "minecraft:air").unwrap());
        game.player(99).expect("host player")
    }

    /// The `MerchantOffers` packets a guest was sent since the last call.
    fn sent_merchant_offers(rx: &Receiver<Out>) -> Vec<play::MerchantOffers> {
        let mut out = Vec::new();
        for sent in rx.try_iter() {
            let bodies = match sent {
                Out::Packet(body) => vec![body],
                Out::Packets(bodies) => bodies,
                _ => Vec::new(),
            };
            for body in bodies {
                let mut reader = horizon_protocol::buf::Reader::new(&body);
                let Ok(id) = reader.varint() else { continue };
                if let Ok(C::MerchantOffers(packet)) = C::decode(id, reader.rest()) {
                    out.push(packet);
                }
            }
        }
        out
    }

    /// The open session of the host's window.
    fn host_session<'g>(game: &'g Game<'_>) -> &'g merchant::Session {
        &*game
            .station
            .as_ref()
            .expect("open host merchant")
            .merchant
            .as_ref()
            .expect("merchant state")
            .session
    }

    /// The open session of guest conn 12's trade.
    fn guest_session<'g>(game: &'g mut Game<'_>) -> &'g mut merchant::Session {
        &mut *game
            .lan
            .as_mut()
            .unwrap()
            .play
            .get_mut(&12)
            .unwrap()
            .merchant
            .as_mut()
            .unwrap()
            .merchant
            .session
    }

    /// The host's open trade is rolled again in place: the live session gets new
    /// offers for the same profession/level/variant while its level and
    /// experience stay; the screen's list view stays inside the new offers, and
    /// closing the screen writes the new offers to the mob. `can_cycle_trades`
    /// draws nothing and changes nothing.
    #[test]
    #[ignore = "daily"]
    fn cycling_the_host_trade_rolls_new_offers_for_the_open_screen() {
        with_game(|game| {
            let _serving = install_serving(game, false);
            let player = open_host_trade(game);
            let old = host_session(game).offers.clone();
            // 2da1c007: `startTrading` commits the live session to the mob even
            // while the menu is open; the mob's copy equals the session's.
            assert_eq!(
                game.mobs[0].extra.trade.as_ref().unwrap().offers,
                old
            );
            let before = game.rand_sequences.to_nbt();
            assert!(game.can_cycle_trades(player), "an untraded farmer's trade");
            assert_eq!(
                game.rand_sequences.to_nbt(),
                before,
                "asking draws no random sequence"
            );
            assert_eq!(host_session(game).offers, old, "asking changes nothing");
            {
                let state = game
                    .station
                    .as_mut()
                    .unwrap()
                    .merchant
                    .as_mut()
                    .unwrap();
                state.scroll = 9;
                state.focused = Some(6);
            }

            assert!(game.cycle_trades(player));
            let new = host_session(game).offers.clone();
            assert!(!new.is_empty(), "the farmer's level 1 set rolled offers");
            assert_ne!(new, old, "the open trade was rolled again");
            let session = host_session(game);
            assert_eq!(
                (session.level, session.xp),
                (1, 0),
                "level and experience are kept"
            );
            assert_eq!(session.profession, "minecraft:farmer");
            assert_eq!(session.variant, "minecraft:plains");
            assert_eq!(
                session.offers, new,
                "the screen draws the new offers in place"
            );
            assert!(
                session.events.contains(&merchant::Event::OffersRefreshed),
                "the refresh event is queued"
            );
            let state = game.station.as_ref().unwrap().merchant.as_ref().unwrap();
            assert!(
                state.scroll <= new.len().saturating_sub(7),
                "the list is not scrolled past its last page"
            );
            assert!(
                state.focused.is_none_or(|row| row + state.scroll < new.len()),
                "focus stays on a visible offer button"
            );
            assert!(
                game.station.as_ref().unwrap().result.is_none(),
                "the old offers' result is cleared"
            );
            // 2da1c007: the mob owns the live offers while the menu is open.
            assert_eq!(
                game.mobs[0].extra.trade.as_ref().unwrap().offers,
                new,
                "the mob's live offers are the cycled offers"
            );
            game.close_container();
            let trade = game.mobs[0].extra.trade.as_ref().unwrap();
            assert_eq!(trade.offers, new);
            assert_eq!(trade.xp, 0);
            assert!(game.station.is_none());
        });
    }

    /// A LAN guest's open trade is rolled again through their merchant menu:
    /// the guest is sent the new offers and the session keeps its level and
    /// experience; the client's sent copy is the new list.
    #[test]
    #[ignore = "daily"]
    fn cycling_the_guests_trade_resends_the_new_offers() {
        with_game(|game| {
            let (_villager, rx, old_offer) = open_trade(game, 2);
            game.mobs[0].extra.home = Some([0, 64, 0]);
            let player = game.player(12).unwrap();
            let old = vec![old_offer.clone()];
            assert_eq!(game.lan_trade_session(12).unwrap().offers, old);
            let before = game.rand_sequences.to_nbt();
            assert!(game.can_cycle_trades(player), "an untraded farmer's trade");
            assert_eq!(
                game.rand_sequences.to_nbt(),
                before,
                "asking draws no random sequence"
            );
            assert_eq!(game.lan_trade_session(12).unwrap().offers, old);
            assert!(
                sent_merchant_offers(&rx).is_empty(),
                "asking sends no packet"
            );

            assert!(game.cycle_trades(player));
            let new = game.lan_trade_session(12).unwrap().offers.clone();
            assert!(!new.is_empty(), "the farmer's level 2 set rolled offers");
            assert_ne!(new, old, "the open trade was rolled again");
            let session = game.lan_trade_session(12).unwrap();
            assert_eq!(
                (session.level, session.xp),
                (2, 0),
                "level and experience are kept"
            );
            assert_eq!(session.profession, "minecraft:farmer");
            assert_eq!(session.variant, "minecraft:plains");
            // The guest's client was sent the new list, and the menu kept it.
            let sent = sent_merchant_offers(&rx);
            assert_eq!(sent.len(), 1, "the guest is sent the offers again");
            assert_eq!(sent[0].level, 2);
            assert_eq!(sent[0].xp, 0);
            assert_eq!(
                sent[0].offers.len(),
                new.len(),
                "the packet carries the new offers"
            );
            let gm = game.lan.as_ref().unwrap().play[&12]
                .merchant
                .as_ref()
                .unwrap();
            assert_eq!(gm.sent, new);
            // 2da1c007: the mob owns the live offers while the guest's menu is open.
            assert_eq!(
                game.mobs[0].extra.trade.as_ref().unwrap().offers,
                new,
                "the mob's live offers are the cycled offers"
            );
            let mut gm = game
                .lan
                .as_mut()
                .unwrap()
                .play
                .get_mut(&12)
                .unwrap()
                .merchant
                .take()
                .unwrap();
            game.merchant_closed(&mut gm.merchant);
            assert_eq!(game.mobs[0].extra.trade.as_ref().unwrap().offers, new);
        });
    }

    /// Every precondition the trait documents is checked, read-only, and a
    /// refused cycle leaves the open trade (and the guest's client) untouched.
    #[test]
    #[ignore = "daily"]
    fn cycling_refuses_trades_that_do_not_qualify() {
        with_game(|game| {
            let (_villager, rx, first) = open_trade(game, 1);
            game.mobs[0].extra.home = Some([0, 64, 0]);
            let initial = vec![first.clone()];
            let player = game.player(12).unwrap();
            assert!(game.can_cycle_trades(player));
            let _ = sent_merchant_offers(&rx);

            // The trade has earned experience: it is no longer the first roll.
            guest_session(game).xp = 1;
            assert!(!game.can_cycle_trades(player));
            assert!(!game.cycle_trades(player));
            assert_eq!(game.lan_trade_session(12).unwrap().offers, initial);
            assert_eq!(game.lan_trade_session(12).unwrap().xp, 1);

            // No JOB_SITE memory.
            guest_session(game).xp = 0;
            game.mobs[0].extra.home = None;
            assert!(!game.can_cycle_trades(player), "no job site");
            assert!(!game.cycle_trades(player));
            assert_eq!(game.lan_trade_session(12).unwrap().offers, initial);

            // A dead or removed trading mob.
            game.mobs[0].extra.home = Some([0, 64, 0]);
            let health = game.mobs[0].health;
            game.mobs[0].health = 0.0;
            assert!(!game.can_cycle_trades(player), "dead villager");
            assert!(!game.cycle_trades(player));
            game.mobs[0].health = health;
            game.mobs[0].removed = true;
            assert!(!game.can_cycle_trades(player), "removed villager");
            assert!(!game.cycle_trades(player));
            game.mobs[0].removed = false;

            // A wandering-trader session even on a villager mob's screen.
            guest_session(game).villager = false;
            assert!(!game.can_cycle_trades(player), "wandering trader session");
            assert!(!game.cycle_trades(player));
            guest_session(game).villager = true;
            assert!(game.can_cycle_trades(player), "restored");

            // Stale and unknown handles: an expired world epoch, another UUID.
            let epoch = player.entity().epoch();
            let stale = mod_api::__private::game::player_ref(
                EntityRef::new(WorldEpoch::new(epoch.get() + 1), player.entity().id()),
                player.uuid(),
            );
            let stranger =
                mod_api::__private::game::player_ref(player.entity(), player.uuid() ^ 1);
            for bad in [stale, stranger] {
                assert!(!game.can_cycle_trades(bad));
                assert!(!game.cycle_trades(bad));
            }

            // No open trade at all.
            let gm = game.lan.as_mut().unwrap().play.get_mut(&12).unwrap()
                .merchant.take();
            assert!(!game.can_cycle_trades(player), "no open trade");
            assert!(!game.cycle_trades(player));
            game.lan.as_mut().unwrap().play.get_mut(&12).unwrap().merchant = gm;
            assert!(game.can_cycle_trades(player), "restored");

            assert!(
                sent_merchant_offers(&rx).is_empty(),
                "refused cycles send nothing"
            );
        });
    }

    /// A wandering trader's open screen cannot be cycled, nor can a villager
    /// whose session is a trader's; both are host windows with `self.station`.
    #[test]
    #[ignore = "daily"]
    fn cycling_refuses_wandering_traders() {
        with_game(|game| {
            let _serving = install_serving(game, false);
            place_host(game);
            let _trader = spawn(game, 41, "minecraft:wandering_trader");
            game.mobs[0].extra.home = Some([0, 64, 0]);
            game.mobs[0].extra.trade = Some(Box::new(Trader {
                offers: vec![offer("minecraft:emerald", "minecraft:diamond")],
                ..Trader::default()
            }));
            assert!(game.interact_trader(0, "minecraft:air").unwrap());
            let player = game.player(99).unwrap();
            let old = host_session(game).offers.clone();
            assert!(!host_session(game).villager);
            assert!(!game.can_cycle_trades(player), "a wandering trader");
            assert!(!game.cycle_trades(player));
            assert_eq!(host_session(game).offers, old);

            // A villager mob open with a trader's session is not a villager's
            // trade either (the session's `villager` flag, not just the mob).
            game.close_container();
            let _villager = spawn(game, 40, "minecraft:villager");
            let index = game.mobs.iter().position(|m| m.id == 40).unwrap();
            game.mobs[index].extra.profession = ProfessionState::from_index(5);
            game.mobs[index].extra.home = Some([0, 64, 0]);
            game.mobs[index].extra.trade = Some(Box::new(Trader {
                offers: vec![offer("minecraft:wheat", "minecraft:emerald")],
                ..Trader::default()
            }));
            assert!(game.interact_trader(index, "minecraft:air").unwrap());
            {
                let state = game.station.as_mut().unwrap().merchant.as_mut().unwrap();
                state.session.villager = false;
            }
            let old = host_session(game).offers.clone();
            assert!(!game.can_cycle_trades(player), "trader session on a villager");
            assert!(!game.cycle_trades(player));
            assert_eq!(host_session(game).offers, old);
        });
    }

    /// The host's open trade is only the host's: another player's handle does
    /// not reach it, and a `PlayerRef` whose UUID is not the host's finds no
    /// trade even while `self.station` is open.
    #[test]
    #[ignore = "daily"]
    fn the_host_trade_belongs_to_the_host_player_only() {
        with_game(|game| {
            let _serving = install_serving(game, false);
            let player = open_host_trade(game);
            let old = host_session(game).offers.clone();
            let guard = mod_api::__private::game::player_ref(
                player.entity(),
                player.uuid() ^ 1,
            );
            assert!(!game.can_cycle_trades(guard));
            assert!(!game.cycle_trades(guard));
            assert_eq!(host_session(game).offers, old);
            // A guest handle (another player) does not reach the host window.
            let guest = mod_api::__private::game::player_ref(
                EntityRef::new(player.entity().epoch(), 12),
                12,
            );
            assert!(!game.can_cycle_trades(guest));
            assert!(!game.cycle_trades(guest));
            assert_eq!(host_session(game).offers, old);
            assert!(game.can_cycle_trades(player));
        });
    }

    /// The trait sends the same calls through the `ServerHost` supertrait a mod
    /// sees: a `&mut dyn ServerHost` reaches the host player's open trade.
    #[test]
    #[ignore = "daily"]
    fn a_mod_reaches_cycling_through_the_server_host() {
        with_game(|game| {
            let _serving = install_serving(game, false);
            let player = open_host_trade(game);
            let old = host_session(game).offers.clone();
            let host: &mut dyn mod_api::ServerHost = game;
            assert!(host.can_cycle_trades(player));
            assert!(host.cycle_trades(player));
            assert_ne!(host_session(game).offers, old);
        });
    }

    /// A guest's open trade is serviced while the guest's client is sent new
    /// packets, and a non-host guest UUID never reaches the host's window.
    #[test]
    #[ignore = "daily"]
    fn cycling_targets_the_player_with_the_open_trade() {
        with_game(|game| {
            let (_villager, _rx, _first) = open_trade(game, 1);
            game.mobs[0].extra.home = Some([0, 64, 0]);
            let player = game.player(12).unwrap();
            // The host's UUID is not set in this world: no host trade exists.
            let stranger = mod_api::__private::game::player_ref(
                player.entity(),
                u128::from(99u32),
            );
            assert!(!game.can_cycle_trades(stranger));
            assert!(!game.cycle_trades(stranger));
            assert!(game.can_cycle_trades(player));
            assert!(game.cycle_trades(player));
        });
    }
}
