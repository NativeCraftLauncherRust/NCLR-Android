//! Windows Game-level tests for the `mob_projectile_launch` pre-shoot hook.
use crate::game::Game;
use horizon_client::items::ItemStack;
use horizon_client::mobs::{Mob, Who};
use horizon_client::projectiles::{Projectile, ProjectileKind};
use horizon_core::geometry::Vec3;
use mod_api::{
    Hooks, ModEntry, Mods, MobProjectile, MobProjectileLaunchEvent, ProjectileLaunchEvent,
    ServerHost,
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Observe,
    SetFields,
    ToSnowball,
    ToArrow,
    BadType,
    BadNumber,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
struct Seen {
    mob: Option<u32>,
    weapon_count: Option<u32>,
    projectile: MobProjectile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Pre,
    Post,
}

struct Probe {
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<Seen>>>,
    order: Arc<Mutex<Vec<Order>>>,
    post: Arc<Mutex<Vec<(u32, String)>>>,
}

struct LaunchMod {
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<Seen>>>,
    order: Arc<Mutex<Vec<Order>>>,
    post: Arc<Mutex<Vec<(u32, String)>>>,
}

#[mod_api::__subscriptions]
impl Hooks for LaunchMod {
    fn mob_projectile_launch(
        &self,
        _: &mut dyn ServerHost,
        event: &mut MobProjectileLaunchEvent<'_>,
    ) -> mod_api::Flow {
        let mode = *self.mode.lock().unwrap();
        self.seen.lock().unwrap().push(Seen {
            mob: event.mob.map(|mob| mob.id()),
            weapon_count: event.weapon.map(|weapon| weapon.count()),
            projectile: event.projectile.clone(),
        });
        self.order.lock().unwrap().push(Order::Pre);
        match mode {
            Mode::Observe => {}
            Mode::SetFields => {
                let p = &mut *event.projectile;
                p.fire_ticks = 2000;
                p.base_damage = Some(7.5);
                p.critical = true;
                p.pierce_level = Some(3);
                p.position = [1.0, 65.0, 2.0];
                p.velocity = [0.25, 0.5, -0.75];
                p.yaw = 42.0;
                p.pitch = -12.5;
            }
            Mode::ToSnowball => {
                event.projectile.entity_type = "minecraft:snowball".into();
                event.projectile.velocity = [0.1, 0.2, 0.3];
            }
            Mode::ToArrow => {
                let p = &mut *event.projectile;
                p.entity_type = "minecraft:arrow".into();
                p.base_damage = Some(5.0);
                p.critical = true;
                p.pierce_level = Some(2);
                p.fire_ticks = 120;
            }
            Mode::BadType => {
                event.projectile.entity_type = "example:not_a_projectile".into();
                event.projectile.velocity = [9.0, 9.0, 9.0];
            }
            Mode::BadNumber => {
                event.projectile.velocity[0] = f64::NAN;
                event.projectile.velocity[1] = 9.0;
            }
            Mode::Cancel => event.cancelled = true,
        }
        mod_api::Flow::Continue
    }

    fn projectile_launch(
        &self,
        _: &mut dyn ServerHost,
        event: &mut ProjectileLaunchEvent<'_>,
    ) {
        self.order.lock().unwrap().push(Order::Post);
        self.post
            .lock()
            .unwrap()
            .push((event.entity, event.kind.to_owned()));
    }
}

fn with_probe(mode: Mode, body: impl FnOnce(&mut Game<'_>, &Probe)) {
    let probe = Probe {
        mode: Arc::new(Mutex::new(mode)),
        seen: Arc::default(),
        order: Arc::default(),
        post: Arc::default(),
    };
    let hook = LaunchMod {
        mode: probe.mode.clone(),
        seen: probe.seen.clone(),
        order: probe.order.clone(),
        post: probe.post.clone(),
    };
    let mods: Mods = vec![ModEntry::new("projectile_probe", Box::new(hook))].into();
    mod_platform::testing::with_mods(mods, || {
        crate::game::native_entity_refs::tests::with_game(|game| body(game, &probe));
    });
}

fn set_mode(probe: &Probe, mode: Mode) {
    *probe.mode.lock().unwrap() = mode;
    probe.seen.lock().unwrap().clear();
    probe.order.lock().unwrap().clear();
    probe.post.lock().unwrap().clear();
}

fn owner(game: &mut Game<'_>) -> u32 {
    let kind = game
        .res
        .mob_types()
        .get("minecraft:zombie")
        .unwrap()
        .clone();
    let mob = Mob::new(21, kind, Vec3::new(0.0, 64.0, 0.0), 0.0);
    game.mobs.push(mob);
    let source = game.entity(21).unwrap();
    game.entity_uuid(source).expect("owner UUID");
    21
}

fn arrow(owner: u32) -> Projectile {
    let mut p = Projectile::new(
        ProjectileKind::Arrow {
            base_damage: 2.0,
            critical: false,
            effect: None,
        },
        Vec3::new(0.5, 64.5, 0.5),
        Some(Who::Mob(owner)),
    );
    p.velocity = Vec3::new(0.0, 0.0, 1.0);
    p.arrow.as_mut().unwrap().fired_from_weapon = Some(ItemStack::new("minecraft:bow", 3));
    p
}

fn snowball(owner: u32) -> Projectile {
    let mut p = Projectile::new(
        ProjectileKind::Snowball,
        Vec3::new(0.5, 64.5, 0.5),
        Some(Who::Mob(owner)),
    );
    p.velocity = Vec3::new(0.0, 0.0, 1.0);
    p
}

#[test]
#[ignore = "daily"]
fn mob_projectile_launch_edits_an_arrow_before_it_is_added() {
    with_probe(Mode::SetFields, |game, probe| {
        let owner = owner(game);
        let before = game.next_entity;
        let original = arrow(owner);
        game.launch_mob_projectile(original);
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!(spawned.id, before + 1, "the hook runs before id assignment");
        assert_eq!(spawned.kind, ProjectileKind::Arrow {
            base_damage: 7.5,
            critical: true,
            effect: None,
        });
        let state = spawned.arrow.as_ref().unwrap();
        assert_eq!(state.fire_ticks, 2000);
        assert!(state.synced_fire);
        assert_eq!(state.pierce, 3);
        assert_eq!(spawned.fire_ticks, 2000);
        assert_eq!((spawned.position.x, spawned.position.y, spawned.position.z), (1.0, 65.0, 2.0));
        assert_eq!((spawned.previous.x, spawned.previous.y, spawned.previous.z), (1.0, 65.0, 2.0));
        assert_eq!((spawned.velocity.x, spawned.velocity.y, spawned.velocity.z), (0.25, 0.5, -0.75));
        assert_eq!((spawned.yaw, spawned.pitch), (42.0, -12.5));
        assert_eq!((spawned.previous_yaw, spawned.previous_pitch), (42.0, -12.5));

        let seen = probe.seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].mob, Some(owner));
        assert_eq!(seen[0].weapon_count, Some(3));
        assert_eq!(seen[0].projectile.entity_type, "minecraft:arrow");
        assert_eq!(seen[0].projectile.fire_ticks, 0);
        assert_eq!(seen[0].projectile.base_damage, Some(2.0));
        assert_eq!(seen[0].projectile.pierce_level, Some(0));
        assert_eq!(seen[0].projectile.velocity, [0.0, 0.0, 1.0]);
        assert_eq!(*probe.order.lock().unwrap(), [Order::Pre, Order::Post]);
        assert_eq!(*probe.post.lock().unwrap(), [(spawned.id, "minecraft:arrow".to_owned())]);
    });
}

