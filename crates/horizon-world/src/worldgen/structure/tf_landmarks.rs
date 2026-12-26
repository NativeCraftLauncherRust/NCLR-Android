//! NclRf private train: Twilight Forest landmark structures placed from the
//! port's carried structure templates.
//!
//! Content mods cannot register a `StructureType` in code, and the engine's
//! `minecraft:template` feature cannot reach a content pack's templates. This
//! private structure type bridges the two: the structure's JSON carries
//! `"template": "<structure template id>"` (the port's `data/twilightforest/
//! structure/**.nbt`), and the type places that template whole at the surface
//! of the start chunk, the way vanilla's nether fossils or shipwrecks do.
//!
//! The port's camp/graveyard/druid-hut/well sets are single templates or a few
//! pieces; landmark assembly code (Lich Tower and friends) still needs its own
//! generators and is not covered by this type.
use super::legacy::{LegacyPiece, PieceContext, Result as PieceResult, TemplateHandler, TemplatePiece};
use super::mod_types::{ModStructureType, ModStructureTypes};
use super::start::StartContext;
use super::{Mirror, Rotation, StructureResources};
use crate::heightmap::HeightmapType;
use horizon_core::nbt::{JavaString, Tag};
use horizon_core::position::ChunkPos;
use horizon_core::random::{LegacyRandom, RandomSource, WorldgenRandom};
use std::sync::Arc;

/// The type id the port's structure JSONs name (`"type": "twilightforest:landmark"`).
pub const LANDMARK_TYPE: &str = "twilightforest:landmark";

/// A single-template landmark: `{"template": "twilightforest:feature/graveyard/graveyard"}`.
#[derive(Debug, Default)]
pub struct TemplateLandmark;

fn read_offset(tag: Option<&Tag>) -> [i32; 3] {
    let mut out = [0, 0, 0];
    let values: Vec<i32> = match tag {
        Some(Tag::List(items)) => items
            .iter()
            .filter_map(|value| match value {
                Tag::Int(v) => Some(*v),
                Tag::Short(v) => Some(i32::from(*v)),
                Tag::Byte(v) => Some(i32::from(*v)),
                _ => None,
            })
            .collect(),
        Some(Tag::IntArray(items)) => items.clone(),
        _ => Vec::new(),
    };
    if values.len() == 3 {
        out = [values[0], values[1], values[2]];
    }
    out
}

fn read_rotations(tag: Option<&Tag>) -> Vec<Rotation> {
    let mut out = Vec::new();
    if let Some(Tag::List(values)) = tag {
        for value in values {
            if let Tag::String(name) = value
                && let Some(rotation) = Rotation::from_name(&name.to_string_lossy())
            {
                out.push(rotation);
            }
        }
    }
    out
}

/// One template the landmark places, relative to the structure origin.
struct PieceSpec {
    template: String,
    offset: [i32; 3],
    rotations: Vec<Rotation>,
}

fn piece_specs(config: &Tag) -> Vec<PieceSpec> {
    let mut specs = Vec::new();
    if let Some(Tag::List(entries)) = config.get("pieces") {
        for entry in entries {
            let Tag::Compound(fields) = entry else {
                continue;
            };
            let Some(Tag::String(template)) = fields.get(&JavaString::from("template")) else {
                continue;
            };
            specs.push(PieceSpec {
                template: template.to_string_lossy(),
                offset: read_offset(fields.get(&JavaString::from("offset"))),
                rotations: read_rotations(fields.get(&JavaString::from("rotations"))),
            });
        }
    }
    if specs.is_empty()
        && let Some(Tag::String(template)) = config.get("template")
    {
        specs.push(PieceSpec {
            template: template.to_string_lossy(),
            offset: [0, 0, 0],
            rotations: Vec::new(),
        });
    }
    specs
}

/// Templates the landmarks were generated with, so a saved piece can be read
/// back in the same session without the structure resources.
static LANDMARK_TEMPLATES: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, Arc<super::StructureTemplate>>>,
> = std::sync::OnceLock::new();

fn cached_templates() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, Arc<super::StructureTemplate>>,
> {
    LANDMARK_TEMPLATES.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn cache_template(name: &str, template: &Arc<super::StructureTemplate>) {
    cached_templates()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name.to_owned(), template.clone());
}

fn template_from_saved(tag: &horizon_core::nbt::Compound) -> Option<Arc<super::StructureTemplate>> {
    let text = |key: &str| match tag.get(&JavaString::from(key))? {
        Tag::String(value) => Some(value.to_string_lossy()),
        _ => None,
    };
    let name = text("Template")?;
    cached_templates()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&name)
        .cloned()
}

fn saved_position(tag: &horizon_core::nbt::Compound) -> Option<[i32; 3]> {
    let int = |key: &str| match tag.get(&JavaString::from(key))? {
        Tag::Int(value) => Some(*value),
        _ => None,
    };
    Some([int("TPX")?, int("TPY")?, int("TPZ")?])
}

