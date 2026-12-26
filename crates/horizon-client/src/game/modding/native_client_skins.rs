//! Client-side player skins: the textures the player list unpacked for a profile, as
//! the mod API names them (issue #27).

use super::Game;
use horizon_client::skins;
use mod_api::{PlayerTexture, PlayerTextures, SkinModel};

/// The most profiles one client holds a mod-uploaded skin for at once.
pub(super) const MAX_MOD_PLAYER_SKINS: usize = 64;
/// A player skin image: `textures.minecraft.net`'s 64x64 RGBA.
pub(super) const PLAYER_SKIN_BYTES: usize = 64 * 64 * 4;
/// A player cape image: 64x32 RGBA, stored in the top half of a 64x64 skin slot.
pub(super) const PLAYER_CAPE_BYTES: usize = 64 * 32 * 4;

impl Game<'_> {
    /// For a client mod: the skin, cape and elytra the player list carries for `uuid`,
    /// or none before the profile is listed or when its textures were invalid.
    pub(super) fn client_player_skin(&self, uuid: u128) -> Option<PlayerTextures> {
        let textures = self.remote.as_ref()?.skin_textures_of(uuid)?;
        Some(api_textures(textures))
    }

    /// For a client mod: replace `uuid`'s drawn skin with a 64x64 RGBA image (and the
    /// model `slim` asks for), or refuse a wrong size or a full budget.
    pub(super) fn client_set_player_skin(
        &mut self,
        uuid: u128,
        slim: bool,
        rgba: &[u8],
    ) -> bool {
        if rgba.len() != PLAYER_SKIN_BYTES {
            return false;
        }
        let Some(remote) = self.remote.as_ref() else {
            return false;
        };
        if remote.mod_skins.len() >= MAX_MOD_PLAYER_SKINS && !remote.mod_skins.contains_key(&uuid)
        {
            return false;
        }
        let location = mod_skin_location(uuid);
        self.store_skin(location.clone(), rgba.to_vec());
        if let Some(remote) = self.remote.as_mut() {
            remote.mod_skins.entry(uuid).or_default().skin = Some((location, slim));
        }
        self.update_remote_skins();
        true
    }

    /// For a client mod: drop the skin set for `uuid`, so the listed skin returns.
    pub(super) fn client_clear_player_skin(&mut self, uuid: u128) -> bool {
        let removed = self.remote.as_mut().is_some_and(|remote| {
            remote
                .mod_skins
                .get_mut(&uuid)
                .and_then(|mod_skin| mod_skin.skin.take())
                .is_some()
        });
        if removed {
            self.update_remote_skins();
        }
        removed
    }

    /// For a client mod: replace `uuid`'s drawn cape with a 64x32 RGBA image, or refuse a
    /// wrong size or a full budget.
    pub(super) fn client_set_player_cape(&mut self, uuid: u128, rgba: &[u8]) -> bool {
        if rgba.len() != PLAYER_CAPE_BYTES {
            return false;
        }
        let Some(remote) = self.remote.as_ref() else {
            return false;
        };
        if remote.mod_skins.len() >= MAX_MOD_PLAYER_SKINS && !remote.mod_skins.contains_key(&uuid)
        {
            return false;
        }
        // A cape is a 64x32 texture in the top half of the 64x64 slot.
        let mut image = vec![0u8; PLAYER_SKIN_BYTES];
        image[..PLAYER_CAPE_BYTES].copy_from_slice(rgba);
        let location = mod_cape_location(uuid);
        self.store_skin(location.clone(), image);
        if let Some(remote) = self.remote.as_mut() {
            remote.mod_skins.entry(uuid).or_default().cape = Some(location);
        }
        self.update_remote_skins();
        true
    }

    /// For a client mod: drop the cape set for `uuid`, so the listed cape returns.
    pub(super) fn client_clear_player_cape(&mut self, uuid: u128) -> bool {
        let removed = self.remote.as_mut().is_some_and(|remote| {
            remote
                .mod_skins
                .get_mut(&uuid)
                .and_then(|mod_skin| mod_skin.cape.take())
                .is_some()
        });
        if removed {
            self.update_remote_skins();
        }
        removed
    }
}

/// Where a mod-uploaded player skin lives in the atlas. The `skins/` prefix lets the
/// game's own fallback re-upload it when a rebuild drops its slot.
fn mod_skin_location(uuid: u128) -> String {
    format!("skins/mod/{uuid:032x}")
}

/// Where a mod-uploaded player cape lives in the atlas: the `capes/` prefix keeps the
/// game's rebuild fallback and treats the slot as a 64x32 cape in its top half.
fn mod_cape_location(uuid: u128) -> String {
    format!("capes/mod/{uuid:032x}")
}

/// The game's unpacked textures as the API's, with each URL's hash.
fn api_textures(textures: &skins::Textures) -> PlayerTextures {
    let texture = |url: &Option<String>| {
        let url = url.as_ref()?;
        let hash = url.rsplit('/').next().filter(|hash| !hash.is_empty())?;
        Some(PlayerTexture::new(url.clone(), hash.to_owned()))
    };
    let mut out = PlayerTextures::default();
    out.skin = texture(&textures.skin);
    out.cape = texture(&textures.cape);
    out.elytra = texture(&textures.elytra);
    out.model = if textures.slim {
        SkinModel::Slim
    } else {
        SkinModel::Classic
    };
    out.signed = textures.signed;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_profile_yields_skin_cape_and_hashes() {
        let textures = skins::Textures {
            skin: Some("http://textures.minecraft.net/texture/abc".into()),
            slim: true,
            cape: Some("http://textures.minecraft.net/texture/def".into()),
            elytra: None,
            signed: true,
        };
        let api = api_textures(&textures);
        assert_eq!(
            api.skin.as_ref().map(|skin| skin.hash.as_str()),
            Some("abc")
        );
        assert_eq!(
            api.cape.as_ref().map(|cape| cape.hash.as_str()),
            Some("def")
        );
        assert!(api.elytra.is_none());
        assert_eq!(api.model, SkinModel::Slim);
        assert!(api.signed);
    }

    #[test]
    fn empty_or_default_textures_stay_none() {
        let api = api_textures(&skins::Textures::default());
        assert!(api.skin.is_none() && api.cape.is_none() && api.elytra.is_none());
        assert_eq!(api.model, SkinModel::Classic);
        assert!(!api.signed);
    }

    #[test]
    fn a_mod_skin_has_its_own_atlas_location_per_profile() {
        assert_eq!(
            super::mod_skin_location(0x12),
            "skins/mod/00000000000000000000000000000012"
        );
        assert_ne!(super::mod_skin_location(1), super::mod_skin_location(2));
        assert_eq!(super::PLAYER_SKIN_BYTES, 64 * 64 * 4);
        assert_ne!(super::mod_cape_location(1), super::mod_cape_location(2));
        assert!(super::mod_cape_location(1).starts_with("capes/"));
        assert_eq!(super::PLAYER_CAPE_BYTES, 64 * 32 * 4);
        assert!(super::MAX_MOD_PLAYER_SKINS >= 1);
    }
}
