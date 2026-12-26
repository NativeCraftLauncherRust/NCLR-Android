//! Issue #60: a `RenderHandEvent` listener can request the local player's
//! physical left or right first-person arm while the hand holds an item.
//! These run through the real `Game::hand_geometry`, the native hand hook and
//! the generated `BlockEntityDrawContext::draw_local_player_arm` host call.
use super::Game;
use horizon_client::items::ItemStack;
use mod_api::{
    ArmSide, ClientHost, Flow, Hand, Hooks, ModEntry, Mods, PartTransform, RenderArmEvent,
    RenderHandEvent,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

/// What the probe asks each hand event `(side, transform)`, and what the host
/// answered and which arms `RenderArmEvent` was asked to draw.
struct Probe {
    plan: Arc<Mutex<Vec<(ArmSide, PartTransform)>>>,
    answers: Arc<Mutex<Vec<(Hand, Vec<(ArmSide, bool)>)>>>,
    arm_calls: Arc<Mutex<Vec<bool>>>,
    shift_render: Arc<AtomicBool>,
    cancel_arm: Arc<AtomicBool>,
}

struct ArmMod {
    plan: Arc<Mutex<Vec<(ArmSide, PartTransform)>>>,
    answers: Arc<Mutex<Vec<(Hand, Vec<(ArmSide, bool)>)>>>,
    arm_calls: Arc<Mutex<Vec<bool>>>,
    shift_render: Arc<AtomicBool>,
    cancel_arm: Arc<AtomicBool>,
}

#[mod_api::__subscriptions]
impl Hooks for ArmMod {
    fn render_hand(
        &self,
        _: &dyn ClientHost,
        event: &mut RenderHandEvent<'_, '_>,
    ) -> Flow {
        let plan = self.plan.lock().unwrap().clone();
        let mut answers = Vec::with_capacity(plan.len());
        for (side, transform) in plan {
            answers.push((
                side,
                event.draw.draw_local_player_arm(side, transform),
            ));
        }
        self.answers
            .lock()
            .unwrap()
            .push((event.render.hand, answers));
        if self.shift_render.load(Ordering::Relaxed) {
            // A whole-hand pose and an item pose: the requested native arm
            // must stay in the event's starting (sway) hand view space.
            event.render.translation[0] += 1.0;
            event.render.item.translation[0] += 0.25;
        }
        Flow::Continue
    }

    fn render_arm(&self, _: &dyn ClientHost, event: &mut RenderArmEvent<'_>) -> Flow {
        self.arm_calls.lock().unwrap().push(event.left);
        if self.cancel_arm.load(Ordering::Relaxed) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

fn with_arm_mod(
    initial: Vec<(ArmSide, PartTransform)>,
    body: impl FnOnce(&mut Game<'_>, &Probe),
) {
    let probe = Probe {
        plan: Arc::new(Mutex::new(initial)),
        answers: Arc::default(),
        arm_calls: Arc::default(),
        shift_render: Arc::new(AtomicBool::new(false)),
        cancel_arm: Arc::new(AtomicBool::new(false)),
    };
    let hook = ArmMod {
        plan: probe.plan.clone(),
        answers: probe.answers.clone(),
        arm_calls: probe.arm_calls.clone(),
        shift_render: probe.shift_render.clone(),
        cancel_arm: probe.cancel_arm.clone(),
    };
    let mods: Mods = vec![ModEntry::new("arm_probe", Box::new(hook))].into();
    crate::game::api_values::install_parts(&mods).unwrap();
    mod_platform::testing::with_mods(mods, || {
        super::native_entity_refs::tests::with_client_game(|game| body(game, &probe));
    });
}

fn plan(probe: &Probe, calls: Vec<(ArmSide, PartTransform)>) {
    *probe.plan.lock().unwrap() = calls;
    probe.answers.lock().unwrap().clear();
}

fn answers(probe: &Probe) -> Vec<(Hand, Vec<(ArmSide, bool)>)> {
    probe.answers.lock().unwrap().clone()
}

fn hold_sword(game: &mut Game<'_>) {
    game.player = Some(
        horizon_client::motion::PlayerMotion::new(
            game.motion,
            horizon_core::geometry::Vec3::ZERO,
        )
        .unwrap(),
    );
    game.inventory[game.selected] =
        Some(ItemStack::new("minecraft:iron_sword", 1));
    game.tick_player_model();
    game.visible_hands[0].1 = game.inventory[game.selected].clone();
}

fn hold_two_swords(game: &mut Game<'_>) {
    hold_sword(game);
    let off = Some(ItemStack::new("minecraft:iron_sword", 1));
    game.offhand = off.clone();
    game.visible_hands[1].1 = off;
}

fn asked(probe: &Probe, hand: Hand) -> Vec<(ArmSide, bool)> {
    answers(probe)
        .into_iter()
        .find(|(h, _)| *h == hand)
        .map(|(_, a)| a)
        .unwrap_or_default()
}

fn positions(vertices: &[horizon_client::mesher::Vertex]) -> Vec<[f32; 3]> {
    vertices.iter().map(|v| v.pos).collect()
}

#[test]
#[ignore = "daily"]
fn a_requested_arm_uses_the_local_skin_and_adds_a_new_hand_run() {
    with_arm_mod(Vec::new(), |game, probe| {
        hold_sword(game);
        let (base, base_runs) = game.hand_geometry(0.0);
        assert!(!base.is_empty());
        let (sprite, slim) = game.local_player_arm_skin().unwrap();
        assert!(!slim);
        let rect = game.gui.atlas.sprites[sprite];

        plan(
            probe,
            vec![(ArmSide::Right, PartTransform::IDENTITY)],
        );
        let (drawn, runs) = game.hand_geometry(0.0);
        assert_eq!(
            answers(probe),
            [
                (Hand::Main, vec![(ArmSide::Right, true)]),
                (Hand::Off, vec![(ArmSide::Right, false)]),
            ]
        );
        assert!(drawn.len() > base.len(), "the requested arm adds vertices");
        assert_eq!(
            positions(&drawn[..base.len()]),
            positions(&base[..]),
            "the held item is unchanged"
        );
        assert!(drawn[base.len()..].iter().all(|v| {
            (rect.u0..=rect.u1).contains(&v.uv[0]) && (rect.v0..=rect.v1).contains(&v.uv[1])
        }));
        let mut expected_runs = base_runs.clone();
        expected_runs.push((base.len() as u32, 0));
        assert_eq!(runs, expected_runs, "the arm is a hand run with no item id");
        assert!(
            probe.arm_calls.lock().unwrap().contains(&false),
            "the requested right arm fires RenderArmEvent on the right side"
        );

        // Wide and slim use the same native first-person arm mesh as the
        // empty-hand path, with the current skin rect and no cached sprite.
        game.player_model.as_mut().unwrap().slim = true;
        assert!(game.local_player_arm_skin().unwrap().1);
        plan(
            probe,
            vec![(ArmSide::Right, PartTransform::IDENTITY)],
        );
        let (slim_drawn, _) = game.hand_geometry(0.0);
        assert!(slim_drawn.len() > base.len());
        assert!(asked(probe, Hand::Main)[0].1);
    });
}

#[test]
#[ignore = "daily"]
fn left_and_right_arms_are_independent_and_both_can_be_requested() {
    with_arm_mod(Vec::new(), |game, probe| {
        hold_two_swords(game);
        let (base, base_runs) = game.hand_geometry(0.0);
        assert!(!base.is_empty());

        plan(probe, vec![(ArmSide::Left, PartTransform::IDENTITY)]);
        let (left, _) = game.hand_geometry(0.0);
        plan(probe, vec![(ArmSide::Right, PartTransform::IDENTITY)]);
        let (right, _) = game.hand_geometry(0.0);
        plan(
            probe,
            vec![
                (ArmSide::Left, PartTransform::IDENTITY),
                (ArmSide::Right, PartTransform::IDENTITY),
            ],
        );
        let (both, both_runs) = game.hand_geometry(0.0);

        assert_eq!(
            answers(probe),
            [
                (
                    Hand::Main,
                    vec![(ArmSide::Left, true), (ArmSide::Right, true)]
                ),
                (
                    Hand::Off,
                    vec![(ArmSide::Left, false), (ArmSide::Right, false)]
                ),
            ]
        );
        assert!(left.len() > base.len() && right.len() > base.len());
        assert_ne!(
            positions(&left[base.len()..]),
            positions(&right[base.len()..]),
            "left and right are mirrored/physical arms"
        );
        assert_eq!(
            both.len() - base.len(),
            (left.len() - base.len()) + (right.len() - base.len()),
            "both arms are appended, not duplicated"
        );
        assert_eq!(both_runs.len(), base_runs.len() + 2);
        assert!(both_runs[base_runs.len()..].iter().all(|&(_, id)| id == 0));
        assert_eq!(positions(&both[..base.len()]), positions(&base[..]));

        // The physical side is independent of which inventory hand occupies it.
        game.settings.main_hand_left = true;
        plan(
            probe,
            vec![
                (ArmSide::Left, PartTransform::IDENTITY),
                (ArmSide::Right, PartTransform::IDENTITY),
            ],
        );
        let _ = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Left, true), (ArmSide::Right, true)]
        );
    });
}

#[test]
#[ignore = "daily"]
fn arm_transform_is_validated_around_the_arm_pose_and_not_the_hand_pose() {
    with_arm_mod(Vec::new(), |game, probe| {
        hold_sword(game);
        let (base, _) = game.hand_geometry(0.0);

        let mut nan = PartTransform::IDENTITY;
        nan.translation[0] = f32::NAN;
        let mut inf = PartTransform::IDENTITY;
        inf.rotation[1] = f32::INFINITY;
        let mut zero = PartTransform::IDENTITY;
        zero.scale = 0.0;
        let mut negative = PartTransform::IDENTITY;
        negative.scale = -1.0;
        plan(
            probe,
            vec![
                (ArmSide::Left, nan),
                (ArmSide::Left, inf),
                (ArmSide::Left, zero),
                (ArmSide::Left, negative),
                (ArmSide::Left, PartTransform::IDENTITY),
            ],
        );
        let (drawn, _) = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![
                (ArmSide::Left, false),
                (ArmSide::Left, false),
                (ArmSide::Left, false),
                (ArmSide::Left, false),
                (ArmSide::Left, true),
            ],
            "invalid transforms are refused and do not consume the side"
        );
        assert!(drawn.len() > base.len());
        assert!(
            asked(probe, Hand::Off)
                .iter()
                .all(|(_, accepted)| !accepted),
            "the later hand cannot accept the duplicate physical side"
        );

        // Same draw, same side: first wins.
        let mut moved = PartTransform::IDENTITY;
        moved.translation = [0.25, 0.125, 0.0];
        moved.rotation = [0.0, 0.0, 15.0];
        moved.scale = 1.2;
        plan(
            probe,
            vec![
                (ArmSide::Left, PartTransform::IDENTITY),
                (ArmSide::Left, moved),
            ],
        );
        let (first_wins, _) = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Left, true), (ArmSide::Left, false)]
        );
        plan(probe, vec![(ArmSide::Left, moved)]);
        let (moved_arm, _) = game.hand_geometry(0.0);
        assert_eq!(moved_arm.len(), first_wins.len());
        assert_eq!(positions(&first_wins[..base.len()]), positions(&base[..]));
        assert_eq!(
            positions(&moved_arm[..base.len()]),
            positions(&first_wins[..base.len()])
        );
        assert_ne!(
            positions(&moved_arm[base.len()..]),
            positions(&first_wins[base.len()..]),
            "translation/rotation/scale move only the requested arm"
        );

        // Moving the whole hand and item (`render.translation`/`render.item`)
        // does not move the requested arm: its base is the draw's sway space.
        probe.shift_render.store(true, Ordering::Relaxed);
        plan(probe, Vec::new());
        let (shifted_base, _) = game.hand_geometry(0.0);
        plan(probe, vec![(ArmSide::Left, PartTransform::IDENTITY)]);
        let (shifted, _) = game.hand_geometry(0.0);
        assert_eq!(shifted.len(), drawn.len());
        assert_ne!(
            positions(&shifted[..base.len()]),
            positions(&base[..]),
            "the item followed the hand pose"
        );
        assert_eq!(
            positions(&shifted[..base.len()]),
            positions(&shifted_base[..])
        );
        assert_eq!(
            positions(&shifted[base.len()..]),
            positions(&drawn[base.len()..]),
            "the requested arm ignores render.translation and render.item"
        );
        probe.shift_render.store(false, Ordering::Relaxed);

        // A requested arm runs RenderArmEvent; a cancel leaves out its mesh.
        probe.arm_calls.lock().unwrap().clear();
        plan(probe, vec![(ArmSide::Right, PartTransform::IDENTITY)]);
        let (uncancelled, _) = game.hand_geometry(0.0);
        assert!(uncancelled.len() > base.len());
        assert!(
            probe.arm_calls.lock().unwrap().contains(&false),
            "the requested right arm is offered to RenderArmEvent"
        );
        probe.cancel_arm.store(true, Ordering::Relaxed);
        probe.arm_calls.lock().unwrap().clear();
        let (cancelled, _) = game.hand_geometry(0.0);
        assert_eq!(cancelled.len(), base.len(), "cancelled default arm draws nothing");
        assert!(
            probe.arm_calls.lock().unwrap().contains(&false),
            "RenderArmEvent still sees the requested arm"
        );
    });
}

