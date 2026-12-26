//! Full-screen map viewer and optional overlay for non-magic maps.
use super::Game;
use horizon_client::hud::{HudBatch, rgba};

/// How many ticks a held map stays up after use (10 seconds).
const HELD_MAP_TICKS: u32 = 200;

impl Game<'_> {
    /// The map `id` held up in front of the camera, titled by `item`.
    pub(super) fn show_held_map(&mut self, id: i32, item: String) {
        self.held_map = Some((id, item, HELD_MAP_TICKS));
    }

    /// Count the held map's display time down.
    pub(super) fn tick_held_map(&mut self) {
        if let Some((_, _, ticks)) = &mut self.held_map {
            *ticks = ticks.saturating_sub(1);
            if *ticks == 0 {
                self.held_map = None;
            }
        }
    }

    /// The held map's item name, from its item id.
    fn map_lang_name(item: &str) -> String {
        let (namespace, path) = item.split_once(':').unwrap_or(("minecraft", item));
        // A blank content map shows the filled map's name once opened.
        let filled = match path {
            "magic_map" => "filled_magic_map",
            "maze_map" => "filled_maze_map",
            "ore_map" => "filled_ore_map",
            "boss_map" => "filled_boss_map",
            other => other,
        };
        horizon_client::lang::get(&format!("item.{namespace}.{filled}"))
    }

    /// A map drawn as a parchment-framed picture with a shadow, its title and
    /// the player's own arrow at the centre.
    fn draw_map_picture(&mut self, batch: &mut HudBatch, id: i32, item: &str, hint: bool) {
        self.draw_map_picture_at(batch, id, item, 1.0, 0.5, hint);
    }

    /// [`Self::draw_map_picture`] with the picture's size/centre as fractions of
    /// the view: `scale` of the full-screen size, `height_frac` of the screen
    /// height for its centre (a held map sits low and to the right by default).
    fn draw_map_picture_at(
        &mut self,
        batch: &mut HudBatch,
        id: i32,
        item: &str,
        scale: f32,
        centre_x_frac: f32,
        hint: bool,
    ) {
        let (w, h) = (batch.width, batch.height);
        let size = ((w.min(h) * 0.86).min(600.0)) * scale;
        let frame = 12.0 * scale;
        let x = w * centre_x_frac - size / 2.0;
        let y = h * 0.55 - size / 2.0;
        let atlas = &self.gui.atlas;
        // Soft shadow, dark wooden border, parchment rim, inner edge.
        batch.fill(
            atlas,
            x - frame - 8.0,
            y - frame - 8.0,
            size + 2.0 * frame + 16.0,
            size + 2.0 * frame + 16.0,
            rgba(0x00, 0x00, 0x00, 0x70),
        );
        batch.fill(
            atlas,
            x - frame,
            y - frame,
            size + 2.0 * frame,
            size + 2.0 * frame,
            rgba(0x3b, 0x2a, 0x16, 0xff),
        );
        batch.fill(
            atlas,
            x - frame + 3.0,
            y - frame + 3.0,
            size + 2.0 * frame - 6.0,
            size + 2.0 * frame - 6.0,
            rgba(0xd9, 0xc4, 0x96, 0xff),
        );
        batch.fill(
            atlas,
            x - 2.0,
            y - 2.0,
            size + 4.0,
            size + 4.0,
            rgba(0x2a, 0x1c, 0x0e, 0xff),
        );
        if let Some(rect) = self.map_texture(id) {
            // Upload this map's pixels in the same batch that draws them: the
            // HUD patch list is staged before the frame's first pass, so a patch
            // pushed here reaches the atlas reliably.
            if let Some(map) = self.maps.data.get(id) {
                let rgba: Vec<u8> = map.colors.iter().flat_map(|&c| crate::game::maps::packed_rgba(c)).collect();
                let (w, h) = (self.gui.atlas.width as f32, self.gui.atlas.height as f32);
                batch.patches.push(horizon_client::font::Patch {
                    x: (rect.u0 * w).round() as u32,
                    y: (rect.v0 * h).round() as u32,
                    width: 128,
                    height: 128,
                    rgba,
                });
            }
            batch.rect_uv(x, y, size, size, rect, u32::MAX);
            // MapRenderer draws decorations in map pixels scaled by the screen.
            self.draw_map_decorations_for(batch, id, x, y, size / 128.0, false);
        }
        let title = Self::map_lang_name(item);
        let tw = HudBatch::text_width(&self.gui.atlas, &title);
        batch.text(
            &self.gui.atlas,
            &title,
            (w - tw) / 2.0,
            y + size + frame + 10.0,
            u32::MAX,
            true,
        );
        if hint {
            let hint = "Press Esc to close";
            let hw = HudBatch::text_width(&self.gui.atlas, hint);
            batch.text(
                &self.gui.atlas,
                hint,
                (w - hw) / 2.0,
                y + size + frame + 30.0,
                rgba(0xc0, 0xc0, 0xc0, 255),
                true,
            );
        }
    }

    /// Only content maps need the extra HUD panel. Vanilla maps and the
    /// Twilight Forest magic map already render in the first-person hands.
    fn hand_map(&self) -> Option<(i32, String)> {
        self.held().into_iter().chain(self.offhand.as_ref()).find_map(|stack| {
            match &*stack.item {
                "minecraft:filled_map" | "minecraft:map"
                | "twilightforest:magic_map" | "twilightforest:filled_magic_map" => None,
                _ => self.map_id_of(stack).map(|id| (id, stack.item.to_string())),
            }
        })
    }

    pub(super) fn draw_held_map(&mut self, batch: &mut HudBatch) {
        let Some((id, item)) = self.hand_map() else {
            return;
        };
        self.tick_held_map_texture(id);
        self.draw_map_picture_at(batch, id, &item, 0.52, 0.72, false);
    }

    /// The full-screen map screen (kept for a `Screen::Map`).
    pub(super) fn draw_map_screen(&mut self, batch: &mut HudBatch, id: i32) {
        let (w, h) = (batch.width, batch.height);
        batch.fill_gradient(
            &self.gui.atlas,
            (0.0, 0.0, w, h),
            rgba(0x10, 0x10, 0x10, 0xC0),
            rgba(0x10, 0x10, 0x10, 0xD0),
        );
        let item = self
            .map_item
            .clone()
            .unwrap_or_else(|| "minecraft:filled_map".to_owned());
        self.draw_map_picture(batch, id, &item, true);
    }
}
