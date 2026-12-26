use super::*;
use glam::{Mat4, Vec2};
use mod_api::PartOverride;
const N: usize = 128;
pub(super) struct Preview {
    pub index: usize,
    pub angle: f32,
    pub zoom: f32,
    pub dirty: bool,
    pub pack: Pack,
    player: Option<super::super::super::ysm::Player>,
    start: u64,
    last: Option<u64>,
}
impl Preview {
    pub fn new(index: usize, pack: Pack, start: u64) -> Self {
        let player = pack.program.as_ref().map(|p| p.player());
        Self {
            index,
            angle: -0.45,
            zoom: 1.,
            dirty: true,
            pack,
            player,
            start,
            last: None,
        }
    }
    pub fn update(
        &mut self,
        host: &mut dyn ClientHost,
        id: &Identifier,
        created: bool,
    ) -> Result<()> {
        let now = host.millis();
        if !self.dirty
            && (self.player.is_none() || self.last.is_some_and(|t| now.saturating_sub(t) < 90))
        {
            return Ok(());
        }
        let pose = self
            .player
            .as_mut()
            .map(|p| {
                let pose = p.sample(
                    now.saturating_sub(self.start) as f32 / 1000.,
                    &Default::default(),
                );
                p.take_effects();
                pose
            })
            .unwrap_or_default();
        let pixels = raster(&self.pack, &pose, self.angle, self.zoom)?;
        if created {
            host.update_dynamic_texture(id, N as u32, N as u32, &pixels)
        } else {
            host.create_dynamic_texture(id, N as u32, N as u32, &pixels)
        }
        .map_err(|e| format!("{e:?}"))?;
        self.last = Some(now);
        self.dirty = false;
        Ok(())
    }
}
fn raster(pack: &Pack, pose: &[PartOverride], angle: f32, zoom: f32) -> Result<Vec<u8>> {
    let mut nodes = vec![(
        &pack.model,
        Mat4::from_rotation_x(0.16) * Mat4::from_rotation_y(angle),
        true,
    )];
    let mut faces = vec![];
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = -lo;
    let mut idx = 0;
    while let Some((part, parent, visible)) = nodes.pop() {
        let over = pose.iter().find(|p| p.index == idx);
        idx += 1;
        let p = over.map_or(part.store_pose(), |o| o.pose);
        let visible = visible && over.map_or(part.visible, |o| o.visible);
        let transform = parent
            * Mat4::from_scale_rotation_translation(
                Vec3::new(p.x_scale, p.y_scale, p.z_scale),
                Quat::from_euler(EulerRot::ZYX, p.z_rot, p.y_rot, p.x_rot),
                Vec3::new(p.x, p.y, p.z),
            );
        let start = nodes.len();
        nodes.extend(part.children().map(|(_, c)| (c, transform, visible)));
        nodes[start..].reverse();
        if !visible || part.skip_draw {
            continue;
        }
        for f in &part.polygons {
            let pts = f.vertices.map(|v| {
                let a = transform.transform_point3(Vec3::from_array(v.pos));
                lo = lo.min(a);
                hi = hi.max(a);
                (a, Vec2::new(v.u, v.v))
            });
            faces.push(pts);
        }
    }
    if faces.is_empty() || !lo.is_finite() || !hi.is_finite() {
        return Err("没有可见网格".into());
    }
    let center = (hi + lo) * 0.5;
    let scale = 112. * zoom / (hi - lo).truncate().max_element().max(0.001);
    let mut z = vec![f32::NEG_INFINITY; N * N];
    let mut out = vec![0; N * N * 4];
    let mut budget = 2_000_000usize;
    let [w, h] = pack.size;
    for face in faces {
        let v = face.map(|(p, uv)| {
            (
                (p - center) * Vec3::new(scale, -scale, 1.) + Vec3::new(64., 64., 0.),
                uv,
            )
        });
        for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
            let [(p, u), (q, t), (r, s)] = [v[a], v[b], v[c]];
            let e = (q - p).truncate();
            let f = (r - p).truncate();
            let area = e.perp_dot(f);
            if area.abs() < 0.0001 {
                continue;
            }
            let min = p.min(q).min(r).floor().max(Vec3::ZERO);
            let max = p.max(q).max(r).ceil().min(Vec3::splat(N as f32));
            let shade = 0.65 + 0.35 * (q - p).cross(r - p).normalize_or_zero().z.abs();
            for y in min.y as usize..max.y as usize {
                for x in min.x as usize..max.x as usize {
                    budget = budget.checked_sub(1).ok_or("预览面重叠过多")?;
                    let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - p.truncate();
                    let i = d.perp_dot(f) / area;
                    let j = e.perp_dot(d) / area;
                    if i < 0. || j < 0. || i + j > 1.00001 {
                        continue;
                    }
                    let depth = p.z + i * (q.z - p.z) + j * (r.z - p.z);
                    let k = y * N + x;
                    if depth <= z[k] {
                        continue;
                    }
                    let uv = (u + (t - u) * i + (s - u) * j).clamp(Vec2::ZERO, Vec2::ONE);
                    let at = (((uv.y * h as f32) as u32).min(h - 1) * w
                        + ((uv.x * w as f32) as u32).min(w - 1))
                        as usize
                        * 4;
                    if pack.pixels[at + 3] == 0 {
                        continue;
                    }
                    z[k] = depth;
                    for ch in 0..3 {
                        out[4 * k + ch] = (pack.pixels[at + ch] as f32 * shade) as u8
                    }
                    out[4 * k + 3] = pack.pixels[at + 3];
                }
            }
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn texture_rotation_and_zoom() {
        let pack = Pack {
            model: geometry(super::super::super::tests::GEO).unwrap(),
            size: [1, 1],
            pixels: vec![255, 0, 0, 255],
            mappings: Value::Null,
            program: None,
        };
        let a = raster(&pack, &[], 0., 1.).unwrap();
        assert!(a.chunks_exact(4).any(|p| p[0] > 0 && p[3] == 255));
        assert_ne!(a, raster(&pack, &[], 1., 1.).unwrap());
        assert_ne!(a, raster(&pack, &[], 0., 0.65).unwrap());
    }
}
