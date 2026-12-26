//! World taps keep their ray until the gameplay tick consumes them.
use super::{Game, Screen, pick_view_vector, view_vector};
use horizon_client::Result;
use horizon_client_render::touch;
use std::collections::VecDeque;

pub(super) type Ray = ([f64; 3], [f64; 3]);

struct Tap {
    ray: Ray,
    uses_item: bool,
}

#[derive(Default)]
pub(super) struct PixelTouchInput {
    taps: VecDeque<Tap>,
    action_ray: Option<Ray>,
    hold_ray: Option<Ray>,
    use_down: bool,
    attack_hold: bool,
    attack_started: bool,
    /// When the held attack may click again (`attack_speed`).
    attack_next: Option<std::time::Instant>,
    hotbar: std::collections::BTreeMap<u64, HotbarTouch>,
}

struct HotbarTouch {
    slot: usize,
    stack: Option<horizon_client::items::ItemStack>,
    since: std::time::Instant,
    dropped: bool,
}

impl PixelTouchInput {
    pub(super) fn ray(&self) -> Option<Ray> {
        self.action_ray.or(self.hold_ray)
    }
}

impl Game<'_> {
    /// What the HUD draws for `attackIndicator` (0 off, 1 crosshair, 2 hotbar):
    /// the saved vanilla setting, unless Combat feel Legacy hides it. Touch
    /// controls never change it, so a hidden crosshair keeps the player's
    /// choice (issue #12).
    pub(super) fn attack_indicator_setting(&self) -> u8 {
        if self.pvp_hides_attack_indicator() {
            0
        } else {
            touch::attack_indicator(self.settings.attack_indicator)
        }
    }

    /// Refresh before Started: Look captures this classification when the finger lands.
    pub(super) fn prepare_pixel_touch(&mut self) {
        if !self.touch.settings.experimental_pixel_touch {
            return;
        }
        let (uses_item, projectile, scoped) = self.held().map_or((false, false, false), |stack| {
            let id = &*stack.item;
            (
                touch::item_uses_on_tap(id)
                    || touch::projectile_crosshair(id)
                    || self.consumable(stack).is_some()
                    // On a single-hand server sword blocking is the use
                    // button. A tap or held attack must still hit an entity.
                    || (!self.remote_sword_block(id) && self.held_until_released(stack))
                    || self.items().get(id).is_some_and(|info| info.bundle)
                    || matches!(id, "minecraft:brush" | "minecraft:goat_horn"),
                touch::projectile_crosshair(id),
                id == "minecraft:spyglass",
            )
        });
        let action = self.touch_context_action();
        self.touch.context_use = action.is_some();
        self.touch.context_label = action.map(|verb| horizon_client::lang::get(verb.caption()));
        let boat = self
            .riding
            .is_some_and(|id| self.boats.iter().any(|boat| boat.id == id));
        if (self.touch.boat, self.touch.hud_hidden) != (boat, self.ui.hide_gui) {
            self.touch.clear();
            self.clear_pixel_touch();
        }
        self.touch.boat = boat;
        self.touch.mount_can_jump = self.jumpable_mount();
        self.touch.mount_jump_charge = self.mount.jump_scale;
        self.touch.hud_hidden = self.ui.hide_gui;
        self.touch.hold_uses_item = uses_item;
        self.touch.projectile_crosshair = projectile;
        self.touch.force_crosshair = projectile || scoped;
        self.touch.break_progress = self.mining.as_ref().map_or(0.0, |mining| mining.progress);
    }

    fn pixel_touch_ray(&self, point: [f32; 2]) -> Option<Ray> {
        let (eye, forward) = self.view_aim()?;
        if point == [0.5, 0.5] {
            return Some((eye, forward));
        }
        let (_, yaw, pitch, fov) = self
            .locator_camera
            .unwrap_or_else(|| (eye, self.yaw, self.pitch, self.fov_degrees(1.0, eye)));
        let aspect = self.renderer.as_ref().map_or(16.0 / 9.0, |renderer| {
            f64::from(renderer.config.width.max(1)) / f64::from(renderer.config.height.max(1))
        });
        Some((
            eye,
            touch::screen_direction(
                pick_view_vector(yaw, pitch),
                view_vector(yaw, pitch - 90.0),
                point,
                aspect,
                f64::from(fov),
            ),
        ))
    }

    pub(super) fn capture_pixel_touch_tap(&mut self) {
        if !self.touch.settings.experimental_pixel_touch {
            return;
        }
        if let Some((point, uses_item)) = self.touch.take_tap_with_aim()
            && let Some(ray) = self.pixel_touch_ray(point)
            && self.pixel_touch.taps.len() < 1024
        {
            self.pixel_touch.taps.push_back(Tap { ray, uses_item });
        }
    }

    /// Polls update a hold's ray. They never dispatch a tap or replace its stored ray.
    pub(super) fn poll_pixel_touch(
        &mut self,
        state: &mut horizon_client_render::gamepad::PadState,
    ) {
        if !self.touch.settings.experimental_pixel_touch {
            self.clear_pixel_touch();
            return;
        }
        self.capture_pixel_touch_tap();
        self.pixel_touch.hold_ray = if self.touch.holding {
            self.touch.aim.and_then(|point| self.pixel_touch_ray(point))
        } else {
            None
        };
        if self.touch.holding_use {
            state.triggers[0] = 0.0;
            self.touch.latch_use();
        }
        self.pixel_touch.attack_hold = self.touch.holding && !self.touch.holding_use;
        if self.pixel_touch.attack_hold {
            // The tick queues the initial mining press, so a cancellation
            // before that tick cannot leave an attack click behind.
            self.touch_attack_down = true;
        } else {
            self.pixel_touch.attack_started = false;
            // A release and the next press may be polled between ticks.
            self.pixel_touch.attack_next = None;
        }
    }

    pub(super) fn reconcile_pixel_touch_use(&mut self) {
        if !self.pixel_touch_ready() {
            self.clear_pixel_touch();
            return;
        }
        self.pixel_world_use(
            self.touch.settings.experimental_pixel_touch && self.touch.holding_use,
        );
    }

    pub(super) fn queue_pixel_touch_hold(&mut self) {
        if self.pixel_touch_ready()
            && self.pixel_touch.attack_hold
            && !self.pixel_touch.attack_started
        {
            self.pixel_touch.attack_started = true;
            self.mouse_mapping_click(winit::event::MouseButton::Left);
        }
        self.held_attack_rate();
    }

    /// A held attack at a chosen rate (`attackSpeed`, 5-12 a second): vanilla's
    /// hold waits for the weapon's cooldown, which a touch player cannot see.
    /// Off by default; only a held touch attack repeats.
    fn held_attack_rate(&mut self) {
        let rate = self.touch.settings.attack_speed;
        if rate == 0 || !self.pixel_touch.attack_hold {
            self.pixel_touch.attack_next = None;
            return;
        }
        let interval = std::time::Duration::from_secs_f32(1.0 / f32::from(rate));
        let now = std::time::Instant::now();
        if self.pixel_touch.attack_next.is_none_or(|next| now >= next) {
            // queue_pixel_touch_hold already issued the initial press. A
            // repeat is ordinary input. Only the game action that actually
            // executes can reset a charged weapon, just like a mouse click.
            let repeat = self.pixel_touch.attack_next.is_some();
            self.pixel_touch.attack_next = Some(now + interval);
            if repeat && self.pixel_touch.attack_started {
                self.mouse_mapping_click(winit::event::MouseButton::Left);
            }
        }
    }

    fn pixel_touch_ready(&self) -> bool {
        self.touch.settings.experimental_pixel_touch
            && self.screen == Screen::Playing
            && self.title.is_none()
            && self.sleeping.is_none()
            && !self.gui_takes_touch()
    }

    fn pixel_world_use(&mut self, held: bool) {
        let was_held = std::mem::replace(&mut self.pixel_touch.use_down, held);
        if held {
            self.toggles.0[3].set_down(true, false);
            self.right = self.toggles.is_down(3);
        } else if was_held
            && !self.input_holds("key.use")
            && !self.mouse_mapping_held_elsewhere(
                winit::event::MouseButton::Right,
                horizon_client_input::held::Source::Pad,
            )
        {
            self.toggles.0[3].force_up();
            self.right = self.toggles.is_down(3);
        }
    }

    pub(super) fn clear_pixel_touch(&mut self) {
        self.pixel_world_use(false);
        if self.pixel_touch.attack_hold {
            self.apply_touch_attack(false, false);
        }
        self.pixel_touch = Default::default();
    }

    /// Each tap temporarily owns the target cache, including fluid and entity queries.
    pub(super) fn tick_pixel_taps(
        &mut self,
        mut action: impl FnMut(&mut Self, bool) -> Result<()>,
    ) -> Result<()> {
        if !self.pixel_touch_ready() {
            self.clear_pixel_touch();
            return Ok(());
        }
        for _ in 0..64 {
            let Some(tap) = self.pixel_touch.taps.pop_front() else {
                break;
            };
            if self.using.is_some() {
                continue;
            }
            self.pixel_touch.action_ray = Some(tap.ray);
            self.pick_tick_targets();
            // Surface taps use/place/interact. An entity is attacked unless the
            // item captured at landing is explicitly used by the gesture.
            let use_item =
                tap.uses_item || !self.entity_targeted() || self.touch_context_action().is_some();
            let button = if use_item {
                winit::event::MouseButton::Right
            } else {
                winit::event::MouseButton::Left
            };
            self.pvp_click(button);
            let result = action(self, use_item);
            self.release_tick_targets();
            self.pixel_touch.action_ray = None;
            result?;
            if self.gui_takes_touch() {
                self.clear_pixel_touch();
                break;
            }
        }
        Ok(())
    }

    pub(super) fn pixel_touch_crosshair(&self) -> bool {
        !self.touch.settings.experimental_pixel_touch
            || self.keyboard_mouse_mode()
            || self.ios_gamepad_active
            || self.touch.crosshair()
    }
}

