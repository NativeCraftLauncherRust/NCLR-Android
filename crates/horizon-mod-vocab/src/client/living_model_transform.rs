//! A whole-model transform a client mod submits for the entity in `render_living_pre`.

/// A visual transform of a living entity's whole model for one frame: a turn about
/// its vertical axis and a scale of its own per axis, both around its feet.
///
/// Submit it in `render_living_pre` through the event's `transform`: the vanilla
/// model, its animation, armour, held items and the layers a mod added all take the
/// same transform. Only the picture changes: the entity's position, hitbox, facing
/// and server state are unaffected. A frame that submits nothing (the identity)
/// draws the entity as before.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, horizon_mod_api_macros::Wire)]
pub struct LivingModelTransform {
    /// Degrees clockwise about the vertical axis as seen from above, the same
    /// convention as an entity's yaw: 0 draws the model as it is, 90 turns it a
    /// quarter turn to the player's left.
    pub yaw: f32,
    /// Scale along the model's left-right axis (+x is its left).
    pub scale_x: f32,
    /// Scale along its vertical axis.
    pub scale_y: f32,
    /// Scale along the way it faces (+z is its front).
    pub scale_z: f32,
}

/// The smallest scale [`LivingModelTransform`] accepts, so a model never collapses
/// or turns inside out.
pub const MIN_LIVING_MODEL_SCALE: f32 = 0.01;
/// The largest scale [`LivingModelTransform`] accepts: a quarter of a 64-block
/// entity, far past any vanilla model.
pub const MAX_LIVING_MODEL_SCALE: f32 = 16.0;

impl LivingModelTransform {
    /// The transform that draws the entity as vanilla does.
    pub const IDENTITY: Self = Self {
        yaw: 0.0,
        scale_x: 1.0,
        scale_y: 1.0,
        scale_z: 1.0,
    };

    /// [`LivingModelTransform::IDENTITY`] as a value.
    pub fn identity() -> Self {
        Self::IDENTITY
    }

    /// Whether this transform draws the entity as vanilla does.
    pub fn is_identity(&self) -> bool {
        self.yaw == 0.0 && self.scale_x == 1.0 && self.scale_y == 1.0 && self.scale_z == 1.0
    }

    /// Turns the model `degrees` clockwise about its feet. Wraps to 0..360 and
    /// ignores a value that is not finite.
    pub fn set_yaw(&mut self, degrees: f32) {
        if degrees.is_finite() {
            self.yaw = degrees.rem_euclid(360.0);
        }
    }

    /// Scales the model equally on every axis, clamped to
    /// [`MIN_LIVING_MODEL_SCALE`]..=[`MAX_LIVING_MODEL_SCALE`]; a value that is not
    /// finite draws it at 1.
    pub fn set_scale(&mut self, scale: f32) {
        self.set_scale_xyz(scale, scale, scale);
    }

    /// Scales each axis on its own, clamped to
    /// [`MIN_LIVING_MODEL_SCALE`]..=[`MAX_LIVING_MODEL_SCALE`]; a value that is not
    /// finite draws that axis at 1.
    pub fn set_scale_xyz(&mut self, x: f32, y: f32, z: f32) {
        self.scale_x = clamped_scale(x);
        self.scale_y = clamped_scale(y);
        self.scale_z = clamped_scale(z);
    }
}

fn clamped_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(MIN_LIVING_MODEL_SCALE, MAX_LIVING_MODEL_SCALE)
    } else {
        1.0
    }
}

impl Default for LivingModelTransform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_clamped_and_non_finite_is_ignored() {
        let mut transform = LivingModelTransform::default();
        assert!(transform.is_identity());
        transform.set_scale(0.0);
        assert_eq!(transform.scale_x, MIN_LIVING_MODEL_SCALE);
        transform.set_scale_xyz(f32::NAN, 1e9, -3.0);
        assert_eq!(
            (transform.scale_x, transform.scale_y, transform.scale_z),
            (1.0, MAX_LIVING_MODEL_SCALE, MIN_LIVING_MODEL_SCALE)
        );
        assert!(!transform.is_identity());
    }

    #[test]
    fn yaw_wraps_and_ignores_non_finite() {
        let mut transform = LivingModelTransform::default();
        transform.set_yaw(-90.0);
        assert_eq!(transform.yaw, 270.0);
        transform.set_yaw(f32::INFINITY);
        assert_eq!(transform.yaw, 270.0);
    }

    #[test]
    fn the_transform_crosses_the_wire_unchanged() {
        use crate::wire::{Reader, Writer};
        let transform = LivingModelTransform {
            yaw: 45.0,
            scale_x: 1.0,
            scale_y: 2.0,
            scale_z: 0.5,
        };
        let mut out = Writer::new();
        out.put(&transform);
        assert_eq!(out.error(), None);
        assert_eq!(
            Reader::new(out.bytes()).take::<LivingModelTransform>(),
            Ok(transform)
        );
    }
}
