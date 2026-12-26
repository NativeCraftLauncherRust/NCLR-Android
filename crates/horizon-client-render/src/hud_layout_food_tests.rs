//! The food bar follows the local player's food rules (`FoodRules.max_level`): the icon
//! count comes from `HealthHud::max_food`, displayed food is clamped to it, and custom
//! maximums keep vanilla's full/half/shake semantics. The default (20) stays vanilla's
//! ten-icon row.
use super::{GuiDraw, HealthHud, HealthInputs, HeartKind};

const W: i32 = 854;
const H: i32 = 480;
const Y_BASE: i32 = H - 39;
const X_RIGHT: i32 = W / 2 + 91;

/// The right-to-left x of the food icon at column `n`.
fn x_of(n: i32) -> i32 {
    X_RIGHT - n * 8 - 9
}

fn inputs(food: i32, tick: i32, saturation: f32) -> HealthInputs {
    HealthInputs {
        tick,
        millis: 1_000_000,
        health: 20.0,
        max_health: 20.0,
        absorption: 0.0,
        armor: 0,
        food,
        saturation,
        kind: HeartKind::Normal,
        regeneration: false,
        hunger: false,
        hardcore: false,
        damage_cooldown: false,
        air: 300,
        max_air: 300,
        under_water: false,
        vehicle_hearts: 0,
    }
}

/// The food sprites the HUD lays out: `(sprite, x, y)` in draw order.
fn food_draws(
    hud: &mut HealthHud,
    food: i32,
    tick: i32,
    saturation: f32,
) -> Vec<(String, i32, i32)> {
    hud.layout(&inputs(food, tick, saturation), W, H)
        .into_iter()
        .filter_map(|draw| match draw {
            GuiDraw::Sprite { sprite, x, y, .. } if sprite.starts_with("hud/food_") => {
                Some((sprite.into_owned(), x, y))
            }
            _ => None,
        })
        .collect()
}

/// The `x` of each drawn icon, right to left (every icon draws its empty container first).
fn icon_xs(draws: &[(String, i32, i32)]) -> Vec<i32> {
    draws
        .iter()
        .filter(|(sprite, _, _)| sprite == "hud/food_empty")
        .map(|(_, x, _)| *x)
        .collect()
}

/// `(icons, full, half)` draws.
fn counts(draws: &[(String, i32, i32)]) -> (usize, usize, usize) {
    let count = |name: &str| {
        draws
            .iter()
            .filter(|(sprite, _, _)| sprite.as_str() == name)
            .count()
    };
    (
        count("hud/food_empty"),
        count("hud/food_full"),
        count("hud/food_half"),
    )
}

fn ys(draws: &[(String, i32, i32)]) -> Vec<i32> {
    draws.iter().map(|(_, _, y)| *y).collect()
}

#[test]
fn default_max_draws_vanillas_ten_icons() {
    let mut hud = HealthHud::default();
    assert_eq!(hud.max_food, 20);
    let xs: Vec<i32> = (0..10).map(x_of).collect();
    // Food 20: ten empty containers with a full icon on each, right to left.
    let draws = food_draws(&mut hud, 20, 1, 5.0);
    assert_eq!(draws.len(), 20);
    assert_eq!(icon_xs(&draws), xs);
    assert_eq!(counts(&draws), (10, 10, 0));
    assert_eq!(ys(&draws), vec![Y_BASE; 20]);
    // Food 7: three full icons, the fourth half, the rest empty.
    let draws = food_draws(&mut hud, 7, 1, 5.0);
    assert_eq!(icon_xs(&draws), xs);
    assert_eq!(counts(&draws), (10, 3, 1));
    // Food 1: half of the first icon.
    let draws = food_draws(&mut hud, 1, 1, 5.0);
    assert_eq!(icon_xs(&draws), xs);
    assert_eq!(counts(&draws), (10, 0, 1));
    // No food: ten empty icons.
    let draws = food_draws(&mut hud, 0, 1, 5.0);
    assert_eq!(icon_xs(&draws), xs);
    assert_eq!(counts(&draws), (10, 0, 0));
}

