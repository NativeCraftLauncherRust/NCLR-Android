//! NclRf private train: the Twilight Forest portal sends a player standing in
//! `twilightforest:twilight_portal` back to the Overworld spawn, with a short
//! cooldown so the arrival point cannot bounce the player straight back.
use super::Game;

impl Game<'_> {
    // A behaviour pack with the safe portal owns the entire ritual, timer
    // and return journey. Running both implementations can consume a dropped
    // stack twice, accept invalid pools or return a guest to world spawn.
    fn tf_owns_portals(&self) -> bool {
        self.pack.assets.registry.default_state("twilightforest:twilight_portal_safe").is_some()
    }

    pub(crate) fn tick_tf_portal(&mut self) {
        if self.tf_owns_portals() {
            return;
        }
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        static READY: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
        let ready = READY.get_or_init(Default::default);
        let now = self.world.game_time as u64;
        let Some(host) = self.lan.as_ref() else {
            return;
        };
        // Only the Twilight Forest's own portals send a player back; an
        // Overworld portal belongs to the content mod's entry path.
        if self.dim.id() != "twilightforest:twilight_forest" {
            return;
        }
        let players: Vec<(u32, [f64; 3])> =
            host.hub.guests.iter().map(|g| (g.conn, g.position)).collect();
        // Give a player who just arrived through a portal a moment to step off
        // it: the arrival pool is placed under their feet, and returning in the
        // same breath would bounce every trip straight home.
        static ARRIVED: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
        let arrived = ARRIVED.get_or_init(Default::default);
        const ARRIVAL_GRACE: u64 = 100;
        for (conn, p) in players {
            let (x, y, z) = (p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32);
            let mut inside = false;
            for dy in -1..=1 {
                let name = &self.res.facts().get(self.world.block(x, y + dy, z)).name;
                if name.as_ref() == "twilightforest:twilight_portal" {
                    inside = true;
                    break;
                }
            }
            if !inside {
                if let Ok(mut map) = arrived.lock() {
                    map.remove(&conn);
                }
                continue;
            }
            {
                let mut map = arrived.lock().unwrap_or_else(|e| e.into_inner());
                let seen = *map.entry(conn).or_insert(now);
                if now < seen.saturating_add(ARRIVAL_GRACE) {
                    continue;
                }
            }
            if let Ok(mut map) = ready.lock() {
                if map.get(&conn).is_some_and(|&t| t + 40 > now) {
                    continue;
                }
                map.insert(conn, now);
            }
            self.tf_portal_return(conn);
        }
    }
}

use horizon_client::items::ItemStack;

impl Game<'_> {
    /// The jar's ritual: a diamond used on a 2x2 source pool with flowers and
    /// grass around it turns the water into Twilight Forest portal blocks.
    pub(crate) fn tf_portal_try_create(&mut self, pos: [i32; 3], stack: &ItemStack) -> bool {
        if &*stack.item != "minecraft:diamond" || self.tf_owns_portals() {
            return false;
        }
        let is_water = |name: &str| name == "minecraft:water";
        let mut pool: Option<([(i32, i32); 4], i32)> = None;
        'outer: for dy in 0..=2 {
            let y = pos[1] + dy;
            for ox in -4..=2 {
                for oz in -4..=2 {
                    let coords = [
                        (pos[0] + ox, pos[2] + oz),
                        (pos[0] + ox + 1, pos[2] + oz),
                        (pos[0] + ox, pos[2] + oz + 1),
                        (pos[0] + ox + 1, pos[2] + oz + 1),
                    ];
                    let all_water = coords.iter().all(|&(x, z)| {
                        is_water(&self.res.facts().get(self.world.block(x, y, z)).name)
                    });
                    if all_water {
                        pool = Some((coords, y));
                        break 'outer;
                    }
                }
            }
        }
        let Some((pool, pool_y)) = pool else {
            return false;
        };
        // The pool must sit in a natural spot: flowers or grass around it.
        let mut natural = 0;
        let px = pool[0].0.min(pool[3].0);
        let pz = pool[0].1.min(pool[3].1);
        for dx in -3..=4 {
            for dz in -3..=4 {
                let name = &self
                    .res
                    .facts()
                    .get(self.world.block(px + dx, pool_y, pz + dz))
                    .name;
                if name.contains("flower")
                    || name.contains("dandelion")
                    || name.contains("poppy")
                    || name.contains("tulip")
                    || name.contains("cornflower")
                    || name.as_ref() == "minecraft:grass_block"
                    || name.as_ref() == "minecraft:short_grass"
                    || name.as_ref() == "minecraft:fern"
                {
                    natural += 1;
                }
            }
        }
        if natural < 1 {
            return false;
        }
        for (x, z) in pool {
            let command = format!(
                "setblock {} {} {} twilightforest:twilight_portal replace",
                x, pool_y, z
            );
            self.run_command_quietly(&command);
        }
        if let Some(held) = self.held_mut().as_mut() {
            held.count = held.count.saturating_sub(1);
            if held.count == 0 {
                *self.held_mut() = None;
            }
        }
        true
    }
}


