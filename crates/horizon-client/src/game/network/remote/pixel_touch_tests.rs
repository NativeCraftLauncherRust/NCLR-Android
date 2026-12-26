//! Exercise world gestures through a real Game and its existing interaction fixture.
use super::*;
use horizon_client::gamepad::PadState;
use horizon_client_render::hud_layout;
use horizon_client_render::touch::{Control, Mode, TouchControls};

struct NoEventLoop;
impl crate::game::event_loop::EventLoopCtl for NoEventLoop {
    fn exit(&self) {
        panic!("touch input must keep the game running");
    }
    fn set_control_flow(&self, _: winit::event_loop::ControlFlow) {}
}

fn pixel_game(game: &mut Game<'_>) {
    game.touch = TouchControls::default();
    game.touch.settings.experimental_pixel_touch = true;
    game.touch.settings.mode = Mode::Crosshair;
    game.touch.settings.split_controls = true;
    game.focused = true;
    game.yaw = 180.0;
    game.pitch = 0.0;
    game.locator_camera = None;
    game.settings.fov = 70.0;
    // This fixture has not advanced Camera.tick. Its zero default modifier
    // would collapse every off-centre ray onto the crosshair.
    game.view.fov_modifier = 1.0;
    game.view.old_fov_modifier = 1.0;
    game.forced_hit = None;
}

fn stone_targets(game: &mut Game<'_>) {
    let stone = game
        .pack
        .assets
        .registry
        .default_state("minecraft:stone")
        .unwrap();
    game.world.set(0, 65, 0, stone).unwrap();
    game.world.set(1, 65, 0, stone).unwrap();
}

fn tap(game: &mut Game<'_>, id: u64, point: [f32; 2]) {
    game.prepare_pixel_touch();
    game.touch.update(id, point, true, false);
    game.touch.update(id, point, false, true);
    game.capture_pixel_touch_tap();
}

/// The production frame order, including pad releases after touch polling.
fn frame(game: &mut Game<'_>) {
    game.prepare_pixel_touch();
    let mut state = game.touch.poll_state();
    game.poll_pixel_touch(&mut state);
    let attack = state.triggers[1] > 0.1 || game.touch.extra_attack_held();
    state.triggers[1] = 0.0;
    game.pad.inject_state(state);
    game.apply_touch_attack(attack, false);
    game.poll_pads(&NoEventLoop);
    game.reconcile_pixel_touch_use();
}

#[test]
#[ignore = "daily"]
fn touchpad_sprint_switches_while_joystick_keeps_moving() {
    for trigger in ["tap", "hold"] {
        with_pressing_game(|game, _, _| {
            let home = tempfile::tempdir().unwrap();
            std::fs::write(
                home.path().join("touchpad.json"),
                format!(r#"{{"version":1,"buttonModesVersion":1,"movement":"joystick","layouts":{{"world":[
                    {{"id":"sprint","x":0.30,"y":0.90,"width":0.16,"height":0.16,"trigger":"{trigger}"}}
                ]}}}}"#),
            )
            .unwrap();
            game.touch = TouchControls::load_ios_controller(Some(home.path()), Some("touchpad"));
            game.touch.viewport(844, 390);
            game.focused = true;
            game.remote.as_mut().unwrap().level_load.finish();

            // Editable controls use the touchpad edge dispatcher, not the
            // built-in Bedrock layout's TouchControls::update path.
            use horizon_client_render::touch::touchpad::{Context, Edge, Input};
            use winit::event::TouchPhase::{Ended, Moved, Started};
            game.touch.reset_touchpad(Some(Context::World));
            let movement = [0.14, 0.74];
            let forward = [0.14, 0.52];
            let sprint = [0.30, 0.90];
            game.touch.settings.sprint_with_joystick = false;
            assert_eq!(game.touch.control_at(movement), Some(Control::Move));
            assert_eq!(game.touch.control_at(sprint), Some(Control::Sprint));
            let contact = |game: &mut Game<'_>, id, phase, point| {
                let delivery =
                    game.touch
                        .touchpad_contact(id, phase, point, std::time::Instant::now());
                assert!(delivery.consumed);
                for edge in delivery.edges {
                    match edge {
                        Edge::Press(Input::Builtin(control)) => {
                            game.touch.activate_touchpad_control(control, true)
                        }
                        Edge::Release(Input::Builtin(control)) => {
                            game.touch.activate_touchpad_control(control, false)
                        }
                        _ => {}
                    }
                }
            };
            contact(game, 1, Started, movement);
            contact(game, 1, Moved, forward);
            frame(game);
            let stick = game.pad_move().unwrap();
            assert!(stick[1] > 0.5);

            let assert_tick = |game: &mut Game<'_>, expected| {
                frame(game);
                assert_eq!(game.pad_move(), Some(stick));
                game.tick_local_player(Vec::new(), Vec3::ZERO, 7, None).unwrap();
                let player = game.player.as_ref().unwrap();
                assert_eq!(player.sprinting, expected, "trigger: {trigger}");
                assert_eq!(player.has_sprint_modifier(), expected);
                assert_ne!(game.remote.as_ref().unwrap().last_input & 1, 0);
            };
            // In buttonModesVersion 1 Tap is momentary and Hold latches.
            for (finger, active) in (2..6).zip([true, false, true, false]) {
                contact(game, finger, Started, sprint);
                assert_tick(game, trigger == "tap" || active);
                contact(game, finger, Ended, sprint);
                assert_tick(game, trigger == "hold" && active);
                assert_tick(game, trigger == "hold" && active);
            }
        });
    }
}

