//! NclRf private train: real 3D trophy heads with the Java renderer's parameters.
//!
//! Java (26.2) draws the boss entity model's head part over the trophy block:
//! `translate(0.5, 0, 0.5)`, `scale(-1,-1,1)`, then per boss `scale(s)` and
//! `translate(t)`. The converted content models keep absolute head positions, so
//! the head is grounded by its own transformed bounds after those Java steps.
use super::Game;
use glam::{DVec3, Mat4, Quat, Vec3};
use horizon_client::mobs::{Part, anim::Poses, render};
use horizon_client::mesher::Vertex;

pub(crate) struct TrophySpec {
    pub mob: &'static str,
    pub model: &'static str,
    pub part: &'static str,
    pub texture: &'static str,
    /// Java `renderTrophy` scale and translate for a world (non-item) trophy.
    pub scale: f32,
    pub translate: [f32; 3],
    pub wall: bool,
}

pub(crate) const TROPHIES: &[TrophySpec] = &[
    TrophySpec { mob: "lich", model: "twilightforest:trophy_lich#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_lich_head", scale: 1.0, translate: [0.0, 0.25, 0.0], wall: false },
    TrophySpec { mob: "lich", model: "twilightforest:trophy_lich#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_lich_head", scale: 1.0, translate: [0.0, 0.25, 0.0], wall: true },
    TrophySpec { mob: "hydra", model: "twilightforest:trophy_hydra#main", part: "head_1", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_hydra_head", scale: 0.25, translate: [0.0, -1.0, 0.0], wall: false },
    TrophySpec { mob: "hydra", model: "twilightforest:trophy_hydra#main", part: "head_1", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_hydra_head", scale: 0.25, translate: [0.0, -1.0, 0.0], wall: true },
    TrophySpec { mob: "naga", model: "twilightforest:trophy_naga#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_naga_head", scale: 0.5, translate: [0.0, -0.25, 0.0], wall: false },
    TrophySpec { mob: "naga", model: "twilightforest:trophy_naga#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_naga_head", scale: 0.5, translate: [0.0, -0.25, 0.0], wall: true },
    TrophySpec { mob: "snow_queen", model: "twilightforest:trophy_snow_queen#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_snow_queen_head", scale: 1.0, translate: [0.0, 0.0, 0.0], wall: false },
    TrophySpec { mob: "snow_queen", model: "twilightforest:trophy_snow_queen#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_snow_queen_head", scale: 1.0, translate: [0.0, 0.0, 0.0], wall: true },
    TrophySpec { mob: "minoshroom", model: "twilightforest:trophy_minoshroom#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_minoshroom_head", scale: 1.0, translate: [0.0, 0.375, 0.56], wall: false },
    TrophySpec { mob: "minoshroom", model: "twilightforest:trophy_minoshroom#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_minoshroom_head", scale: 1.0, translate: [0.0, 0.375, 0.56], wall: true },
    TrophySpec { mob: "ur_ghast", model: "twilightforest:trophy_ur_ghast#main", part: "body", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_ur_ghast_head", scale: 0.5, translate: [0.0, -1.0, 0.0], wall: false },
    TrophySpec { mob: "ur_ghast", model: "twilightforest:trophy_ur_ghast#main", part: "body", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_ur_ghast_head", scale: 0.5, translate: [0.0, 0.0, 0.0], wall: true },
    TrophySpec { mob: "knight_phantom", model: "twilightforest:trophy_knight_phantom#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_knight_phantom_head", scale: 1.0, translate: [0.0, 0.25, 0.0], wall: false },
    TrophySpec { mob: "knight_phantom", model: "twilightforest:trophy_knight_phantom#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_knight_phantom_head", scale: 1.0, translate: [0.0, 0.25, 0.0], wall: true },
    TrophySpec { mob: "alpha_yeti", model: "twilightforest:trophy_alpha_yeti#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_alpha_yeti_head", scale: 0.2, translate: [0.0, -1.5, 0.0], wall: false },
    TrophySpec { mob: "alpha_yeti", model: "twilightforest:trophy_alpha_yeti#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_alpha_yeti_head", scale: 0.2, translate: [0.0, -1.5, 0.0], wall: true },
    TrophySpec { mob: "quest_ram", model: "twilightforest:trophy_quest_ram#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_quest_ram_head", scale: 0.67, translate: [0.0, 0.5, 0.67], wall: false },
    TrophySpec { mob: "quest_ram", model: "twilightforest:trophy_quest_ram#main", part: "head", texture: "twilightforest:gui/atlases/trophies/twilightforest/block/trophy_quest_ram_head", scale: 0.67, translate: [0.0, 0.5, 0.67], wall: true },
];

pub(crate) fn spec_for(block: &str) -> Option<usize> {
    let stem = block.strip_prefix("twilightforest:")?;
    let wall = stem.ends_with("_wall_trophy");
    let mob = stem
        .strip_suffix("_wall_trophy")
        .or_else(|| stem.strip_suffix("_trophy"))?;
    TROPHIES
        .iter()
        .position(|spec| spec.mob == mob && spec.wall == wall)
}

#[derive(Default)]
pub(crate) struct TrophyModels {
    heads: Vec<Option<Part>>,
    /// Vertical shift that grounds each head on the trophy block after the Java
    /// scale/translate steps (the converted models keep absolute head heights).
    grounds: Vec<f32>,
    /// Extra uniform scale that brings the Java trophy model to a head-sized
    /// block (the entity models keep the mob's own proportions).
    scales: Vec<f32>,
}

fn find_part<'a>(part: &'a Part, name: &str) -> Option<&'a Part> {
    if part.name.eq_ignore_ascii_case(name) {
        return Some(part);
    }
    for child in &part.children {
        if let Some(found) = find_part(child, name) {
            return Some(found);
        }
    }
    None
}

fn pose_matrix(pose: [f32; 9]) -> Mat4 {
    Mat4::from_translation(Vec3::new(pose[0], pose[1], pose[2]) / 16.0)
        * Mat4::from_quat(Quat::from_euler(
            glam::EulerRot::ZYX,
            pose[5],
            pose[4],
            pose[3],
        ))
        * Mat4::from_scale(Vec3::new(pose[6], pose[7], pose[8]))
}

fn bounds(part: &Part, base: Mat4, min: &mut Vec3, max: &mut Vec3) {
    let m = base * pose_matrix(part.pose);
    for poly in &part.polygons {
        for v in poly.vertices {
            let p = m.transform_point3(Vec3::new(v[0], v[1], v[2]) / 16.0);
            *min = min.min(p);
            *max = max.max(p);
        }
    }
    for child in &part.children {
        bounds(child, m, min, max);
    }
}

impl TrophyModels {
    pub(crate) fn load(document: Option<&horizon_client::mobs::EntityModelDocument>) -> Self {
        let mut heads = Vec::new();
        let mut grounds = Vec::new();
        let mut scales = Vec::new();
        for spec in TROPHIES {
            let Some(model) = document.and_then(|doc| doc.model(spec.model)) else {
                heads.push(None);
                grounds.push(0.0);
                scales.push(1.0);
                continue;
            };
            let Some(mut part) = find_part(&model, spec.part).cloned() else {
                heads.push(None);
                grounds.push(0.0);
                scales.push(1.0);
                continue;
            };
            if spec.mob == "hydra" {
                part.pose = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            }
            let base = Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
                * Mat4::from_scale(Vec3::splat(spec.scale))
                * Mat4::from_translation(Vec3::from_array(spec.translate));
            let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            bounds(&part, base, &mut min, &mut max);
            // The trophy head is about half a block tall whatever the mob's own
            // model proportions are; the Java scale/translate keep the look.
            let height = (max.y - min.y).max(0.001);
            let extra = 0.5 / height;
            grounds.push(0.30 - min.y * extra);
            scales.push(extra);
            heads.push(Some(part));
        }
        Self { heads, grounds, scales }
    }

    fn head(&self, index: usize) -> Option<(&Part, f32, f32)> {
        Some((
            self.heads.get(index)?.as_ref()?,
            *self.grounds.get(index)?,
            *self.scales.get(index)?,
        ))
    }
}

impl Game<'_> {
    fn tf_trophy_positions(&self, camera: DVec3) -> Vec<([i32; 3], u8)> {
        let now = self.world.game_time;
        let mut cache = self.tf_trophy_cache.borrow_mut();
        if let Some((tick, list)) = cache.as_ref() {
            if now - *tick < 10 {
                return list.clone();
            }
        }
        let mut list = Vec::new();
        let (cx, cy, cz) = (
            camera.x.floor() as i32,
            camera.y.floor() as i32,
            camera.z.floor() as i32,
        );
        const RADIUS: i32 = 24;
        for x in (cx - RADIUS)..=(cx + RADIUS) {
            for z in (cz - RADIUS)..=(cz + RADIUS) {
                for y in (cy - 20)..=(cy + 12) {
                    let state = self.world.block(x, y, z);
                    let name = &self.res.facts().get(state).name;
                    if !name.starts_with("twilightforest:") {
                        continue;
                    }
                    if let Some(spec) = spec_for(name) {
                        list.push(([x, y, z], spec as u8));
                    }
                }
            }
        }
        *cache = Some((now, list.clone()));
        list
    }

    pub(crate) fn tf_trophy_geometry(&self, camera: DVec3, out: &mut Vec<Vertex>) {
        let positions = self.tf_trophy_positions(camera);
        if positions.is_empty() {
            return;
        }
        let atlas = &self.gui.atlas;
        for (pos, index) in positions {
            let spec = &TROPHIES[index as usize];
            let Some((head, ground, extra)) = self.entity_models.trophy.head(index as usize) else {
                continue;
            };
            let Some(sprite) = atlas.sprites.get(spec.texture).copied() else {
                continue;
            };
            let corner = DVec3::new(pos[0] as f64, pos[1] as f64, pos[2] as f64);
            if (corner + 0.5).distance_squared(camera) > 64.0 * 64.0 {
                continue;
            }
            let origin = Vec3::new(
                pos[0] as f32 - camera.x as f32,
                pos[1] as f32 - camera.y as f32,
                pos[2] as f32 - camera.z as f32,
            );
            let base = Mat4::from_translation(origin + Vec3::new(0.5, ground, 0.5))
                * Mat4::from_scale(Vec3::splat(extra))
                * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))
                * Mat4::from_scale(Vec3::splat(spec.scale))
                * Mat4::from_translation(Vec3::from_array(spec.translate));
            let poses = Poses::new(head);
            render::draw(
                head,
                base,
                &poses,
                [sprite.u0, sprite.v0, sprite.u1, sprite.v1],
                0xFFFF_FFFF,
                0xF0F0,
                0,
                out,
            );
        }
    }
}
