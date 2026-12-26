//! A player's food and experience for native server mods, through a
//! `PlayerRef` (docs/modding/src/how-to/native-mods.md): the `FoodData` reads and writes the
//! handle's `food()` doesn't give (its rules among them), and the experience
//! give an orb hands over (Mending first). Reads return None for a
//! stale handle or a player who isn't online here, as `food()` does. Writes
//! return false for those, for a dead player, and, inside another player's
//! turn, for anyone but that player. What changes reaches the player's client as any
//! change to their food or experience does.
use super::Game;
use horizon_client::entities::Experience;
use mod_api::{PlayerExperience, PlayerRef};

/// The world's copy of the mod API's `rules`, field by field. Both types carry the same five
/// fields; whether the values are in range is [`horizon_world::food::FoodRules::is_valid`]'s.
fn world_food_rules(rules: mod_api::FoodRules) -> horizon_world::food::FoodRules {
    horizon_world::food::FoodRules {
        max_level: rules.max_level,
        sprint_threshold: rules.sprint_threshold,
        saturated_regen_min_food: rules.saturated_regen_min_food,
        natural_regen_min_food: rules.natural_regen_min_food,
        peaceful_saturation_cap: rules.peaceful_saturation_cap,
    }
}

/// The mod API's copy of the world's `rules`, field by field.
fn api_food_rules(rules: horizon_world::food::FoodRules) -> mod_api::FoodRules {
    mod_api::FoodRules {
        max_level: rules.max_level,
        sprint_threshold: rules.sprint_threshold,
        saturated_regen_min_food: rules.saturated_regen_min_food,
        natural_regen_min_food: rules.natural_regen_min_food,
        peaceful_saturation_cap: rules.peaceful_saturation_cap,
    }
}