#[test]
#[ignore = "daily"]
fn queued_pixel_taps_keep_distinct_offcenter_targets_until_tick() {
    with_pressing_game(|game, _, _| {
        pixel_game(game);
        stone_targets(game);
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:stone", 8));
        tap(game, 1, [0.65, 0.5]);
        tap(game, 2, [0.5, 0.5]);
        for _ in 0..4 {
            frame(game);
        }
        assert!(game.touch.aim.is_none());
        let mut targets = Vec::new();
        game.tick_pixel_taps(|game, use_item| {
            assert!(use_item);
            targets.push(game.pick().unwrap().pos);
            Ok(())
        })
        .unwrap();
        assert_eq!(targets, [[1, 65, 0], [0, 65, 0]]);
        game.tick_pixel_taps(|_, _| panic!("tap must be consumed once"))
            .unwrap();
        assert_eq!(game.pick().unwrap().pos, [0, 65, 0]);
    });
}

#[test]
#[ignore = "daily"]
fn pixel_surface_tap_reaches_remote_use_once_at_tick() {
    with_pressing_game(|game, packets, _| {
        pixel_game(game);
        stone_targets(game);
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:stone", 8));
        tap(game, 1, [0.65, 0.5]);
        for _ in 0..4 {
            frame(game);
        }
        assert!(sent(packets).is_empty());
        game.remote_handle_input();
        let first = sent(packets);
        assert_eq!(
            first
                .iter()
                .filter(|p| p.as_str() == "minecraft:use_item_on")
                .count(),
            1
        );
        for _ in 0..4 {
            frame(game);
            game.remote_handle_input();
        }
        assert!(sent(packets).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn pixel_world_use_survives_pad_release_and_releases_with_toggle_use() {
    with_pressing_game(|game, packets, _| {
        pixel_game(game);
        game.settings.toggle_use = true;
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:bow", 1));
        game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 16));
        // Give the pad a use press whose release is delivered during the next frame.
        let mut pad = PadState::default();
        pad.triggers[0] = 1.0;
        game.pad.inject_state(pad);
        game.poll_pads(&NoEventLoop);
        game.remote_handle_input();
        sent(packets);
        game.prepare_pixel_touch();
        assert!(game.touch.hold_uses_item);
        game.touch.update(1, [0.65, 0.5], true, false);
        std::thread::sleep(std::time::Duration::from_millis(360));
        game.ticks += 1;
        frame(game);
        assert!(game.touch.holding_use);
        assert!(game.right, "a pad release must not end the world hold");
        game.remote_handle_input();
        for _ in 0..3 {
            frame(game);
            game.remote_handle_input();
        }
        assert!(!sent(packets).iter().any(|p| p == "minecraft:use_item"));
        game.touch.update(1, [0.65, 0.5], false, true);
        frame(game);
        assert!(!game.right, "touch release must clear the use toggle");
        game.remote_handle_input();
        assert!(game.using.is_none());
        assert_eq!(sent(packets), ["minecraft:player_action"]);
    });
}

#[test]
#[ignore = "daily"]
fn cancelling_pixel_charge_releases_owned_use() {
    with_pressing_game(|game, packets, _| {
        pixel_game(game);
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:bow", 1));
        game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 16));
        game.prepare_pixel_touch();
        game.touch.update(1, [0.65, 0.5], true, false);
        std::thread::sleep(std::time::Duration::from_millis(360));
        frame(game);
        game.remote_handle_input();
        assert!(game.using.is_some());
        sent(packets);
        game.clear_pixel_touch();
        game.touch.cancel(1);
        frame(game);
        game.remote_handle_input();
        assert!(game.using.is_none());
        assert!(!game.right);
        assert_eq!(sent(packets), ["minecraft:player_action"]);
    });
}