#[test]
#[ignore = "daily"]
fn arm_requests_are_refused_for_a_map_invisible_player_and_hidden_hand() {
    with_arm_mod(Vec::new(), |game, probe| {
        hold_sword(game);
        let (base, _) = game.hand_geometry(0.0);

        // A held map draws its own arms: no explicit arm is accepted and the
        // original map geometry is unchanged.
        let mut map = ItemStack::new("minecraft:filled_map", 1);
        map.data_mut().map_id = Some(3);
        game.inventory[game.selected] = Some(map.clone());
        game.visible_hands[0].1 = Some(map);
        plan(probe, Vec::new());
        let (map_base, _) = game.hand_geometry(0.0);
        plan(probe, vec![(ArmSide::Right, PartTransform::IDENTITY)]);
        let (map_drawn, _) = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Right, false)],
            "a held map refuses the native arm request"
        );
        assert_eq!(map_drawn.len(), map_base.len());
        assert_eq!(positions(&map_drawn), positions(&map_base));

        // Invisible: the requested arm is refused and no geometry is added.
        hold_sword(game);
        let id = horizon_client::brewing::effect("minecraft:invisibility")
            .unwrap()
            .id;
        game.potions
            .effects
            .add(horizon_client::effects::EffectInstance::new(id, 3600, 0));
        assert!(game.own_invisible());
        plan(probe, Vec::new());
        let (invisible_base, _) = game.hand_geometry(0.0);
        plan(probe, vec![(ArmSide::Right, PartTransform::IDENTITY)]);
        let (invisible_drawn, _) = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Right, false)],
            "an invisible player refuses the requested arm"
        );
        assert_eq!(invisible_drawn.len(), invisible_base.len());

        // A bow being drawn hides the off hand. With the default main-hand
        // layout the off-hand physical side is Left: the main event can still
        // request Right, but Left is refused because that hand is hidden.
        game.potions.effects = Default::default();
        assert!(!game.own_invisible());
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:bow", 1));
        game.visible_hands[0].1 = Some(ItemStack::new("minecraft:bow", 1));
        game.using = Some((game.selected, 0));
        assert_eq!(game.hands_shown(), [true, false]);
        plan(
            probe,
            vec![
                (ArmSide::Left, PartTransform::IDENTITY),
                (ArmSide::Right, PartTransform::IDENTITY),
            ],
        );
        let (bow, _) = game.hand_geometry(0.0);
        assert_eq!(
            answers(probe),
            [(
                Hand::Main,
                vec![(ArmSide::Left, false), (ArmSide::Right, true)]
            )],
            "the hidden off-hand arm is refused while the shown main arm is accepted"
        );
        assert!(bow.len() > base.len());

        // F1/hidden hands skip the whole first-person path: no event, no request.
        game.using = None;
        game.ui.hide_gui = true;
        game.ui.show_hand_when_hidden = false;
        probe.answers.lock().unwrap().clear();
        let (hidden, _) = game.hand_geometry(0.0);
        assert!(hidden.is_empty());
        assert!(answers(probe).is_empty());

        // Empty main hand: its natural default arm is already drawn on the
        // physical main side. Requesting that side is refused and draws no
        // duplicate; the other physical side can still be requested.
        game.ui.set_hud_mode(mod_api::HudMode::AllVisible);
        game.visible_hands[0].1 = None;
        game.visible_hands[1].1 = None;
        game.inventory[game.selected] = None;
        game.offhand = None;
        game.using = None;
        plan(probe, Vec::new());
        let (natural_base, _) = game.hand_geometry(0.0);
        assert!(!natural_base.is_empty(), "the empty main hand's arm draws");
        plan(probe, vec![(ArmSide::Right, PartTransform::IDENTITY)]);
        let (natural_dup, _) = game.hand_geometry(0.0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Right, false)],
            "the naturally drawn main arm refuses a duplicate request"
        );
        assert_eq!(positions(&natural_dup), positions(&natural_base));
        plan(probe, vec![(ArmSide::Left, PartTransform::IDENTITY)]);
        let (natural_both, _) = game.hand_geometry(0.0);
        assert_eq!(asked(probe, Hand::Main), vec![(ArmSide::Left, true)]);
        assert!(
            natural_both.len() > natural_base.len(),
            "the other physical arm can be added beside the natural main arm"
        );

        // Combat feel Legacy hides the shield's off hand while the sword is
        // held up. Its physical arm request is refused; the shown main arm is
        // still accepted.
        horizon_hooks::engine::set_seat(17);
        horizon_hooks::look::update(|look| look.legacy_pose = true);
        game.screen = super::Screen::Playing;
        game.right = true;
        hold_sword(game);
        game.offhand = Some(ItemStack::new("minecraft:shield", 1));
        game.visible_hands[1].1 = game.offhand.clone();
        assert!(game.pvp_legacy_look());
        plan(probe, Vec::new());
        let (legacy_base, _) = game.hand_geometry(0.0);
        plan(
            probe,
            vec![
                (ArmSide::Left, PartTransform::IDENTITY),
                (ArmSide::Right, PartTransform::IDENTITY),
            ],
        );
        let (legacy_drawn, _) = game.hand_geometry(0.0);
        horizon_hooks::look::engine::reset(17);
        horizon_hooks::engine::set_seat(0);
        assert_eq!(
            asked(probe, Hand::Main),
            vec![(ArmSide::Left, false), (ArmSide::Right, true)],
            "legacy block hides the off-hand physical arm only"
        );
        assert!(legacy_drawn.len() > legacy_base.len());
    });
}
