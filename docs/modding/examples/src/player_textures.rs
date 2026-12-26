//! Reading a player's skin, cape and elytra from their game profile (issue #27).
// ANCHOR: textures
use mod_api::{GameProfile, PlayerTextures};

/// The skin, cape and elytra URLs a profile's signed `textures` property names,
/// its skin model, and whether the session server signed the property. None for
/// an offline profile or a malformed property.
pub fn textures(profile: &GameProfile) -> Option<PlayerTextures> {
    profile.textures()
}
// ANCHOR_END