#[test]
fn icon_count_and_half_icons_follow_an_even_or_odd_max() {
    let mut hud = HealthHud::default();
    // (max, food, icons, full, half)
    for (max, food, icons, full, half) in [
        (20, 20, 10, 10, 0),
        (6, 6, 3, 3, 0),
        (7, 7, 4, 3, 1),
        (1, 1, 1, 0, 1),
    ] {
        hud.max_food = max;
        let draws = food_draws(&mut hud, food, 1, 5.0);
        assert_eq!(
            icon_xs(&draws),
            (0..icons).map(x_of).collect::<Vec<_>>(),
            "max {max}"
        );
        assert_eq!(counts(&draws), (icons as usize, full, half), "max {max}");
    }
    // Below the maximum the same half-icon rule holds: odd food fills its icon halfway.
    for (max, food, icons, full, half) in [
        (7, 5, 4, 2, 1),
        (7, 4, 4, 2, 0),
        (7, 3, 4, 1, 1),
        (6, 5, 3, 2, 1),
        (6, 1, 3, 0, 1),
        (1, 0, 1, 0, 0),
    ] {
        hud.max_food = max;
        let draws = food_draws(&mut hud, food, 1, 5.0);
        assert_eq!(
            icon_xs(&draws),
            (0..icons).map(x_of).collect::<Vec<_>>(),
            "max {max}, food {food}"
        );
        assert_eq!(
            counts(&draws),
            (icons as usize, full, half),
            "max {max}, food {food}"
        );
    }
}

#[test]
fn food_is_clamped_to_the_maximum_and_shrinking_leaves_no_stale_icons() {
    let mut hud = HealthHud::default();
    // A full vanilla bar: ten icons.
    let full_bar = food_draws(&mut hud, 20, 1, 5.0);
    assert_eq!(counts(&full_bar), (10, 10, 0));
    // The same HUD state at a smaller maximum with over-max food redraws only the three
    // icons of a max-6 bar, all full: nothing lingers from the ten-icon frame.
    hud.max_food = 6;
    let six = food_draws(&mut hud, 20, 1, 5.0);
    assert_eq!(icon_xs(&six), vec![x_of(0), x_of(1), x_of(2)]);
    assert_eq!(counts(&six), (3, 3, 0));
    assert!(six.iter().all(|(_, x, _)| *x >= x_of(2)));
    // Far-over-max and negative food clamp to the same 0..=6 range.
    assert_eq!(food_draws(&mut hud, 1000, 1, 5.0), six);
    let empty = food_draws(&mut hud, -5, 1, 5.0);
    assert_eq!(icon_xs(&empty), vec![x_of(0), x_of(1), x_of(2)]);
    assert_eq!(counts(&empty), (3, 0, 0));
    // A max-7 bar draws four icons, the leftmost at x_of(3), and no further left.
    hud.max_food = 7;
    let seven = food_draws(&mut hud, 20, 1, 5.0);
    assert_eq!(icon_xs(&seven), vec![x_of(0), x_of(1), x_of(2), x_of(3)]);
    assert_eq!(counts(&seven), (4, 3, 1));
    // Growing back to the vanilla maximum restores the ten-icon row.
    hud.max_food = 20;
    assert_eq!(food_draws(&mut hud, 20, 1, 5.0), full_bar);
}

#[test]
fn malformed_max_food_is_clamped_to_one_through_twenty() {
    let mut hud = HealthHud::default();
    // (max_food, icons, full, half) with food 20: values above 20 clamp to the vanilla
    // maximum; zero and negatives clamp to the one-icon minimum.
    for (max, icons, full, half) in [
        (i32::MAX, 10, 10, 0),
        (21, 10, 10, 0),
        (1000, 10, 10, 0),
        (0, 1, 0, 1),
        (-5, 1, 0, 1),
    ] {
        hud.max_food = max;
        let draws = food_draws(&mut hud, 20, 1, 5.0);
        assert_eq!(
            icon_xs(&draws),
            (0..icons).map(x_of).collect::<Vec<_>>(),
            "max {max}"
        );
        assert_eq!(counts(&draws), (icons as usize, full, half), "max {max}");
    }
}

#[test]
fn shake_cadence_uses_the_clamped_displayed_food() {
    let mut hud = HealthHud::default();
    hud.max_food = 6;
    // Food 20 clamps to 6, so the shake modulus is 6 * 3 + 1 = 19: tick 18 is calm.
    let calm = food_draws(&mut hud, 20, 18, 0.0);
    assert_eq!(ys(&calm), vec![Y_BASE; 6]);
    // Tick 19 shakes the three icons. The HUD's tick-seeded random draws 2, 0, 1 for
    // them, so the offsets are +1, -1, 0. Using raw food 20 (modulus 61) would not
    // shake at tick 19 and would leave every icon at Y_BASE.
    let shaking = food_draws(&mut hud, 20, 19, 0.0);
    assert_eq!(
        ys(&shaking),
        vec![
            Y_BASE + 1,
            Y_BASE + 1,
            Y_BASE - 1,
            Y_BASE - 1,
            Y_BASE,
            Y_BASE
        ]
    );
    // With saturation the bar does not shake at all.
    let saturated = food_draws(&mut hud, 20, 19, 1.0);
    assert_eq!(ys(&saturated), vec![Y_BASE; 6]);
}