/// A menu gesture keeps its original stack until it commits, so cancellation or
/// a server update cannot split an item that replaced it while the finger held.
pub(super) struct InventoryTouch {
    id: u64,
    slot: usize,
    stack: horizon_client::items::ItemStack,
    origin: [f32; 2],
    point: [f32; 2],
    since: std::time::Instant,
    dragged: bool,
    container: Option<(i32, i32, i32)>,
}

const SPLIT_DELAY: std::time::Duration = std::time::Duration::from_millis(350);

fn split_amount(count: u32, delta: f32) -> u32 {
    (count.div_ceil(2) as f32 + delta * count as f32 / 100.0)
        .round()
        .clamp(1.0, count.max(1) as f32) as u32
}

impl Game<'_> {
    pub(super) fn pixel_hotbar_touch(
        &mut self,
        touch: &winit::event::Touch,
        point: [f32; 2],
        size: [u32; 2],
    ) -> bool {
        use winit::event::TouchPhase;
        if !self.touch.settings.experimental_pixel_touch || self.ui.hide_gui {
            return false;
        }
        let id = touch.id as u64;
        let gui = horizon_client_render::hud::HudBatch::new(size, self.settings.gui_scale_inputs());
        let slot = touch::hotbar_slot(
            gui.width,
            gui.height,
            [point[0] * gui.width, point[1] * gui.height],
        );
        if touch.phase == TouchPhase::Started
            && let Some(slot) = slot
        {
            self.hotbar_presses.push((self.hotbar_seq, slot));
            self.hotbar_seq += 1;
            // Choosing a slot answers with the selection tick, as Horizon PE's hotbar does.
            crate::entry::push_ios_touch_haptic(2);
            self.pixel_touch.hotbar.insert(
                id,
                HotbarTouch {
                    slot,
                    stack: self.inventory[slot].clone(),
                    since: std::time::Instant::now(),
                    dropped: false,
                },
            );
            self.touch.ignore(id);
            return true;
        }
        let Some(gesture) = self.pixel_touch.hotbar.get_mut(&id) else {
            return false;
        };
        match touch.phase {
            TouchPhase::Moved => {
                if let Some(slot) = slot {
                    if gesture.slot != slot {
                        gesture.slot = slot;
                        gesture.stack = self.inventory[slot].clone();
                        gesture.since = std::time::Instant::now();
                        gesture.dropped = false;
                        self.hotbar_presses.push((self.hotbar_seq, slot));
                        self.hotbar_seq += 1;
                        // Choosing a slot answers with the selection tick, as Horizon PE's hotbar does.
                        crate::entry::push_ios_touch_haptic(2);
                    }
                } else {
                    // Leaving the bar cancels the destructive hold until a new slot is selected.
                    gesture.dropped = true;
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.pixel_touch.hotbar.remove(&id);
                self.touch.update(id, point, false, true);
            }
            _ => {}
        }
        true
    }

    pub(super) fn cancel_pixel_hotbar(&mut self, id: u64) {
        self.pixel_touch.hotbar.remove(&id);
    }

    pub(super) fn tick_pixel_hotbar(&mut self) {
        if self.ui.hide_gui {
            self.pixel_touch.hotbar.clear();
            return;
        }
        let mut drop = false;
        for gesture in self.pixel_touch.hotbar.values_mut() {
            if self.inventory[gesture.slot] != gesture.stack {
                gesture.dropped = true;
            }
            if !gesture.dropped
                && gesture.slot == self.selected
                && gesture.since.elapsed().as_millis() >= 650
            {
                gesture.dropped = true;
                drop = true;
            }
        }
        if drop {
            // The normal drop mapping handles local prediction and remote packets.
            self.pad.drop_stack = true;
            self.touch.tap_label("Q");
        }
    }

    /// Recognizes long-hold splitting before the iOS menu-to-mouse adapter.
    /// Other screen widgets keep using the existing adapter and mouse ownership.
    pub(super) fn pixel_inventory_touch(
        &mut self,
        touch: &winit::event::Touch,
        offset: (f64, f64),
    ) -> bool {
        use winit::event::TouchPhase;
        if !self.touch.settings.experimental_pixel_touch
            || !matches!(self.screen, Screen::Inventory | Screen::Creative)
            || self.dialog_open()
        {
            self.pixel_inventory = None;
            return false;
        }
        let Some(size) = self
            .renderer
            .as_ref()
            .map(|r| [r.config.width, r.config.height])
        else {
            return false;
        };
        let batch =
            horizon_client_render::hud::HudBatch::new(size, self.settings.gui_scale_inputs());
        let point = [
            (touch.location.x - offset.0) as f32 / size[0].max(1) as f32 * batch.width,
            (touch.location.y - offset.1) as f32 / size[1].max(1) as f32 * batch.height,
        ];
        if self.menu_mouse_touch.is_some() {
            return false;
        }
        if touch.phase == TouchPhase::Started {
            if self.pixel_inventory.is_some() {
                return true;
            }
            if self.carried.is_some() {
                return false;
            }
            let Some(slot) = self.slot_at(&batch, point[0], point[1]) else {
                return false;
            };
            let Some(stack) = self.slot_view(slot) else {
                return false;
            };
            if stack.count <= 1 || slot == 200 || !self.pick_all_allowed(slot) {
                return false;
            }
            self.pixel_inventory = Some(InventoryTouch {
                id: touch.id as u64,
                slot,
                stack,
                origin: point,
                point,
                since: std::time::Instant::now(),
                dragged: false,
                container: self.container,
            });
            self.cursor = (point[0], point[1]).into();
            return true;
        }
        let Some(mut gesture) = self.pixel_inventory.take() else {
            return false;
        };
        if gesture.id != touch.id as u64 {
            self.pixel_inventory = Some(gesture);
            return true;
        }
        if gesture.container != self.container {
            return true;
        }
        gesture.point = point;
        if touch.phase == TouchPhase::Cancelled {
            return true;
        }
        let moved = (point[0] - gesture.origin[0]).hypot(point[1] - gesture.origin[1]) > 5.0;
        if !gesture.dragged && gesture.since.elapsed() < SPLIT_DELAY && moved {
            if self.slot_view(gesture.slot).as_ref() != Some(&gesture.stack) {
                return true;
            }
            self.cursor = (gesture.origin[0], gesture.origin[1]).into();
            self.inventory_press(false);
            self.inventory_release();
            gesture.dragged = true;
        }
        self.cursor = (point[0], point[1]).into();
        if touch.phase != TouchPhase::Ended {
            self.pixel_inventory = Some(gesture);
            return true;
        }
        if gesture.dragged {
            self.inventory_press(false);
            self.inventory_release();
        } else if gesture.since.elapsed() >= SPLIT_DELAY {
            if self.carried.is_none()
                && self.slot_view(gesture.slot).as_ref() == Some(&gesture.stack)
            {
                use horizon_client::menu::Input;
                let amount = split_amount(gesture.stack.count, point[0] - gesture.origin[0]);
                let half = gesture.stack.count.div_ceil(2);
                let take_half = amount <= half;
                let taken = if take_half { half } else { gesture.stack.count };
                let mut ops = vec![(Some(gesture.slot), i32::from(take_half), Input::Pickup)];
                ops.extend((amount..taken).map(|_| (Some(gesture.slot), 1, Input::Pickup)));
                self.menu_ops(&ops);
                if let Some(key) = self.container {
                    self.container_changed(key);
                }
            }
        } else {
            // A quick tap reaches the same inventory click path as a mouse.
            self.inventory_press(false);
            self.inventory_release();
        }
        true
    }

    pub(super) fn draw_pixel_inventory_touch(
        &mut self,
        batch: &mut horizon_client_render::hud::HudBatch,
    ) {
        let Some(gesture) = self.pixel_inventory.as_ref() else {
            return;
        };
        if !matches!(self.screen, Screen::Inventory | Screen::Creative)
            || gesture.container != self.container
        {
            self.pixel_inventory = None;
            return;
        }
        if gesture.dragged || gesture.since.elapsed() < SPLIT_DELAY {
            return;
        }
        let amount = split_amount(gesture.stack.count, gesture.point[0] - gesture.origin[0]);
        let width = 104.0_f32.min(batch.width - 8.0);
        let x = (gesture.origin[0] - width / 2.0).clamp(4.0, (batch.width - width - 4.0).max(4.0));
        let y = (gesture.origin[1] - 30.0).clamp(4.0, (batch.height - 24.0).max(4.0));
        let atlas = &self.gui.atlas;
        use horizon_client_render::hud::rgba;
        batch.fill(atlas, x, y, width, 22.0, rgba(0, 0, 0, 210));
        batch.fill(
            atlas,
            x + 2.0,
            y + 17.0,
            (width - 4.0) * amount as f32 / gesture.stack.count as f32,
            3.0,
            rgba(100, 220, 90, 255),
        );
        let label = format!("{} / {}", amount, gesture.stack.count);
        let label_width = horizon_client_render::hud::HudBatch::text_width(atlas, &label);
        batch.text(
            atlas,
            &label,
            x + (width - label_width) / 2.0,
            y + 4.0,
            rgba(255, 255, 255, 255),
            true,
        );
    }
}

#[cfg(test)]
mod inventory_touch_tests {
    use super::split_amount;

    #[test]
    fn split_slider_starts_at_half_and_clamps_to_the_original_stack() {
        for count in [2, 3, 16, 63, 64, 99] {
            assert_eq!(split_amount(count, 0.0), count.div_ceil(2));
            assert_eq!(split_amount(count, -1000.0), 1);
            assert_eq!(split_amount(count, 1000.0), count);
            let amounts: Vec<_> = (-100..=100)
                .map(|delta| split_amount(count, delta as f32))
                .collect();
            assert!(amounts.windows(2).all(|pair| pair[0] <= pair[1]));
            assert!(
                amounts
                    .iter()
                    .all(|amount| *amount >= 1 && *amount <= count)
            );
        }
    }
}
