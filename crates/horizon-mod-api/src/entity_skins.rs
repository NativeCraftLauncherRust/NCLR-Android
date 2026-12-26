//! Client-side skins for mod-owned entity renderers. No new wire calls.
//! Use one registry per world. Reserve its texture/model names for this registry.
use mod_api::{
    BlockEntityDrawContext, ClientHost, DynamicTextureError, EntityRef, EntityRenderState,
    EntityRenderStateModifier, EntityRenderStateValues, Identifier, KeptModel, KeptModelError,
    ModelPart, PartOverride, Tag,
};
use std::collections::BTreeMap;

#[path = "ysm.rs"]
pub mod ysm;

/// Attach a stable identity during extraction. Register for the same type as the renderer.
pub struct SkinIdentity(pub Identifier);

impl EntityRenderStateModifier for SkinIdentity {
    fn modify(
        &self,
        host: &dyn ClientHost,
        entity: EntityRef,
        values: &mut EntityRenderStateValues,
    ) -> Result<(), String> {
        if let Some(uuid) = entity.known_uuid(host) {
            values.set(self.0.to_string(), encode(uuid));
        }
        Ok(())
    }
}

fn encode(uuid: u128) -> Tag {
    Tag::LongArray(vec![(uuid >> 64) as i64, uuid as i64])
}

fn decode(value: &Tag) -> Option<u128> {
    let Tag::LongArray(words) = value else { return None };
    let [hi, lo] = words.as_slice() else { return None };
    Some(((*hi as u64 as u128) << 64) | (*lo as u64 as u128))
}

/// A prepared draw. Pass per-frame animation overrides to draw without mutating other entities.
#[derive(Clone, Debug)]
pub struct Skin {
    /// Kept geometry.
    pub model: KeptModel,
    sprite: String,
}

impl Skin {
    /// Uses the caller's pose stack. On false the caller should draw its normal model.
    pub fn draw(&self, draw: &mut dyn BlockEntityDrawContext, pose: &[PartOverride], tint: u32) -> bool {
        draw.kept_model(self.model, pose, &self.sprite, tint)
    }
}

/// Failure to install a local model. The previous skin remains selected.
#[derive(Debug)]
pub enum SkinError {
    /// Invalid animation or controller data. No resources were changed.
    Animation(String),
    /// Invalid resource name.
    Name,
    /// Texture registration failed.
    Texture(DynamicTextureError),
    /// Geometry was refused.
    Model(KeptModelError),
}

trait Upload {
    fn texture(&mut self, id: &Identifier, size: [u32; 2], rgba: &[u8]) -> Result<(), DynamicTextureError>;
    fn model(&mut self, id: &Identifier, part: &ModelPart) -> Result<KeptModel, KeptModelError>;
    fn discard(&mut self, texture: &Identifier);
}

impl Upload for dyn ClientHost + '_ {
    fn texture(&mut self, id: &Identifier, size: [u32; 2], rgba: &[u8]) -> Result<(), DynamicTextureError> {
        self.create_dynamic_texture(id, size[0], size[1], rgba)
    }
    fn model(&mut self, id: &Identifier, part: &ModelPart) -> Result<KeptModel, KeptModelError> {
        self.keep_model(id, part)
    }
    fn discard(&mut self, texture: &Identifier) {
        let _ = self.free_dynamic_texture(texture);
    }
}

struct Entry {
    resources: Option<ysm::Resources>,
    texture: Identifier,
    skin: Skin,
    program: Option<std::sync::Arc<ysm::Program>>,
}

/// Per-world client cache. Store logical skin IDs in save data, never runtime handles.
pub struct EntitySkins {
    particles: BTreeMap<String, mod_api::ParticleKey>,
    key: String,
    entries: BTreeMap<Identifier, Entry>,
    choices: BTreeMap<u128, Identifier>,
    players: BTreeMap<u128, ysm::Player>,
}

#[path="local_pack.rs"]
pub mod local_pack;
impl EntitySkins {
    /// Register the host-issued particle key once before loading packs.
    pub fn bind_particle(&mut self, id: &str, key: mod_api::ParticleKey) {
        self.particles.insert(id.to_owned(), key);
    }
    /// Compiled mappings for the selected skin, including geometry locators.
    pub fn resources(&self, uuid: u128) -> Option<&ysm::Resources> {
        self.entries.get(self.selected(uuid)?)?.resources.as_ref()
    }
    pub fn render_uuid(&self, entity: &EntityRenderState) -> Option<u128> {
        decode(entity.values.get(&self.key)?)
    }
    fn attach_program(&mut self, id: &Identifier, program: std::sync::Arc<ysm::Program>) {
        self.entries.get_mut(id).unwrap().program = Some(program);
    }
    fn world_choices(&self) -> &BTreeMap<u128, Identifier> { &self.choices }
    fn replace_choices(&mut self, choices: BTreeMap<u128, Identifier>) {
        self.players.clear();
        self.choices = choices;
    }

