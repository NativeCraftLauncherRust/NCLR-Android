//! Owner launch boundary regression with vanilla's deterministic sequence.
#![cfg(test)]
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::{items::ItemStack, mobs::Mob};
use horizon_core::{geometry::Vec3, random::RandomSource};
use mod_api::Identifier;

#[test]
#[ignore = "daily"]
fn owner_launch_sets_owner_before_insertion_and_uses_projectile_random() {
    // Opt in only in a fresh child; never mutate the parallel parent's environment.
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::native_projectile_launch_tests::owner_launch_sets_owner_before_insertion_and_uses_projectile_random",
        "HORIZON_TEST_SEEDS",
        &["1"],
    ) {
        return;
    }
    with_game(|game| {
        let kind = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        let mut mob = Mob::new(21, kind, Vec3::new(0.0, 64.0, 0.0), 0.0);
        mob.previous = Vec3::new(-0.2, 63.7, 0.4);
        mob.on_ground = false;
        game.mobs.push(mob);
        let source = game.entity(21).unwrap();
        let owner = game.living(source).unwrap();
        game.entity_uuid(source).unwrap();
        let mut level_before = game.world.random.clone();
        let stack = ItemStack::new("minecraft:snowball", 64);
        let eye = game.entity_eye_position(source).unwrap();
        let entity_type = Identifier::parse("minecraft:snowball").unwrap();
        // This thread's next unique seed is 1234 (odd multiplier inverse),
        // independent of world RNG and any draws during resource loading.
        horizon_client::random_source::set_thread_uniquifier(2709830126447559882).unwrap();
        let shot = game
            .spawn_projectile_from_rotation(owner, &entity_type, &stack, 0.0, 1.5, 1.0)
            .unwrap();
        assert_eq!(game.projectile_owner(shot), Some(source));
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        assert_eq!(projectile.item.as_ref().unwrap().count, 1);
        assert_eq!(stack.count, 64);
        assert_eq!(projectile.position.y, eye[1] - 0.10000000149011612);
        // Computed with an independent implementation of the documented
        // java.util.Random algorithm, not from the game's output: seed 1234,
        // four next(32) advances for the UUID's two nextLong calls, then
        // twelve advances for the shot's six nextDouble calls. The following
        // double uses advances 17 and 18. Include the owner's inherited motion.
        assert!((projectile.velocity.x - 0.2103198363925326).abs() < 1e-12);
        assert!((projectile.velocity.y - 0.3034130508130313).abs() < 1e-12);
        assert!((projectile.velocity.z - 1.093012354329919).abs() < 1e-12);
        let mut random = projectile.random.0.clone();
        assert_eq!(random.next_double(), 0.9468595742485053);
        assert_eq!(game.world.random.next_long(), level_before.next_long());
        let count = game.creatures.projectiles.len();
        assert!(
            game.spawn_projectile_from_rotation(owner, &entity_type, &stack, 0.0, f32::NAN, 1.0)
                .is_none()
        );
        let unknown = Identifier::parse("test:unknown").unwrap();
        assert!(
            game.spawn_projectile_from_rotation(owner, &unknown, &stack, 0.0, 1.5, 1.0)
                .is_none()
        );
        assert_eq!(game.creatures.projectiles.len(), count);
        // Flame's projectile_spawned Ignite(100) runs once the snowball is in
        // the level: 100 seconds, 2000 ticks.
        let mut enchanted = stack.clone();
        enchanted.enchant("minecraft:flame", 1);
        let shot = game
            .spawn_projectile_from_rotation(owner, &entity_type, &enchanted, 0.0, 1.5, 1.0)
            .unwrap();
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        assert_eq!(projectile.fire_ticks, 2000);
        assert_eq!(enchanted.count, 64);
        let potion = ItemStack::new("minecraft:splash_potion", 16);
        let potion_type = Identifier::parse("minecraft:splash_potion").unwrap();
        let shot = game
            .spawn_projectile_from_rotation(owner, &potion_type, &potion, 0.0, 1.5, 1.0)
            .unwrap();
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        match &projectile.kind {
            horizon_client::projectiles::ProjectileKind::Potion(stack, false) => {
                assert_eq!(stack.count, 1)
            }
            _ => panic!("expected splash potion payload"),
        }
        assert_eq!(potion.count, 16);
        let wind = Identifier::parse("minecraft:wind_charge").unwrap();
        let wind_stack = ItemStack::new("minecraft:wind_charge", 1);
        let shot = game
            .spawn_projectile_from_rotation(owner, &wind, &wind_stack, 0.0, 1.5, 1.0)
            .unwrap();
        assert_eq!(game.entity_position(shot.entity()).unwrap()[1], eye[1]);
    });
}