fn saved_rotation(tag: &horizon_core::nbt::Compound) -> Option<Rotation> {
    let name = match tag.get(&JavaString::from("Rot"))? {
        Tag::String(value) => value.to_string_lossy(),
        _ => return None,
    };
    Rotation::ALL
        .into_iter()
        .find(|rotation| rotation.saved_name() == name)
}

impl ModStructureType for TemplateLandmark {
    fn prepare_config(&self, config: &serde_json::Value) -> std::result::Result<Arc<Tag>, String> {
        horizon_core::json_nbt::json_to_tag(config)
            .map(Arc::new)
            .map_err(|error| error.to_string())
    }

    fn find_generation_point(
        &self,
        context: &mut dyn StartContext,
        resources: &StructureResources,
        chunk: ChunkPos,
        config: &Arc<Tag>,
        random: &mut WorldgenRandom<LegacyRandom>,
    ) -> Option<([i32; 3], Vec<Box<dyn LegacyPiece>>)> {
        let specs = piece_specs(config);
        if specs.is_empty() {
            return None;
        }
        // The first template's surface decides where the whole landmark sits:
        // the first air block above the chunk centre's world surface column.
        let x = chunk.x * 16 + 8;
        let z = chunk.z * 16 + 8;
        let min_y = context.generator_min_y();
        // Ignore the forest canopy: a landmark sits on the ground under the
        // trees, as the original mod places its hill and tree templates.
        let column = context.base_column(x, z, HeightmapType::MotionBlockingNoLeaves);
        let mut y = min_y;
        for (index, occupied) in column.iter().enumerate() {
            if *occupied {
                y = min_y + i32::try_from(index).ok()? + 1;
            }
        }
        let origin = [x, y, z];
        let mut pieces: Vec<Box<dyn LegacyPiece>> = Vec::new();
        for spec in specs {
            let Some(template) = resources.template(&spec.template) else {
                continue;
            };
            cache_template(&spec.template, &template);
            let rotation = if spec.rotations.is_empty() {
                Rotation::random(random)
            } else {
                let index = random
                    .next_int_bound(spec.rotations.len() as i32)
                    .ok()? as usize;
                spec.rotations[index]
            };
            let position = [
                origin[0] + spec.offset[0],
                origin[1] + spec.offset[1],
                origin[2] + spec.offset[2],
            ];
            let piece = TemplatePiece::new(
                "twilightforest:tflm",
                &spec.template,
                template,
                position,
                rotation,
                Mirror::None,
                [0, 0, 0],
                Arc::new(super::processor::ProcessorList::default()),
                true,
                vec![
                    "minecraft:structure_block".into(),
                    "minecraft:jigsaw".into(),
                    "minecraft:structure_void".into(),
                ],
                TemplateHandler::Plain,
            );
            pieces.push(Box::new(LandmarkPiece(piece)));
        }
        if pieces.is_empty() {
            return None;
        }
        Some((origin, pieces))
    }

    fn load_piece(
        &self,
        _registry: &crate::registry::BlockRegistry,
        tag: &horizon_core::nbt::Compound,
    ) -> Option<Box<dyn LegacyPiece>> {
        // A saved piece: its template was cached while this session generated
        // the structure. A fresh process that opens the world again before
        // generating the chunk cannot resolve it; the start then regenerates
        // from its seed, which puts the same pieces back.
        let template = template_from_saved(tag)?;
        let position = saved_position(tag)?;
        let rotation = saved_rotation(tag)?;
        let template_name = match tag.get(&JavaString::from("Template"))? {
            Tag::String(value) => value.to_string_lossy(),
            _ => return None,
        };
        let piece = TemplatePiece::new(
            "twilightforest:tflm",
            &template_name,
            template,
            position,
            rotation,
            Mirror::None,
            [0, 0, 0],
            Arc::new(super::processor::ProcessorList::default()),
            true,
            vec![
                "minecraft:structure_block".into(),
                "minecraft:jigsaw".into(),
                "minecraft:structure_void".into(),
            ],
            TemplateHandler::Plain,
        );
        Some(Box::new(LandmarkPiece(piece)))
    }
}

#[derive(Debug)]
struct LandmarkPiece(TemplatePiece);

impl LegacyPiece for LandmarkPiece {
    fn bounding_box(&self) -> horizon_core::bounding_box::BoundingBox {
        self.0.bounding_box
    }

    fn type_name(&self) -> &'static str {
        "twilightforest:tflm"
    }

    fn save(&self) -> Option<horizon_core::nbt::Compound> {
        Some(self.0.saved())
    }

    fn post_process(&self, context: &mut PieceContext<'_>) -> PieceResult<()> {
        self.0.place_at(context, self.0.position, &[])?;
        Ok(())
    }
}

/// The private structure types this overlay adds, handed to the engine before
/// any world opens (merged with native mods' types by the game).
pub fn installed_structure_types() -> ModStructureTypes {
    let mut types = ModStructureTypes::new();
    types.insert(LANDMARK_TYPE.to_owned(), Arc::new(TemplateLandmark));
    types
}