    /// The key must match SkinIdentity's mod-owned key.
    pub fn new(key: &Identifier) -> Self {
        Self { particles: BTreeMap::new(), key: key.to_string(), entries: BTreeMap::new(), choices: BTreeMap::new(), players: BTreeMap::new() }
    }

    /// Install or reload one model and RGBA8 image. Call from a writable client hook.
    /// The alternate texture is created before replacing the tree, so either failure
    /// keeps the previous pair live. Reload needs enough atlas space for both images.
    pub fn install(
        &mut self, host: &mut dyn ClientHost, id: Identifier, part: &ModelPart,
        size: [u32; 2], rgba: &[u8],
    ) -> Result<(), SkinError> {
        self.upload(host, id, part, size, rgba)
    }

    /// Compile the controller against this exact tree before changing live resources.
    /// The files contain ordinary animation and animation_controllers JSON objects.
    pub fn install_animated(
        &mut self, host: &mut dyn ClientHost, id: Identifier, part: &ModelPart,
        size: [u32; 2], rgba: &[u8], files: &[&[u8]], roots: &[&str],
    ) -> Result<(), SkinError> {
        let program = ysm::Program::compile(part, files, roots).map_err(SkinError::Animation)?;
        self.upload(host, id.clone(), part, size, rgba)?;
        self.entries.get_mut(&id).unwrap().program = Some(std::sync::Arc::new(program));
        Ok(())
    }

    /// Return a snapshot ready for Skin::draw. Static skins get no overrides.
    /// Release the mod's cache lock before calling any draw methods.
    pub fn animated_frame(
        &mut self, entity: &EntityRenderState, inputs: &ysm::Inputs,
    ) -> Option<(Skin, Vec<PartOverride>)> {
        let uuid = decode(entity.values.get(&self.key)?)?;
        self.frame_at(uuid, entity.age / 20., inputs)
    }

    fn frame_at(&mut self, uuid: u128, now: f32, inputs: &ysm::Inputs) -> Option<(Skin, Vec<PartOverride>)> {
        let entry = self.entries.get(self.choices.get(&uuid)?)?;
        let poses = if let Some(program) = &entry.program {
            self.players.entry(uuid).or_insert_with(|| {let mut p=program.player();p.seed(uuid);p}).sample(now, inputs)
        } else {
            Vec::new()
        };
        Some((entry.skin.clone(), poses))
    }

    /// Check after sampling whether the mod should supply its built-in movement.
    pub fn uses_builtin(&self, uuid: u128) -> bool {
        self.players.get(&uuid).is_some_and(ysm::Player::uses_builtin)
    }

    /// Consume sound and particle events for this UUID before calling the client host.
    pub fn take_effects(&mut self, uuid: u128) -> Vec<ysm::Effect> {
        self.players.get_mut(&uuid).map(ysm::Player::take_effects).unwrap_or_default()
    }

    /// Discard transient playback when an entity leaves tracking, retaining its selection.
    pub fn stop_animation(&mut self, uuid: u128) {
        self.players.remove(&uuid);
    }

    fn upload<H: Upload + ?Sized>(
        &mut self, host: &mut H, id: Identifier, part: &ModelPart,
        size: [u32; 2], rgba: &[u8],
    ) -> Result<(), SkinError> {
        let next = self.next_texture(&id)?;
        host.texture(&next, size, rgba).map_err(SkinError::Texture)?;
        let model = match host.model(&id, part) {
            Ok(model) => model,
            Err(error) => {
                host.discard(&next);
                return Err(SkinError::Model(error));
            }
        };
        if let Some(old) = self.publish(id, next, model) {
            host.discard(&old.texture);
        }
        Ok(())
    }

    fn next_texture(&self, id: &Identifier) -> Result<Identifier, SkinError> {
        let slot = self.entries.get(id).is_some_and(|e| e.texture.path().ends_with("/0"));
        Identifier::from_parts(id.namespace(), &format!("entity_skins/{}/{}", id.path(), u8::from(slot)))
            .map_err(|_| SkinError::Name)
    }

    fn publish(&mut self, id: Identifier, texture: Identifier, model: KeptModel) -> Option<Entry> {
        let skin = Skin { model, sprite: texture.to_string() };
        self.players.retain(|uuid, _| self.choices.get(uuid) != Some(&id));
        self.entries.insert(id, Entry { texture, skin, program: None, resources: None })
    }