#[test]
#[ignore = "daily"]
fn owner_launch_reports_explicit_guest_to_launch_listeners() {
    // Opt in only in a fresh child; never mutate the parallel parent process's environment.
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::native_projectile_launch_tests::owner_launch_reports_explicit_guest_to_launch_listeners",
        "HORIZON_TEST_SEEDS",
        &["1"],
    ) {
        return;
    }
    use mod_api::{Hooks, ModEntry, ProjectileLaunchEvent, ServerHost};
    use std::sync::{Arc, Mutex};
    struct Observe(Arc<Mutex<Vec<(Option<u128>, String, Option<u128>)>>>);
    #[mod_api::__subscriptions]
    impl Hooks for Observe {
        fn projectile_launch(
            &self,
            host: &mut dyn ServerHost,
            event: &mut ProjectileLaunchEvent<'_>,
        ) {
            let projectile = host.projectile(host.entity(event.entity).unwrap()).unwrap();
            let owner = projectile.owner(host).unwrap();
            let uuid = owner.uuid(host);
            self.0
                .lock()
                .unwrap()
                .push((event.player, event.name.to_owned(), uuid));
        }
    }
    let observed = Arc::new(Mutex::new(Vec::new()));
    let mods = vec![ModEntry::new(
        "observe",
        Box::new(Observe(observed.clone())),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        crate::game::native_guest_turn_tests::with_guests(|game| {
            let source = game.entity(12).unwrap();
            let owner = game.living(source).unwrap();
            let previous_actor = game.lan_acting;
            let stack = ItemStack::new("minecraft:snowball", 1);
            let kind = Identifier::parse("minecraft:snowball").unwrap();
            let shot = game
                .spawn_projectile_from_rotation(owner, &kind, &stack, 0.0, 1.5, 1.0)
                .unwrap();
            assert_eq!(game.projectile_owner(shot), Some(source));
            assert_eq!(game.lan_acting, previous_actor);
            assert_eq!(
                *observed.lock().unwrap(),
                [(Some(12), "guest12".to_owned(), Some(12))]
            );
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(12, |guest| {
                    guest.dimension = "minecraft:the_nether".into();
                })
                .unwrap();
            let count = game.creatures.projectiles.len();
            let mut before = game.world.random.clone();
            horizon_client::random_source::set_thread_uniquifier(2709830126447559882).unwrap();
            assert!(
                game.spawn_projectile_from_rotation(owner, &kind, &stack, 0.0, 1.5, 1.0)
                    .is_none()
            );
            assert_eq!(game.creatures.projectiles.len(), count);
            assert_eq!(game.world.random.next_long(), before.next_long());
            assert_eq!(
                horizon_client::random_source::create().next_double(),
                0.6465821602909256
            );
            assert_eq!(observed.lock().unwrap().len(), 1);
        });
    });
}

/// An arrow launched through the owner call is a real arrow made from its
/// ammo: the mob owner is kept, the requested rotation and speed are used,
/// and the ammo's count-one stack and pickup rule follow vanilla's arrow.
#[test]
#[ignore = "daily"]
fn owner_launch_builds_an_arrow_from_its_ammo() {
    use horizon_client::projectiles::ProjectileKind;

    with_game(|game| {
        let kind = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        let mob = Mob::new(21, kind, Vec3::new(0.0, 64.0, 0.0), 0.0);
        game.mobs.push(mob);
        let source = game.entity(21).unwrap();
        let owner = game.living(source).unwrap();
        let eye = game.entity_eye_position(source).unwrap();
        let arrow_type = Identifier::parse("minecraft:arrow").unwrap();
        let stack = ItemStack::new("minecraft:arrow", 8);

        let shot = game
            .spawn_projectile_from_rotation(owner, &arrow_type, &stack, 0.0, 3.0, 0.0)
            .unwrap();
        assert_eq!(game.projectile_owner(shot), Some(source));
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        let ProjectileKind::Arrow {
            base_damage,
            critical,
            effect,
        } = &projectile.kind
        else {
            panic!("expected an arrow projectile");
        };
        assert_eq!(*base_damage, 2.0);
        assert!(!*critical);
        assert!(effect.is_none());
        let arrow = projectile.arrow.as_ref().expect("arrow state");
        assert_eq!(&*arrow.pickup_item.item, "minecraft:arrow");
        assert_eq!(arrow.pickup_item.count, 1);
        assert_eq!(arrow.pickup, horizon_client::arrows::Pickup::Disallowed);
        assert_eq!(arrow.pierce, 0);
        assert!(arrow.fired_from_weapon.is_none());
        assert_eq!(projectile.entity_type(), "minecraft:arrow");
        // Yaw and pitch are zero for this mob: a straight +z shot at speed 3.
        assert!((projectile.position.x - eye[0]).abs() < 1e-9);
        assert!((projectile.position.y - (eye[1] - 0.10000000149011612)).abs() < 1e-9);
        assert!((projectile.position.z - eye[2]).abs() < 1e-9);
        assert!(projectile.velocity.x.abs() < 1e-9);
        assert!(projectile.velocity.y.abs() < 1e-9);
        assert!((projectile.velocity.z - 3.0).abs() < 1e-9);
        assert_eq!(stack.count, 8, "the supplied ammo stack is unchanged");
    });
}

