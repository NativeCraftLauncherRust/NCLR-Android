//! Server-side control of a player's open villager trade: whether it can be cycled and the cycle
//! itself, for mods that reroll offers while the villager keeps its profession and level.
use crate::PlayerRef;

/// Server-side trade cycling for a player's open villager trade, reached through
/// [`crate::ServerHost`].
///
/// The player may be the host of a LAN world or a guest; either way the calls find their open
/// trade. Both return false when `player` is stale or unavailable, has no open trade, or trades
/// with a mob that is not a live villager with a job site, or once the trade has gained
/// experience (`xp > 0`). `can_cycle_trades` only reads; `cycle_trades` regenerates the offers
/// for the trade's profession, level, variant and origin, keeps the villager's level and
/// experience, and refreshes the open trade for the player.
pub trait TradeCycling {
    /// Side: server.
    /// Whether `player`'s open villager trade may be cycled now: the trading mob is a live
    /// villager with a JOB_SITE memory (not a wandering trader or another mob), the trade has
    /// gained no experience (`xp <= 0`), and the player has an open host or LAN trade with it.
    /// Read-only: changes nothing and draws no random numbers.
    fn can_cycle_trades(&self, player: PlayerRef) -> bool;
    /// Side: server.
    /// Regenerates the offers of `player`'s open villager trade as vanilla's
    /// `Merchant.setOffers(null)` would, keeping the villager's profession, level, variant and
    /// experience, and refreshes the open trade: a LAN guest is sent the new offers and slots, and
    /// the host's open screen is updated. Returns false, changing nothing, where
    /// [`Self::can_cycle_trades`] is false.
    fn cycle_trades(&mut self, player: PlayerRef) -> bool;
}