    /// Choose a registered skin. An unknown ID leaves the selection unchanged.
    pub fn select(&mut self, uuid: u128, id: &Identifier) -> bool {
        if !self.entries.contains_key(id) {
            return false;
        }
        if self.choices.get(&uuid) != Some(id) {
            self.players.remove(&uuid);
            self.choices.insert(uuid, id.clone());
        }
        true
    }

    /// Select from an interaction. Refuse stale entities and entities with no known UUID.
    pub fn select_entity(&mut self, host: &dyn ClientHost, entity: EntityRef, id: &Identifier) -> bool {
        entity.known_uuid(host).is_some_and(|uuid| self.select(uuid, id))
    }

    /// Return to the mod's usual appearance.
    pub fn reset(&mut self, uuid: u128) {
        self.players.remove(&uuid);
        self.choices.remove(&uuid);
    }

    /// Look up the current selection, suitable for saving in the mod's world data.
    pub fn selected(&self, uuid: u128) -> Option<&Identifier> {
        self.choices.get(&uuid)
    }

    /// Resolve an extracted frame. A missing identity or selection uses the mod's fallback.
    pub fn resolve(&self, entity: &EntityRenderState) -> Option<&Skin> {
        self.lookup(&entity.values)
    }

    fn lookup(&self, values: &EntityRenderStateValues) -> Option<&Skin> {
        let uuid = decode(values.get(&self.key)?)?;
        Some(&self.entries.get(self.selected(uuid)?)?.skin)
    }

    fn forget(&mut self, id: &Identifier) -> Option<Entry> {
        let entry = self.entries.remove(id)?;
        self.players.retain(|uuid, _| self.choices.get(uuid) != Some(id));
        self.choices.retain(|_, choice| choice != id);
        Some(entry)
    }

    /// Unload a skin and reset every entity using it.
    pub fn unload(&mut self, host: &mut dyn ClientHost, id: &Identifier) {
        if let Some(entry) = self.forget(id) {
            let _ = host.free_model(id);
            let _ = host.free_dynamic_texture(&entry.texture);
        }
    }