/// Spectral and tipped arrows keep their entity type and effect when made
/// through the owner launch call, and their pickup item is the ammo stack.
#[test]
#[ignore = "daily"]
fn owner_launch_keeps_spectral_and_tipped_arrow_effects() {
    use horizon_client::projectiles::ProjectileKind;

    with_game(|game| {
        let kind = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        game.mobs
            .push(Mob::new(21, kind, Vec3::new(0.0, 64.0, 0.0), 0.0));
        let source = game.entity(21).unwrap();
        let owner = game.living(source).unwrap();
        let arrow_type = Identifier::parse("minecraft:arrow").unwrap();
        let spectral_type = Identifier::parse("minecraft:spectral_arrow").unwrap();

        let spectral_stack = ItemStack::new("minecraft:spectral_arrow", 1);
        let shot = game
            .spawn_projectile_from_rotation(owner, &spectral_type, &spectral_stack, 0.0, 3.0, 0.0)
            .unwrap();
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        assert_eq!(projectile.entity_type(), "minecraft:spectral_arrow");
        let ProjectileKind::Arrow { effect, .. } = &projectile.kind else {
            panic!("expected an arrow projectile");
        };
        assert_eq!(*effect, Some(("minecraft:glowing", 200)));
        let arrow = projectile.arrow.as_ref().unwrap();
        assert!(arrow.is_spectral_type());
        assert_eq!(&*arrow.pickup_item.item, "minecraft:spectral_arrow");

        let tipped = ItemStack::new("minecraft:tipped_arrow", 1).with_potion("minecraft:poison");
        let shot = game
            .spawn_projectile_from_rotation(owner, &arrow_type, &tipped, 0.0, 3.0, 0.0)
            .unwrap();
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        let ProjectileKind::Arrow { effect, .. } = &projectile.kind else {
            panic!("expected an arrow projectile");
        };
        assert!(
            matches!(effect, Some(("minecraft:poison", duration)) if *duration > 0),
            "a tipped arrow keeps its potion effect: {effect:?}"
        );
        assert_eq!(
            &*projectile.arrow.as_ref().unwrap().pickup_item.item,
            "minecraft:tipped_arrow"
        );
    });
}

/// The existing owner launch combination carries a splash potion's whole
/// `potion_contents` (base potion and custom effects) on the projectile.
/// Applying those contents on impact is covered by the potion contents tests.
#[test]
#[ignore = "daily"]
fn owner_launch_carries_custom_splash_potion_contents() {
    use horizon_client::projectiles::ProjectileKind;
    use horizon_core::nbt::Tag;

    with_game(|game| {
        let kind = game
            .res
            .mob_types()
            .get("minecraft:zombie")
            .unwrap()
            .clone();
        game.mobs
            .push(Mob::new(21, kind, Vec3::new(0.0, 64.0, 0.0), 0.0));
        let source = game.entity(21).unwrap();
        let owner = game.living(source).unwrap();

        let mut potion = ItemStack::new("minecraft:splash_potion", 16)
            .with_potion("minecraft:swiftness");
        potion.data_mut().potion_extra.push((
            "custom_effects".into(),
            Tag::List(vec![Tag::compound([
                ("id", Tag::String("minecraft:poison".into())),
                ("duration", Tag::Int(200)),
                ("amplifier", Tag::Int(1)),
            ])]),
        ));
        let potion_type = Identifier::parse("minecraft:splash_potion").unwrap();
        let shot = game
            .spawn_projectile_from_rotation(owner, &potion_type, &potion, 0.0, 1.5, 0.0)
            .unwrap();
        let projectile = game
            .creatures
            .projectiles
            .iter()
            .find(|p| p.id == shot.entity().id())
            .unwrap();
        match &projectile.kind {
            ProjectileKind::Potion(stack, false) => {
                assert_eq!(stack.potion(), Some("minecraft:swiftness"));
                assert_eq!(
                    stack.custom_potion_effects(),
                    vec![("minecraft:poison".to_owned(), 200, 1)]
                );
                assert_eq!(stack.count, 1);
            }
            _ => panic!("expected a splash potion projectile"),
        }
        assert_eq!(potion.count, 16);
        assert_eq!(
            potion.custom_potion_effects(),
            vec![("minecraft:poison".to_owned(), 200, 1)]
        );
    });
}