#[test]
#[ignore = "daily"]
fn pixel_drag_cancel_and_menu_discard_actions() {
    with_pressing_game(|game, packets, _| {
        pixel_game(game);
        stone_targets(game);
        game.touch.update(1, [0.65, 0.5], true, false);
        game.touch.update(1, [0.75, 0.5], false, false);
        game.touch.update(1, [0.75, 0.5], false, true);
        game.capture_pixel_touch_tap();
        game.touch.update(2, [0.65, 0.5], true, false);
        game.touch.cancel(2);
        game.capture_pixel_touch_tap();
        frame(game);
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
        tap(game, 3, [0.65, 0.5]);
        game.screen = Screen::Inventory;
        game.remote_handle_input();
        game.screen = Screen::Playing;
        frame(game);
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn pixel_item_classification_and_crosshair_follow_held_item() {
    with_pressing_game(|game, _, _| {
        pixel_game(game);
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:stone", 8));
        game.prepare_pixel_touch();
        assert!(!game.touch.hold_uses_item);
        assert!(!game.pixel_touch_crosshair());
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:apple", 1));
        game.prepare_pixel_touch();
        assert!(game.touch.hold_uses_item);
        assert!(!game.pixel_touch_crosshair());
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:bow", 1));
        game.prepare_pixel_touch();
        assert!(game.touch.hold_uses_item);
        assert!(game.touch.projectile_crosshair);
        assert!(game.pixel_touch_crosshair());
        game.touch.settings.experimental_pixel_touch = false;
        assert!(game.pixel_touch_crosshair());
    });
}

/// Issue #12: hiding the touch crosshair keeps the player's attack-indicator
/// setting. The centre indicator still draws where the crosshair was, and the
/// hotbar gauge only appears when the setting asks for it.
#[test]
#[ignore = "daily"]
fn hidden_touch_crosshair_keeps_the_attack_indicator_setting() {
    with_pressing_game(|game, _, _| {
        pixel_game(game);
        assert!(!game.pixel_touch_crosshair(), "the pixel scheme hides its crosshair");
        for (setting, want) in [(1, 1), (2, 2), (0, 0)] {
            game.settings.attack_indicator = setting;
            assert_eq!(game.attack_indicator_setting(), want);
            assert_eq!(game.settings.attack_indicator, setting, "the saved setting is untouched");
        }

        let attack = Some(0.5);
        assert!(
            hud_layout::crosshair_attack(854, 480, attack, false)
                .iter()
                .any(
                    |draw| matches!(draw, hud_layout::GuiDraw::Sprite { sprite, .. }
                if sprite.ends_with("crosshair_attack_indicator_background"))
                )
        );
        assert!(
            hud_layout::crosshair_attack(854, 480, None, false).is_empty(),
            "no indicator sprites when the setting is off"
        );
        assert!(
            !hud_layout::crosshair_attack(854, 480, attack, false)
                .iter()
                .any(
                    |draw| matches!(draw, hud_layout::GuiDraw::Sprite { sprite, .. }
                if sprite == "hud/crosshair")
                )
        );

        // Switching to keyboard and mouse restores vanilla's crosshair unchanged.
        for setting in [0, 1, 2] {
            game.touch.settings.experimental_pixel_touch = true;
            game.settings.attack_indicator = setting;
            game.touch.settings.experimental_pixel_touch = false;
            assert!(game.pixel_touch_crosshair());
            assert_eq!(game.attack_indicator_setting(), setting);
            assert_eq!(game.settings.attack_indicator, setting);
        }
    });
}

/// Aim follows active input even when the controller is set to keep touch controls visible.
#[test]
fn active_gamepad_shows_the_pixel_crosshair() {
    with_pressing_game(|game, _, _| {
        pixel_game(game);
        assert!(!game.pixel_touch_crosshair(), "touch alone hides the pixel crosshair");
        game.ios_gamepad_active = true;
        assert!(game.gamepad_hides_touch());
        assert!(game.pixel_touch_crosshair());
        game.settings.controller.hide_touch_controls = false;
        assert!(!game.gamepad_hides_touch());
        assert!(game.pixel_touch_crosshair());
        game.ios_gamepad_active = false;
        game.ios_keyboard_mouse_mode = true;
        assert!(game.pixel_touch_crosshair());
    });
}
