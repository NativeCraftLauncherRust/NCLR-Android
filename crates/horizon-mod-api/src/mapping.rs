use super::*;
use glam::{EulerRot, Mat4, Quat, Vec3};
use mod_api::{ClientHost, Identifier, ParticleKey, ParticleOptions};

struct Locator {
    path: Vec<(usize, PartPose)>,
    offset: Vec3,
}
/// Compile once per model. Coordinates are ModelPart-local texels.
#[derive(Default)]
pub struct Resources {
    sounds: Map<String, String>,
    particles: Map<String, ParticleKey>,
    locators: Map<String, Locator>,
}
fn xyz(v: &Value) -> Result<Vec3> {
    let [x, y, z] = list(v)? else {
        return Err("expected xyz".into());
    };
    Ok(Vec3::new(number(x)?, number(y)?, number(z)?))
}
impl Resources {
    /// Resolve a JSON map against the model and the mod's registered particle keys.
    pub fn compile(
        model: &ModelPart,
        json: &[u8],
        mut key: impl FnMut(&str) -> Option<ParticleKey>,
    ) -> Result<Self> {
        if json.len() > 262144 {
            return Err("mapping limit".into());
        }
        let data: Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
        obj(&data)?;
        let (_, names) = bind(model)?;
        let mut res = Self::default();
        let mut pending = vec![(model, vec![])];
        let mut paths = vec![];
        while let Some((part, mut path)) = pending.pop() {
            path.push((paths.len(), part.store_pose()));
            let start = pending.len();
            for (_, child) in part.children() {
                pending.push((child, path.clone()))
            }
            pending[start..].reverse();
            paths.push(path);
        }
        for field in ["locators", "sound_effects", "particle_effects"] {
            let Some(map) = data.get(field) else { continue };
            if obj(map)?.len() > 256 {
                return Err("mapping count".into());
            }
            for (alias, value) in obj(map)? {
                if alias.is_empty() || alias.len() > 256 {
                    return Err("invalid alias".into());
                }
                if field == "locators" {
                    let bone = value["bone"].as_str().ok_or("locator bone")?;
                    let path = names
                        .get(bone)
                        .and_then(|i| paths.get(*i))
                        .ok_or_else(|| format!("unknown or ambiguous bone {bone}"))?;
                    let offset = value
                        .get("offset")
                        .map(xyz)
                        .transpose()?
                        .unwrap_or(Vec3::ZERO);
                    res.locators.insert(
                        alias.clone(),
                        Locator {
                            path: path.clone(),
                            offset,
                        },
                    );
                } else {
                    let id = value
                        .as_str()
                        .filter(|id| Identifier::parse_namespaced(id).is_some())
                        .ok_or("expected namespaced resource")?;
                    if field == "sound_effects" {
                        res.sounds.insert(alias.clone(), id.into());
                    } else {
                        res.particles.insert(
                            alias.clone(),
                            key(id).ok_or_else(|| format!("unregistered particle {id}"))?,
                        );
                    }
                }
            }
        }
        Ok(res)
    }
    /// Resolve an animated locator using the same ZYX rotations and texel scale as kept_model.
    pub fn position(
        &self,
        name: &str,
        pose: &[PartOverride],
        origin: [f64; 3],
        yaw: f32,
        scale: f32,
    ) -> Option<[f64; 3]> {
        let loc = self.locators.get(name)?;
        let mut transform =
            Mat4::from_rotation_y(-yaw.to_radians()) * Mat4::from_scale(Vec3::splat(scale));
        for &(i, base) in &loc.path {
            let p = pose
                .iter()
                .rev()
                .find(|p| p.index as usize == i)
                .map_or(base, |p| p.pose);
            transform *= Mat4::from_scale_rotation_translation(
                Vec3::new(p.x_scale, p.y_scale, p.z_scale),
                Quat::from_euler(EulerRot::ZYX, p.z_rot, p.y_rot, p.x_rot),
                Vec3::new(p.x, p.y, p.z) / 16.,
            );
        }
        let offset = transform.transform_point3(loc.offset / 16.).to_array();
        let result: [f64; 3] = std::array::from_fn(|i| origin[i] + offset[i] as f64);
        result.iter().all(|x| x.is_finite()).then_some(result)
    }
    /// Emit queued events from a writable client hook. Returns successful emissions.
    pub fn emit(
        &self,
        host: &mut dyn ClientHost,
        events: Vec<Effect>,
        pose: &[PartOverride],
        origin: [f64; 3],
        yaw: f32,
        scale: f32,
        velocity: [f64; 3],
    ) -> usize {
        events
            .into_iter()
            .filter(|e| {
                let at = match e {
                    Effect::Particle {
                        locator: Some(name),
                        ..
                    } => match self.position(name, pose, origin, yaw, scale) {
                        Some(p) => p,
                        None => return false,
                    },
                    _ => origin,
                };
                e.emit(
                    host,
                    at,
                    velocity,
                    |s| self.sounds.get(s).cloned(),
                    |s| self.particles.get(s).copied().map(ParticleOptions::simple),
                )
            })
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn locator_uses_parent_child_and_world_rotation() {
        let mut child = ModelPart::new(vec![], vec![], PartPose::ZERO);
        child.x = 16.;
        let parent = ModelPart::new(vec![], vec![("tip".into(), child)], PartPose::ZERO);
        let model = ModelPart::new(vec![], vec![("tail".into(), parent)], PartPose::ZERO);
        let r=Resources::compile(&model,br#"{"locators":{"end":{"bone":"tail/tip","offset":[16,0,0]}},"sound_effects":{"step":"minecraft:block.grass.step"}}"#,|_|None).unwrap();
        assert_eq!(r.sounds["step"], "minecraft:block.grass.step");
        let mut pose = PartPose::ZERO;
        pose.z_rot = std::f32::consts::FRAC_PI_2;
        pose.x_scale = 2.;
        let xyz = r
            .position(
                "end",
                &[PartOverride::new(1, pose, true)],
                [1., 2., 3.],
                0.,
                0.5,
            )
            .unwrap();
        assert!((xyz[0] - 1.).abs() < 0.00001 && (xyz[1] - 4.).abs() < 0.00001);
        let xyz = r.position("end", &[], [1., 2., 3.], 90., 1.).unwrap();
        assert!((xyz[2] - 5.).abs() < 0.00001);
        assert!(r.position("missing", &[], [0.; 3], 0., 1.).is_none());
        assert!(
            Resources::compile(
                &model,
                br#"{"particle_effects":{"dust":"maid:missing"}}"#,
                |_| None
            )
            .is_err()
        );
        assert!(
            Resources::compile(&model, br#"{"locators":{"x":{"bone":"missing"}}}"#, |_| {
                None
            })
            .is_err()
        );
    }
}