#[test]
#[ignore = "daily"]
fn mob_projectile_launch_changes_type_and_cancels_or_keeps_invalid_edits() {
    with_probe(Mode::Observe, |game, probe| {
        let owner = owner(game);

        // No-op listener: the original arrow still launches unchanged.
        game.launch_mob_projectile(arrow(owner));
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!(spawned.kind, ProjectileKind::Arrow {
            base_damage: 2.0,
            critical: false,
            effect: None,
        });
        assert_eq!((spawned.velocity.z, spawned.fire_ticks), (1.0, 0));
        assert_eq!(probe.seen.lock().unwrap()[0].projectile.entity_type, "minecraft:arrow");

        // Arrow -> snowball: the arrow-only state is dropped and the edit made
        // before launch is what enters the projectile list.
        set_mode(probe, Mode::ToSnowball);
        game.launch_mob_projectile(arrow(owner));
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!(spawned.kind, ProjectileKind::Snowball);
        assert!(spawned.arrow.is_none());
        assert_eq!((spawned.velocity.x, spawned.velocity.y, spawned.velocity.z), (0.1, 0.2, 0.3));
        assert_eq!(probe.post.lock().unwrap().last().unwrap().1, "minecraft:snowball");

        // Snowball -> arrow: a fresh arrow state and base damage from the edit.
        set_mode(probe, Mode::ToArrow);
        game.launch_mob_projectile(snowball(owner));
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!(spawned.kind, ProjectileKind::Arrow {
            base_damage: 5.0,
            critical: true,
            effect: None,
        });
        let state = spawned.arrow.as_ref().unwrap();
        assert_eq!((state.fire_ticks, state.synced_fire, state.pierce), (120, true, 2));
        assert_eq!(spawned.fire_ticks, 120);
        assert_eq!(probe.post.lock().unwrap().last().unwrap().1, "minecraft:arrow");

        // Unsupported changed type: the edit is ignored, the original arrow is
        // launched (with its original velocity, not the sentinel edit).
        set_mode(probe, Mode::BadType);
        let before = game.creatures.projectiles.len();
        game.launch_mob_projectile(arrow(owner));
        assert_eq!(game.creatures.projectiles.len(), before + 1);
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!(spawned.kind, ProjectileKind::Arrow {
            base_damage: 2.0,
            critical: false,
            effect: None,
        });
        assert_eq!((spawned.velocity.x, spawned.velocity.y, spawned.velocity.z), (0.0, 0.0, 1.0));
        assert_eq!(probe.post.lock().unwrap().last().unwrap().1, "minecraft:arrow");

        // Non-finite velocity: the whole edit is ignored, never applied
        // partially; the original still launches.
        set_mode(probe, Mode::BadNumber);
        let before = game.creatures.projectiles.len();
        game.launch_mob_projectile(arrow(owner));
        assert_eq!(game.creatures.projectiles.len(), before + 1);
        let spawned = game.creatures.projectiles.last().unwrap();
        assert_eq!((spawned.velocity.x, spawned.velocity.y, spawned.velocity.z), (0.0, 0.0, 1.0));

        // Cancellation: no projectile is inserted, no entity id consumed and
        // the post-launch hook does not run.
        set_mode(probe, Mode::Cancel);
        let count = game.creatures.projectiles.len();
        let next = game.next_entity;
        game.launch_mob_projectile(arrow(owner));
        assert_eq!(game.creatures.projectiles.len(), count);
        assert_eq!(game.next_entity, next, "a cancelled shot consumes no entity id");
        assert_eq!(probe.seen.lock().unwrap().len(), 1);
        assert!(probe.post.lock().unwrap().is_empty());
        assert_eq!(*probe.order.lock().unwrap(), [Order::Pre]);
    });
}