    /// Release resources and choices before changing worlds while the client host is writable.
    pub fn clear(&mut self, host: &mut dyn ClientHost) {
        self.players.clear();
        self.choices.clear();
        for (id, entry) in std::mem::take(&mut self.entries) {
            let _ = host.free_model(&id);
            let _ = host.free_dynamic_texture(&entry.texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(path: &str) -> Identifier {
        Identifier::from_parts("maid", path).unwrap()
    }

    fn frame(uuid: u128) -> EntityRenderStateValues {
        let mut values = EntityRenderStateValues::default();
        values.set("maid:identity", encode(uuid));
        values
    }

    fn add(cache: &mut EntitySkins, name: &str, handle: u32, parts: u32) {
        let key = id(name);
        let texture = cache.next_texture(&key).unwrap();
        cache.publish(key, texture, KeptModel::new(handle, parts));
    }

    #[test]
    fn same_type_distinct_uuids_and_missing_identity() {
        let mut cache = EntitySkins::new(&id("identity"));
        add(&mut cache, "red", 1, 2);
        add(&mut cache, "blue", 2, 5);
        let a = u128::MAX;
        let b = u64::MAX as u128;
        assert!(cache.select(a, &id("red")));
        assert!(cache.select(b, &id("blue")));
        assert!(!cache.select(a, &id("missing")));
        assert_eq!(cache.lookup(&frame(a)).unwrap().model.handle, 1);
        assert_eq!(cache.lookup(&frame(b)).unwrap().model.handle, 2);
        assert!(cache.lookup(&frame(42)).is_none());
        assert!(cache.lookup(&EntityRenderStateValues::default()).is_none());
        assert_eq!(decode(&Tag::LongArray(vec![1])), None);
        cache.reset(a);
        assert!(cache.lookup(&frame(a)).is_none());
        assert!(cache.lookup(&frame(b)).is_some());
    }

    #[test]
    fn shared_reload_and_selective_unload() {
        let mut cache = EntitySkins::new(&id("identity"));
        add(&mut cache, "shared", 1, 2);
        add(&mut cache, "other", 2, 2);
        cache.select(1, &id("shared"));
        cache.select(2, &id("shared"));
        cache.select(3, &id("other"));
        assert_eq!(cache.lookup(&frame(1)).unwrap().sprite, "maid:entity_skins/shared/0");
        add(&mut cache, "shared", 1, 7);
        for uuid in [1, 2] {
            let skin = cache.lookup(&frame(uuid)).unwrap();
            assert_eq!(skin.model.parts, 7);
            assert_eq!(skin.sprite, "maid:entity_skins/shared/1");
        }
        assert_eq!(cache.next_texture(&id("shared")).unwrap().path(), "entity_skins/shared/0");
        cache.forget(&id("shared"));
        assert!(cache.selected(1).is_none() && cache.selected(2).is_none());
        assert_eq!(cache.lookup(&frame(3)).unwrap().model.handle, 2);
    }

    #[test]
    fn draw_uses_selected_model_sprite_and_pose() {
        struct Draw;
        impl BlockEntityDrawContext for Draw {
            fn kept_model(&mut self, model: KeptModel, parts: &[PartOverride], sprite: &str, tint: u32) -> bool {
                assert_eq!(model.handle, 17);
                assert_eq!(sprite, "maid:entity_skins/fox/0");
                assert_eq!(tint, 0xffabcdef);
                assert_eq!(parts[0].index, 1);
                false
            }
        }
        let mut cache = EntitySkins::new(&id("identity"));
        add(&mut cache, "fox", 17, 2);
        cache.select(9, &id("fox"));
        let pose = PartOverride::new(1, mod_api::PartPose::ZERO, true);
        assert!(!cache.lookup(&frame(9)).unwrap().draw(&mut Draw, &[pose], 0xffabcdef));
    }

    #[test]
    fn failed_reloads_preserve_the_live_pair() {
        struct Mock {
            full: bool,
            bad_model: bool,
            freed: Vec<String>,
        }
        impl Upload for Mock {
            fn texture(&mut self, _: &Identifier, _: [u32; 2], _: &[u8]) -> Result<(), DynamicTextureError> {
                if self.full { Err(DynamicTextureError::OverBudget) } else { Ok(()) }
            }
            fn model(&mut self, _: &Identifier, _: &ModelPart) -> Result<KeptModel, KeptModelError> {
                if self.bad_model { Err(KeptModelError::NotFinite) } else { Ok(KeptModel::new(3, 1)) }
            }
            fn discard(&mut self, texture: &Identifier) {
                self.freed.push(texture.to_string());
            }
        }
        let part = ModelPart::new(vec![], vec![], mod_api::PartPose::ZERO);
        let mut cache = EntitySkins::new(&id("identity"));
        let mut mock = Mock { full: false, bad_model: false, freed: vec![] };
        let load = |cache: &mut EntitySkins, mock: &mut Mock| {
            cache.upload(mock, id("fox"), &part, [1, 1], &[255; 4])
        };
        load(&mut cache, &mut mock).unwrap();
        cache.select(8, &id("fox"));
        mock.full = true;
        assert!(matches!(load(&mut cache, &mut mock), Err(SkinError::Texture(_))));
        assert!(mock.freed.is_empty());
        mock.full = false;
        mock.bad_model = true;
        assert!(matches!(load(&mut cache, &mut mock), Err(SkinError::Model(_))));
        assert_eq!(mock.freed, ["maid:entity_skins/fox/1"]);
        assert_eq!(cache.lookup(&frame(8)).unwrap().sprite, "maid:entity_skins/fox/0");
        mock.bad_model = false;
        load(&mut cache, &mut mock).unwrap();
        assert_eq!(mock.freed[1], "maid:entity_skins/fox/0");
        assert_eq!(cache.lookup(&frame(8)).unwrap().sprite, "maid:entity_skins/fox/1");
    }

    #[test]
    fn playback_is_per_uuid_and_reset_on_replacement() {
        let root = ModelPart::new(vec![], vec![], mod_api::PartPose::ZERO);
        let json = br#"{"animations":{"walk":{"loop":true,"bones":{"root":{"position":["q.anim_time",0,0]}}}},
            "animation_controllers":{"main":{"states":{"default":{"animations":["walk"]}}}}}"#;
        let mut cache = EntitySkins::new(&id("identity"));
        add(&mut cache, "fox", 17, 1);
        add(&mut cache, "static", 18, 1);
        let program = ysm::Program::compile(&root, &[json], &["main"]).unwrap();
        cache.entries.get_mut(&id("fox")).unwrap().program = Some(std::sync::Arc::new(program));
        let input = ysm::Inputs::default();
        for uuid in [7, 9] { assert!(cache.select(uuid, &id("fox"))); }
        cache.frame_at(7, 1., &input).unwrap();
        assert_eq!(cache.frame_at(9, 2., &input).unwrap().1[0].pose.x, 0.);
        assert_eq!(cache.frame_at(7, 2., &input).unwrap().1[0].pose.x, 1.);
        cache.select(9, &id("static"));
        assert!(!cache.players.contains_key(&9));
        assert!(cache.frame_at(9, 3., &input).unwrap().1.is_empty());
        add(&mut cache, "fox", 17, 1);
        assert!(cache.players.is_empty());
        assert!(cache.frame_at(7, 3., &input).unwrap().1.is_empty());
    }
}