impl Game<'_> {
    /// Whether `player` still names the same player on this server.
    fn native_player_valid(&self, player: PlayerRef) -> bool {
        self.player_handle_read(player).is_some()
    }
    /// Runs `f` with `player`'s state in place, when the handle is current
    /// and they are alive (`native_as_player`).
    fn native_player_write(&mut self, player: PlayerRef, f: impl FnOnce(&mut Self)) -> bool {
        self.native_player_valid(player) && self.native_as_player_handle(player, f)
    }
    /// The acting player's food data, inside `native_player_write`.
    fn native_food_mut(&mut self) -> Option<&mut horizon_world::food::FoodData> {
        self.player.as_mut().map(|p| &mut p.health.food)
    }

    /// The player's food rules (`PlayerRef::food_rules`), for both sides: the acting body's
    /// `FoodData.rules` (on a client, the local player's synced copy) or the guest's record.
    /// A player never given rules answers the vanilla defaults (20, 6.0, 20, 18, 20.0). None
    /// for a stale or unavailable player, and until a guest's body exists, as `player_food`.
    pub(super) fn player_food_rules(&self, player: PlayerRef) -> Option<mod_api::FoodRules> {
        let read = self.player_read_both(player)?;
        Some(api_food_rules(read.food_rules()?))
    }
    /// Sets the player's food rules (`PlayerRef::set_food_rules`): eating clamps the food level
    /// to `max_level`, `needs_food`, `has_enough_food` and the regeneration thresholds follow
    /// the rules, and the rules persist with the player. The current food level and saturation
    /// are left as they are (never clamped to new rules), and a rules-only change fires no
    /// `food_level_changed` hook. Server only: a guest's rules reach their client through the
    /// engine's `horizon:food_rules` sync, not this call. False, changing nothing, for a stale
    /// or unavailable player, a dead player, and invalid rules (`FoodRules::is_valid`:
    /// `max_level` 1..=20, `sprint_threshold` and `peaceful_saturation_cap` finite and 0..=20,
    /// the regeneration minimums 0..=20; a threshold above `max_level` is valid and simply
    /// disables that path).
    pub(super) fn player_set_food_rules(
        &mut self,
        player: PlayerRef,
        rules: mod_api::FoodRules,
    ) -> bool {
        let rules = world_food_rules(rules);
        if !rules.is_valid() {
            return false;
        }
        // The native write path: the acting body, or the guest's turn, whose body carries
        // `Guest.food_rules` in and copies the rules written here back to the record on leave.
        self.native_player_write(player, |game| {
            if let Some(food) = game.native_food_mut() {
                food.rules = rules;
            }
        })
    }
    /// `FoodData.needsFood` under the player's rules: the food level is below `max_level`
    /// (vanilla 20). A parked guest's food level and rules live on its record, not its body,
    /// so both are read through the handle rather than `FoodData::needs_food`.
    pub(super) fn player_needs_food(&self, player: PlayerRef) -> Option<bool> {
        let read = self.player_read_both(player)?;
        Some(read.food()?.level < read.food_rules()?.max_level)
    }
    /// `FoodData.hasEnoughFood` under the player's rules: the food level is above
    /// `sprint_threshold` (vanilla 6.0), enough to sprint. Read as `player_needs_food` does.
    pub(super) fn player_has_enough_food(&self, player: PlayerRef) -> Option<bool> {
        let read = self.player_read_both(player)?;
        Some(read.food()?.level as f32 > read.food_rules()?.sprint_threshold)
    }
    /// `Player.canEat(always)`: an invulnerable player (creative), `always`
    /// (food that can always be eaten) or a food level below the player's `max_level`
    /// (`player_needs_food`, vanilla 20).
    pub(super) fn player_can_eat(&self, player: PlayerRef, always: bool) -> Option<bool> {
        let invulnerable = self.player_abilities(player)?.invulnerable;
        Some(invulnerable || always || self.player_needs_food(player)?)
    }
    /// `FoodData.eat(nutrition, saturationModifier)` under the player's rules: adds
    /// `nutrition` to the food level (clamped to 0 to `max_level`, vanilla 20) and
    /// `nutrition * modifier * 2` to the saturation, which stays at most the food level.
    /// A guest's body carries their `Guest.food_rules` for the turn (`turns::enter_guest_at`).
    pub(super) fn player_feed(
        &mut self,
        player: PlayerRef,
        nutrition: i32,
        saturation_modifier: f32,
    ) -> bool {
        self.native_player_write(player, |game| {
            if let Some(food) = game.native_food_mut() {
                food.eat(nutrition, saturation_modifier);
            }
        })
    }
    /// `Player.causeFoodExhaustion`: adds exhaustion (at most 40), as
    /// sprinting or jumping does. An invulnerable player (creative) or a
    /// spectator gets none, and the call still returns true.
    pub(super) fn player_add_exhaustion(&mut self, player: PlayerRef, amount: f32) -> bool {
        self.native_player_write(player, |game| {
            if let Some(p) = game.player.as_mut() {
                p.cause_food_exhaustion(amount);
            }
        })
    }
    /// `FoodData.setFoodLevel`: sets the food level as it is, unclamped,
    /// as vanilla does.
    pub(super) fn player_set_food_level(&mut self, player: PlayerRef, level: i32) -> bool {
        self.native_player_write(player, |game| {
            if let Some(food) = game.native_food_mut() {
                food.food = level;
            }
        })
    }
    /// `FoodData.setSaturation`: sets the saturation as it is, unclamped.
    pub(super) fn player_set_saturation(&mut self, player: PlayerRef, saturation: f32) -> bool {
        self.native_player_write(player, |game| {
            if let Some(food) = game.native_food_mut() {
                food.saturation = saturation;
            }
        })
    }
    /// Sets the exhaustion as it is (Paper's `HumanEntity#setExhaustion`;
    /// vanilla's `FoodData` only adds to it).
    pub(super) fn player_set_exhaustion(&mut self, player: PlayerRef, exhaustion: f32) -> bool {
        self.native_player_write(player, |game| {
            if let Some(food) = game.native_food_mut() {
                food.exhaustion = exhaustion;
            }
        })
    }

    /// `Player.experienceLevel`, `experienceProgress` and `totalExperience`.
    pub(super) fn player_experience(&self, player: PlayerRef) -> Option<PlayerExperience> {
        Some(match self.player_read_both(player)? {
            super::native_server::PlayerRead::Guest(g) => {
                PlayerExperience::from(mod_api::__private::built::PlayerExperience {
                    level: g.xp_level,
                    progress: g.xp_progress,
                    total: g.xp_total,
                })
            }
            super::native_server::PlayerRead::Acting { .. } => {
                PlayerExperience::from(mod_api::__private::built::PlayerExperience {
                    level: self.experience.level,
                    progress: self.experience.progress,
                    total: self.experience.total,
                })
            }
        })
    }
    /// `Player.getXpNeededForNextLevel`: the points the current level needs
    /// to fill.
    pub(super) fn player_xp_needed_for_next_level(&self, player: PlayerRef) -> Option<i32> {
        Some(Experience::needed(self.player_experience(player)?.level))
    }
    /// `ServerPlayer.setExperiencePoints`: sets the progress toward the next
    /// level to `points` of the points it needs, kept below a full bar. The
    /// level and the total are kept.
    pub(super) fn player_set_experience_points(&mut self, player: PlayerRef, points: i32) -> bool {
        self.native_player_write(player, |game| {
            let limit = Experience::needed(game.experience.level) as f32;
            let max = (limit - 1.0) / limit;
            // Mth.clamp; `limit` is at least 7, so nothing here is NaN.
            let progress = points as f32 / limit;
            game.experience.progress = if progress < 0.0 {
                0.0
            } else {
                progress.min(max)
            };
        })
    }
    /// `ServerPlayer.setExperienceLevels`: sets the level, keeping the
    /// progress and the total.
    pub(super) fn player_set_experience_levels(&mut self, player: PlayerRef, levels: i32) -> bool {
        self.native_player_write(player, |game| game.experience.level = levels)
    }
    /// `ExperienceOrb.playerTouch`: Mending repairs the player's damaged
    /// items with `points` first (`ExperienceOrb.repairPlayerItems`), then
    /// only the rest goes to their experience
    /// (`Player.giveExperiencePoints`), with the level-up sound. No orb
    /// pickup sound. False, and nothing given, as the other writes; `points`
    /// above `i32::MAX` is refused before Mending repairs anything.
    pub(super) fn player_give_experience_points(&mut self, player: PlayerRef, points: u32) -> bool {
        // `Player.giveExperiencePoints` takes an int.
        let Ok(points) = i32::try_from(points) else {
            return false;
        };
        self.native_player_write(player, |game| {
            let rest = if points > 0 {
                game.mending(points as u32)
            } else {
                0
            };
            if rest > 0 {
                // `rest` is at most `points`, which fits an int.
                game.give_experience_points(rest as i32);
            }
        })
    }
    /// `Player.giveExperienceLevels`: adds `levels`, or takes them off when
    /// negative, as the anvil and the enchanting table charge with. Below 0
    /// the level, the total and the progress toward the next level are all 0.
    pub(super) fn player_give_levels(&mut self, player: PlayerRef, levels: i32) -> bool {
        self.native_player_write(player, |game| game.give_levels(levels))
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_client_session::tests::logged_client;
    use super::super::native_entity_refs::tests::{with_client_game, with_game};
    use super::super::native_guest_turn_tests::with_guests;
    use super::*;
    use horizon_client::{items::ItemStack, motion::PlayerMotion};
    use horizon_core::geometry::Vec3;
    use mod_api::{EntityRef, WorldEpoch};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    /// The acting player with a body, as a hook's turn finds them.
    fn acting_player(game: &mut super::Game<'_>) -> PlayerRef {
        game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
        crate::game::native_entity_refs::tests::bind_local_player(game, 20, 123);
        game.player(123).unwrap()
    }

    #[test]
    #[ignore = "daily"]
    fn points_repair_a_damaged_mending_item_before_experience() {
        with_game(|game| {
            let player = acting_player(game);
            let mut sword = ItemStack::new("minecraft:diamond_sword", 1);
            sword.damage = 1000;
            sword.enchant("minecraft:mending", 1);
            game.inventory[game.selected] = Some(sword);
            // A damaged Mending item drinks the whole give, whatever the
            // repair rate is: `ExperienceOrb.playerTouch` repairs first.
            assert!(game.player_give_experience_points(player, 10));
            let sword = game.inventory[game.selected].as_ref().unwrap();
            assert!(
                sword.damage < 1000,
                "Mending repaired the item before any point became experience"
            );
            assert_eq!(game.experience.total, 0);
            // With nothing left to repair, the give reaches the experience.
            game.inventory[game.selected] = None;
            assert!(game.player_give_experience_points(player, 10));
            assert_eq!(game.experience.total, 10);
        });
    }

    #[test]
    #[ignore = "daily"]
    fn levels_are_added_taken_and_clamped_at_zero() {
        with_game(|game| {
            let player = acting_player(game);
            game.experience.progress = 0.25;
            assert!(game.player_give_levels(player, 3));
            assert_eq!(game.experience.level, 3);
            assert_eq!(
                game.experience.progress, 0.25,
                "a level add keeps the progress"
            );
            game.experience.total = 40;
            assert!(game.player_give_levels(player, -5));
            assert_eq!(game.experience.level, 0, "below zero clamps to zero");
            assert_eq!(game.experience.total, 0, "the clamp clears the total");
            assert_eq!(
                game.experience.progress, 0.0,
                "the clamp clears the progress"
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn more_points_than_an_int_are_refused_untouched() {
        with_game(|game| {
            let player = acting_player(game);
            // `Player.giveExperiencePoints` takes an int: `i32::MAX` is
            // given, one more is refused.
            assert!(game.player_give_experience_points(player, i32::MAX as u32));
            assert_eq!(game.experience.total, i32::MAX);
            let mut sword = ItemStack::new("minecraft:diamond_sword", 1);
            sword.damage = 1000;
            sword.enchant("minecraft:mending", 1);
            game.inventory[game.selected] = Some(sword);
            assert!(!game.player_give_experience_points(player, i32::MAX as u32 + 1));
            let sword = game.inventory[game.selected].as_ref().unwrap();
            assert_eq!(sword.damage, 1000, "a refused give repairs nothing");
            assert_eq!(
                game.experience.total,
                i32::MAX,
                "a refused give gives nothing"
            );
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_stale_handle_gives_nothing() {
        with_game(|game| {
            let player = acting_player(game);
            let stale = mod_api::__private::game::player_ref(
                EntityRef::new(WorldEpoch::new(u64::MAX), 7),
                player.uuid(),
            );
            assert!(!game.player_give_experience_points(stale, 10));
            assert!(!game.player_give_levels(stale, 1));
            assert_eq!(game.experience.total, 0);
            assert_eq!(game.experience.level, 0);
        });
    }

    /// A player's rules read as the vanilla defaults until set, and setting them writes the
    /// body's `FoodData.rules` without clamping the current food or saturation. Stale and
    /// unknown handles read None and are refused, changing nothing.
    #[test]
    #[ignore = "daily"]
    fn food_rules_default_to_vanilla_and_set_unclamped() {
        with_game(|game| {
            let player = acting_player(game);
            assert_eq!(
                game.player_food_rules(player),
                Some(mod_api::FoodRules::default())
            );
            // Food and saturation above a new maximum stay as they were.
            assert!(game.player_set_food_level(player, 14));
            assert!(game.player_set_saturation(player, 9.0));
            let rules = mod_api::FoodRules {
                max_level: 6,
                sprint_threshold: 2.0,
                saturated_regen_min_food: 6,
                natural_regen_min_food: 4,
                peaceful_saturation_cap: 8.0,
            };
            assert!(game.player_set_food_rules(player, rules));
            assert_eq!(game.player_food_rules(player), Some(rules));
            assert_eq!(
                game.player.as_ref().unwrap().health.food.rules,
                world_food_rules(rules),
                "the body's FoodData carries the rules"
            );
            let food = game.player_food(player).unwrap();
            assert_eq!(
                food.level, 14,
                "a rules-only change does not clamp the food level"
            );
            assert_eq!(food.saturation, 9.0, "nor the saturation");

            let entity = player.entity();
            let stale = mod_api::__private::game::player_ref(
                EntityRef::new(WorldEpoch::new(entity.epoch().get() + 1), entity.id()),
                player.uuid(),
            );
            let unknown = mod_api::__private::game::player_ref(entity, 999);
            for gone in [stale, unknown] {
                assert_eq!(game.player_food_rules(gone), None);
                assert!(!game.player_set_food_rules(gone, mod_api::FoodRules::default()));
            }
            assert_eq!(
                game.player_food_rules(player),
                Some(rules),
                "refused writes changed nothing"
            );
        });
    }

    /// Every field outside its valid range is refused untouched; the ranges are independent, so
    /// a threshold above `max_level` is valid, and a dead player is read but not written.
    #[test]
    #[ignore = "daily"]
    fn invalid_food_rules_are_refused_without_change() {
        with_game(|game| {
            let player = acting_player(game);
            let vanilla = mod_api::FoodRules::default();
            let invalid = [
                mod_api::FoodRules {
                    max_level: 0,
                    ..vanilla
                },
                mod_api::FoodRules {
                    max_level: 21,
                    ..vanilla
                },
                mod_api::FoodRules {
                    max_level: -3,
                    ..vanilla
                },
                mod_api::FoodRules {
                    sprint_threshold: f32::NAN,
                    ..vanilla
                },
                mod_api::FoodRules {
                    sprint_threshold: -0.5,
                    ..vanilla
                },
                mod_api::FoodRules {
                    sprint_threshold: 20.5,
                    ..vanilla
                },
                mod_api::FoodRules {
                    sprint_threshold: f32::INFINITY,
                    ..vanilla
                },
                mod_api::FoodRules {
                    saturated_regen_min_food: -1,
                    ..vanilla
                },
                mod_api::FoodRules {
                    saturated_regen_min_food: 21,
                    ..vanilla
                },
                mod_api::FoodRules {
                    natural_regen_min_food: -1,
                    ..vanilla
                },
                mod_api::FoodRules {
                    natural_regen_min_food: 21,
                    ..vanilla
                },
                mod_api::FoodRules {
                    peaceful_saturation_cap: f32::NAN,
                    ..vanilla
                },
                mod_api::FoodRules {
                    peaceful_saturation_cap: -1.0,
                    ..vanilla
                },
                mod_api::FoodRules {
                    peaceful_saturation_cap: 20.5,
                    ..vanilla
                },
            ];
            for rules in invalid {
                assert!(!game.player_set_food_rules(player, rules), "{rules:?}");
                assert_eq!(game.player_food_rules(player), Some(vanilla), "{rules:?}");
            }
            // Max 6 keeps the vanilla regeneration minimums 20 and 18: they are in range on
            // their own and simply never trigger above the food bar. Max 1 and max 20 are valid.
            for rules in [
                mod_api::FoodRules {
                    max_level: 6,
                    ..vanilla
                },
                mod_api::FoodRules {
                    max_level: 1,
                    ..vanilla
                },
                mod_api::FoodRules {
                    max_level: 20,
                    sprint_threshold: 20.0,
                    saturated_regen_min_food: 20,
                    natural_regen_min_food: 20,
                    peaceful_saturation_cap: 0.0,
                },
            ] {
                assert!(game.player_set_food_rules(player, rules), "{rules:?}");
                assert_eq!(game.player_food_rules(player), Some(rules));
            }
            let kept = game.player_food_rules(player).unwrap();
            game.player
                .as_mut()
                .unwrap()
                .set_health(0.0, false)
                .unwrap();
            assert!(!game.player_set_food_rules(
                player,
                mod_api::FoodRules {
                    max_level: 5,
                    ..vanilla
                }
            ));
            assert_eq!(
                game.player_food_rules(player),
                Some(kept),
                "a dead player's rules are read, not written"
            );
        });
    }

    /// `needs_food`, `has_enough_food` and `can_eat` use the player's `max_level` and
    /// `sprint_threshold`: vanilla first, then max 6 and a sprint threshold of 2, with the
    /// always-edible and invulnerable (creative) cases still short-circuiting.
    #[test]
    #[ignore = "daily"]
    fn food_predicates_follow_the_players_rules() {
        with_game(|game| {
            let player = acting_player(game);
            let food = |game: &mut super::Game<'_>, level: i32| {
                assert!(game.player_set_food_level(player, level));
            };
            // Vanilla: full at 20, sprinting above 6.0.
            food(game, 20);
            assert_eq!(game.player_needs_food(player), Some(false));
            assert_eq!(game.player_has_enough_food(player), Some(true));
            assert_eq!(game.player_can_eat(player, false), Some(false));
            food(game, 6);
            assert_eq!(game.player_needs_food(player), Some(true));
            assert_eq!(
                game.player_has_enough_food(player),
                Some(false),
                "6.0 is not above 6.0"
            );
            assert_eq!(game.player_can_eat(player, false), Some(true));

            // Max 6, sprint above 2: the old full bar at 20 is above the new maximum, and a
            // food level of 6 is full.
            assert!(game.player_set_food_rules(
                player,
                mod_api::FoodRules {
                    max_level: 6,
                    sprint_threshold: 2.0,
                    ..mod_api::FoodRules::default()
                }
            ));
            food(game, 6);
            assert_eq!(game.player_needs_food(player), Some(false));
            assert_eq!(game.player_has_enough_food(player), Some(true));
            assert_eq!(game.player_can_eat(player, false), Some(false));
            assert_eq!(
                game.player_can_eat(player, true),
                Some(true),
                "food that can always be eaten is eaten at full"
            );
            food(game, 5);
            assert_eq!(game.player_needs_food(player), Some(true));
            assert_eq!(game.player_has_enough_food(player), Some(true));
            assert_eq!(game.player_can_eat(player, false), Some(true));
            food(game, 2);
            assert_eq!(
                game.player_has_enough_food(player),
                Some(false),
                "2.0 is not above 2.0"
            );
            assert_eq!(game.player_needs_food(player), Some(true));

            // A creative (invulnerable) player can eat at full, as vanilla.
            food(game, 6);
            assert!(game.player_set_game_mode(player, mod_api::GameMode::Creative));
            assert_eq!(game.player_can_eat(player, false), Some(true));
            assert_eq!(game.player_needs_food(player), Some(false));
        });
    }

    /// `player_feed` clamps the food level to the player's `max_level` and the saturation to
    /// the food level: max 6 takes 5 + 3 to 6, not 8, with saturation at most 6.
    #[test]
    #[ignore = "daily"]
    fn feeding_stops_at_the_players_max_level() {
        with_game(|game| {
            let player = acting_player(game);
            assert!(game.player_set_food_rules(
                player,
                mod_api::FoodRules {
                    max_level: 6,
                    ..mod_api::FoodRules::default()
                }
            ));
            assert!(game.player_set_food_level(player, 5));
            assert!(game.player_set_saturation(player, 0.0));
            assert!(game.player_feed(player, 3, 1.0));
            let food = game.player_food(player).unwrap();
            assert_eq!(food.level, 6, "eating clamps to the player's max level");
            assert_eq!(
                food.saturation, 6.0,
                "saturation is capped by the food level, not vanilla's 20"
            );
        });
    }

    /// A guest's rules set through the host API are written back to `Guest.food_rules` by its
    /// turn, read by the getter, and drive its predicates and eating. A dead guest is read but
    /// refused, and stale or unavailable handles read None.
    #[test]
    #[ignore = "daily"]
    fn guest_food_rules_drive_their_turn_feed_and_predicates() {
        with_guests(|game| {
            let guest = game.player(13).unwrap();
            assert_eq!(
                game.player_food_rules(guest),
                None,
                "no guest body yet, as player_food"
            );
            let rules = mod_api::FoodRules {
                max_level: 6,
                sprint_threshold: 2.0,
                saturated_regen_min_food: 6,
                natural_regen_min_food: 4,
                peaceful_saturation_cap: 8.0,
            };
            assert!(game.player_set_food_rules(guest, rules));
            assert_eq!(game.player_food_rules(guest), Some(rules));
            assert_eq!(
                game.lan.as_ref().unwrap().hub.guest(13).unwrap().food_rules,
                world_food_rules(rules),
                "the guest's record holds the rules the turn wrote back"
            );

            assert!(game.player_set_food_level(guest, 5));
            assert_eq!(game.player_needs_food(guest), Some(true));
            assert_eq!(game.player_has_enough_food(guest), Some(true));
            assert_eq!(game.player_can_eat(guest, false), Some(true));
            assert!(game.player_feed(guest, 3, 1.0));
            let food = game.player_food(guest).unwrap();
            assert_eq!(food.level, 6, "the guest's max level caps eating");
            assert_eq!(food.saturation, 6.0);
            assert_eq!(game.player_needs_food(guest), Some(false));
            assert_eq!(game.player_has_enough_food(guest), Some(true));
            assert_eq!(game.player_can_eat(guest, false), Some(false));

            // A dead guest is read, not written.
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(13, |g| g.dead = true)
                .unwrap();
            assert!(!game.player_set_food_rules(
                guest,
                mod_api::FoodRules {
                    max_level: 3,
                    ..rules
                }
            ));
            assert_eq!(game.player_food_rules(guest), Some(rules));
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(13, |g| g.dead = false)
                .unwrap();

            let entity = guest.entity();
            let stale = mod_api::__private::game::player_ref(
                EntityRef::new(WorldEpoch::new(entity.epoch().get() + 1), entity.id()),
                guest.uuid(),
            );
            let unknown = mod_api::__private::game::player_ref(entity, 999);
            for gone in [stale, unknown] {
                assert_eq!(game.player_food_rules(gone), None);
                assert_eq!(game.player_needs_food(gone), None);
                assert_eq!(game.player_has_enough_food(gone), None);
                assert_eq!(game.player_can_eat(gone, false), None);
                assert!(!game.player_set_food_rules(gone, rules));
            }
        });
    }

    /// Setting rules on a guest is not a food-level change: it fires no `food_level_changed`
    /// hook, while a turn that does change the level fires it once and keeps the rules.
    #[test]
    #[ignore = "daily"]
    fn setting_rules_fires_no_food_hook() {
        let calls = Arc::new(AtomicUsize::new(0));
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "count_food",
            Box::new(CountFood(calls.clone())),
        )]
        .into();
        mod_platform::testing::with_mods(mods, || {
            with_guests(|game| {
                let guest = game.player(13).unwrap();
                let rules = mod_api::FoodRules {
                    max_level: 6,
                    ..mod_api::FoodRules::default()
                };
                assert!(game.player_set_food_rules(guest, rules));
                assert_eq!(
                    calls.load(Ordering::SeqCst),
                    0,
                    "setting rules alone fires no food_level_changed"
                );
                // The listener works: a turn that lowers the level fires it once.
                game.as_guest(13, |game| {
                    game.player.as_mut().unwrap().health.food.food -= 1;
                })
                .unwrap();
                assert_eq!(calls.load(Ordering::SeqCst), 1);
                assert_eq!(game.player_food(guest).unwrap().level, 19);
                assert_eq!(
                    game.player_food_rules(guest),
                    Some(rules),
                    "a food change keeps the guest's rules"
                );
            });
        });
    }

    /// A `food_level_changed` listener that counts how often it is heard.
    struct CountFood(Arc<AtomicUsize>);

    #[mod_api::__subscriptions]
    impl mod_api::Hooks for CountFood {
        fn food_level_changed(
            &self,
            _: &mut dyn mod_api::ServerHost,
            _: &mut mod_api::FoodLevelChangedEvent<'_>,
        ) -> mod_api::Flow {
            self.0.fetch_add(1, Ordering::SeqCst);
            mod_api::Flow::Continue
        }
    }

    /// On a client only the local player's synced copy is readable: another player's handle
    /// reads None, the setter is refused (server only) and leaves the rules as they were, and
    /// the predicates use the synced rules.
    #[test]
    #[ignore = "daily"]
    fn a_client_reads_only_the_local_players_synced_rules() {
        with_client_game(|game| {
            let _server = logged_client(game);
            let local = game.local_player().unwrap();
            game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
            let synced = mod_api::FoodRules {
                max_level: 8,
                sprint_threshold: 2.0,
                saturated_regen_min_food: 8,
                natural_regen_min_food: 4,
                peaceful_saturation_cap: 8.0,
            };
            // What `Remote`'s `horizon:food_rules` handler leaves on the local body.
            game.player.as_mut().unwrap().health.food.rules = world_food_rules(synced);
            assert_eq!(game.player_food_rules(local), Some(synced));
            let other = mod_api::__private::game::player_ref(local.entity(), local.uuid() ^ 1);
            assert_eq!(game.player_food_rules(other), None);
            assert!(!game.player_set_food_rules(
                local,
                mod_api::FoodRules {
                    max_level: 3,
                    ..synced
                }
            ));
            assert_eq!(
                game.player_food_rules(local),
                Some(synced),
                "a client cannot set rules"
            );
            game.player.as_mut().unwrap().health.food.food = 5;
            assert_eq!(game.player_needs_food(local), Some(true));
            assert_eq!(game.player_has_enough_food(local), Some(true));
            assert_eq!(game.player_can_eat(local, false), Some(true));
            game.player.as_mut().unwrap().health.food.food = 8;
            assert_eq!(game.player_needs_food(local), Some(false));
            assert_eq!(game.player_can_eat(local, false), Some(false));
        });
    }
}