impl Game<'_> {
    /// The jar's ritual, server side: a dropped diamond lying in or next to a
    /// 2x2 water pool with flowers turns the pool into portal blocks.
    pub(crate) fn tick_tf_portal_ritual(&mut self) {
        let now = self.world.game_time;
        if now % 5 != 0 || self.tf_owns_portals() {
            return;
        }
        let mut hits: Vec<[i32; 3]> = Vec::new();
        for item in &self.dropped {
            if &*item.stack.item != "minecraft:diamond" {
                continue;
            }
            let p = [item.position.x, item.position.y, item.position.z];
            hits.push([
                p[0].floor() as i32,
                p[1].floor() as i32,
                p[2].floor() as i32,
            ]);
        }
        if hits.is_empty() {
            return;
        }
        let is_water = |name: &str| name == "minecraft:water";
        let mut made: Vec<[i32; 3]> = Vec::new();
        for at in hits {
            'pool: for dy in 0..=2 {
                let y = at[1] + dy;
                for ox in -3..=1 {
                    for oz in -3..=1 {
                        let coords = [
                            (at[0] + ox, at[2] + oz),
                            (at[0] + ox + 1, at[2] + oz),
                            (at[0] + ox, at[2] + oz + 1),
                            (at[0] + ox + 1, at[2] + oz + 1),
                        ];
                        let all = coords.iter().all(|&(x, z)| {
                            is_water(&self.res.facts().get(self.world.block(x, y, z)).name)
                        });
                        if !all {
                            continue;
                        }
                        let mut natural = 0;
                        let min_x = coords.iter().map(|c| c.0).min().unwrap_or(coords[0].0);
                        let max_x = coords.iter().map(|c| c.0).max().unwrap_or(coords[0].0);
                        let min_z = coords.iter().map(|c| c.1).min().unwrap_or(coords[0].1);
                        let max_z = coords.iter().map(|c| c.1).max().unwrap_or(coords[0].1);
                        for dx in (min_x - 3)..=(max_x + 3) {
                            for dz in (min_z - 3)..=(max_z + 3) {
                                let name = &self
                                    .res
                                    .facts()
                                    .get(self.world.block(dx, y, dz))
                                    .name;
                                if name.contains("flower")
                                    || name.contains("dandelion")
                                    || name.contains("poppy")
                                    || name.contains("tulip")
                                    || name.as_ref() == "minecraft:grass_block"
                                {
                                    natural += 1;
                                }
                            }
                        }
                        if natural < 1 {
                            continue;
                        }
                        for (x, z) in coords {
                            let command = format!(
                                "setblock {} {} {} twilightforest:twilight_portal replace",
                                x, y, z
                            );
                            let _ = self.run_command_quietly(&command);
                        }
                        made.push([at[0], at[1], at[2]]);
                        break 'pool;
                    }
                }
            }
        }
        if !made.is_empty() {
            self.dropped.retain(|item| {
                if &*item.stack.item != "minecraft:diamond" {
                    return true;
                }
                let p = [item.position.x, item.position.y, item.position.z];
                !made.iter().any(|m| {
                    (p[0] - f64::from(m[0])).abs() < 3.0
                        && (p[1] - f64::from(m[1])).abs() < 3.0
                        && (p[2] - f64::from(m[2])).abs() < 3.0
                })
            });
        }
    }
}
