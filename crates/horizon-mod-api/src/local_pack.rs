//! Local model directory support.
use super::{EntitySkins, ysm::Program};
use glam::{EulerRot, Quat, Vec3};
use mod_api::{
    ClientHost, ConfigEntryKind, ConfigFiles, ConfigPath, Identifier, ModelPart, ModelPolygon,
    ModelVertex, PartPose,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap as Map, BTreeSet},
    io::Cursor,
};
type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn path(dir: &str, file: &str) -> Result<ConfigPath> {
    if !dir.is_empty() {
        ConfigPath::new(dir).map_err(err)?;
    }
    ConfigPath::new(file).map_err(err)?;
    ConfigPath::new(&if dir.is_empty() {
        file.into()
    } else {
        format!("{dir}/{file}")
    })
    .map_err(err)
}
fn read(files: &dyn ConfigFiles, p: &ConfigPath, max: usize) -> Result<Vec<u8>> {
    let st = files
        .stat(p)
        .map_err(err)?
        .ok_or_else(|| format!("missing {}", p.as_str()))?;
    if st.kind != ConfigEntryKind::File || st.len > max as u64 {
        return Err(format!("invalid file or size: {}", p.as_str()));
    }
    let bytes = files.read(p).map_err(err)?;
    if bytes.len() > max {
        return Err("read limit".into());
    }
    Ok(bytes)
}
/// Find ysm.json at the root or directly under each pack directory.
pub fn discover(files: &dyn ConfigFiles, dir: &str) -> Result<Vec<String>> {
    let root = if dir.is_empty() {
        ConfigPath::root()
    } else {
        ConfigPath::new(dir).map_err(err)?
    };
    let mut paths = vec![];
    let mut after = None;
    for _ in 0..32 {
        let entries = files.list(&root, after.as_deref(), 128).map_err(err)?;
        if entries.is_empty() {
            return Ok(paths);
        }
        for entry in entries {
            let child = path(dir, &entry.name)?;
            if entry.stat.kind == ConfigEntryKind::Folder {
                if files
                    .stat(&path(child.as_str(), "ysm.json")?)
                    .map_err(err)?
                    .is_some_and(|s| s.kind == ConfigEntryKind::File)
                {
                    paths.push(child.as_str().into())
                }
            } else if entry.name == "ysm.json" {
                paths.push(dir.into())
            }
            after = Some(entry.name);
        }
    }
    Err("directory limit".into())
}
fn num(v: &Value) -> Result<f32> {
    v.as_f64()
        .filter(|n| n.abs() <= 65536.)
        .map(|n| n as f32)
        .ok_or("invalid coordinate".into())
}
fn xyz(v: &Value) -> Result<Vec3> {
    let a = v
        .as_array()
        .filter(|x| x.len() == 3)
        .ok_or("expected xyz")?;
    Ok(Vec3::new(num(&a[0])?, num(&a[1])?, num(&a[2])?))
}
fn opt(v: &Value, key: &str) -> Result<Vec3> {
    v.get(key)
        .map(xyz)
        .transpose()
        .map(|x| x.unwrap_or(Vec3::ZERO))
}
fn uv(v: &Value) -> Result<[f32; 2]> {
    let a = v.as_array().filter(|x| x.len() == 2).ok_or("expected uv")?;
    Ok([num(&a[0])?, num(&a[1])?])
}
fn mesh(
    m: &Value,
    pivot: Vec3,
    tex: [f32; 2],
    left: usize,
    out: &mut Vec<ModelPolygon>,
) -> Result<()> {
    let ps = m["positions"].as_array().ok_or("positions")?;
    let ns = m["normals"].as_array().ok_or("normals")?;
    let us = m["uvs"].as_array().ok_or("uvs")?;
    let scale = match m.get("normalized_uvs") {
        None => tex,
        Some(Value::Bool(true)) => [1., 1.],
        Some(Value::Bool(false)) => tex,
        _ => return Err("normalized_uvs".into()),
    };
    let mut emit = |corners: &[[usize; 3]]| -> Result<()> {
        if out.len() >= left || !(3..=4).contains(&corners.len()) {
            return Err("mesh face count or arity".into());
        }
        let mut vertices = [ModelVertex::new([0.; 3], 0., 0.); 4];
        let mut normal = Vec3::ZERO;
        for (i, &[p, n, u]) in corners.iter().enumerate() {
            let pos = xyz(ps.get(p).ok_or("position index")?)? - pivot;
            let uv = uv(us.get(u).ok_or("uv index")?)?;
            normal += xyz(ns.get(n).ok_or("normal index")?)?
                .try_normalize()
                .ok_or("zero normal")?;
            vertices[i] = ModelVertex::new(pos.to_array(), uv[0] / scale[0], uv[1] / scale[1]);
        }
        if corners.len() == 3 {
            vertices[3] = vertices[2]
        }
        out.push(ModelPolygon::new(
            vertices,
            normal
                .try_normalize()
                .ok_or("invalid face normal")?
                .to_array(),
        ));
        Ok(())
    };
    match &m["polys"] {
        Value::String(kind) => {
            let width = match kind.as_str() {
                "tri_list" => 3,
                "quad_list" => 4,
                _ => return Err("mesh list type".into()),
            };
            if ps.len() != ns.len()
                || ps.len() != us.len()
                || ps.is_empty()
                || ps.len() % width != 0
            {
                return Err("mesh list lengths".into());
            }
            for start in (0..ps.len()).step_by(width) {
                let indices: [[usize; 3]; 4] = std::array::from_fn(|i| [start + i; 3]);
                emit(&indices[..width])?;
            }
        }
        Value::Array(polys) if !polys.is_empty() && polys.len() <= left => {
            for poly in polys {
                let a = poly
                    .as_array()
                    .filter(|a| (3..=4).contains(&a.len()))
                    .ok_or("mesh polygon")?;
                let mut indices = [[0; 3]; 4];
                for (dst, corner) in indices.iter_mut().zip(a) {
                    let triple = corner
                        .as_array()
                        .filter(|v| v.len() == 3)
                        .ok_or("mesh corner")?;
                    for (index, value) in dst.iter_mut().zip(triple) {
                        *index = value
                            .as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or("mesh index")?;
                    }
                }
                emit(&indices[..a.len()])?;
            }
        }
        _ => return Err("mesh polygons".into()),
    }
    Ok(())
}

#[path = "skin_picker.rs"]
pub mod picker;

#[cfg(test)]
mod mesh_tests {
    use super::*;
    use serde_json::json;
    fn triangle() -> Value {
        json!({"positions":[[1,0,0],[2,0,0],[1,1,0]],"normals":[[0,0,1],[0,0,1],[0,0,1]],"uvs":[[0,0],[8,0],[0,8]],"polys":"tri_list"})
    }
    #[test]
    fn mixed_geometry() {
        let mut doc: Value = serde_json::from_slice(super::tests::GEO).unwrap();
        doc["minecraft:geometry"][0]["bones"][1]["poly_mesh"] = triangle();
        let model = geometry(&serde_json::to_vec(&doc).unwrap()).unwrap();
        let polys = &model.get_child("body").unwrap().polygons;
        assert_eq!(polys.len(), 7);
        let v = &polys[0].vertices;
        assert_eq!(v[0].pos, [1., -3., 0.]);
        assert_eq!(v[1].u, 0.5);
        assert_eq!(v[2].pos, v[3].pos);
    }
    #[test]
    fn indexed_and_flat_quads() {
        let mut m = triangle();
        m["positions"][2] = json!([2, 1, 0]);
        for k in ["positions", "normals", "uvs"] {
            let last = m[k][2].clone();
            m[k].as_array_mut().unwrap().push(last);
        }
        m["positions"][3] = json!([1, 1, 0]);
        m["uvs"][3] = json!([0.25, 1]);
        m["normalized_uvs"] = json!(true);
        for p in [
            json!("quad_list"),
            json!([[[0, 0, 3], [1, 0, 1], [2, 0, 2], [3, 0, 0]]]),
        ] {
            m["polys"] = p;
            let mut out = vec![];
            mesh(&m, Vec3::ZERO, [16.; 2], 1, &mut out).unwrap();
            assert_eq!(
                out[0].vertices[if m["polys"].is_string() { 3 } else { 0 }].u,
                0.25
            );
            assert_eq!(out[0].normal, [0., 0., 1.]);
        }
    }
    #[test]
    fn invalid_indices_and_budget() {
        let mut m = triangle();
        assert!(mesh(&m, Vec3::ZERO, [1.; 2], 0, &mut vec![]).is_err());
        for bad in [
            json!("quad_list"),
            json!([[[0, 0, 0], [1, 0, 0], [2, 0, 4294967296u64]]]),
            json!([[[0, 0, 0], [1, -1, 0], [2, 0, 0]]]),
        ] {
            m["polys"] = bad;
            assert!(mesh(&m, Vec3::ZERO, [1.; 2], 1, &mut vec![]).is_err());
        }
    }
}

fn cube(
    c: &Value,
    b: &Value,
    pivot: Vec3,
    tex: [f32; 2],
    out: &mut Vec<ModelPolygon>,
) -> Result<()> {
    let origin = xyz(&c["origin"])? - pivot;
    let size = xyz(&c["size"])?;
    let grow = c
        .get("inflate")
        .or_else(|| b.get("inflate"))
        .map(num)
        .transpose()?
        .unwrap_or(0.);
    if size.min_element() < 0. || size.min_element() + 2. * grow < 0. {
        return Err("negative cube".into());
    }
    let mut lo = origin - Vec3::splat(grow);
    let mut hi = origin + size + Vec3::splat(grow);
    let mirror = c
        .get("mirror")
        .or_else(|| b.get("mirror"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if mirror {
        std::mem::swap(&mut lo.x, &mut hi.x)
    }
    let [x, y, z] = lo.to_array();
    let [xx, yy, zz] = hi.to_array();
    let corners = [
        [x, y, z],
        [xx, y, z],
        [xx, yy, z],
        [x, yy, z],
        [x, y, zz],
        [xx, y, zz],
        [xx, yy, zz],
        [x, yy, zz],
    ];
    let center = c.get("pivot").map(xyz).transpose()?.unwrap_or(pivot) - pivot;
    let r = opt(c, "rotation")? * std::f32::consts::PI / 180.;
    let rot = Quat::from_euler(EulerRot::ZYX, r.z, r.y, r.x);
    let [w, h, d] = size.to_array();
    let per_face = c["uv"].is_object();
    let [u, v] = if per_face { [0., 0.] } else { uv(&c["uv"])? };
    let start = out.len();
    for (name, indices, normal, mut at, mut span) in [
        ("down", [5, 4, 0, 1], -Vec3::Y, [u + d, v + d], [w, -d]),
        ("up", [2, 3, 7, 6], Vec3::Y, [u + d + w, v], [w, d]),
        ("west", [0, 4, 7, 3], -Vec3::X, [u, v + d + h], [d, -h]),
        ("north", [1, 0, 3, 2], -Vec3::Z, [u + d, v + d + h], [w, -h]),
        (
            "east",
            [5, 1, 2, 6],
            Vec3::X,
            [u + d + w, v + d + h],
            [d, -h],
        ),
        (
            "south",
            [4, 5, 6, 7],
            Vec3::Z,
            [u + d + w + d, v + d + h],
            [w, -h],
        ),
    ] {
        if per_face {
            let Some(face) = c["uv"].get(name) else {
                continue;
            };
            at = uv(&face["uv"])?;
            span = face
                .get("uv_size")
                .map(uv)
                .transpose()?
                .unwrap_or([span[0], span[1].abs()]);
            if name != "up" {
                at[1] += span[1];
                span[1] = -span[1]
            }
        }
        let mut vertices = std::array::from_fn(|i| {
            let pos = rot * (Vec3::from_array(corners[indices[i]]) - center) + center;
            ModelVertex::new(
                pos.to_array(),
                (at[0] + if i == 0 || i == 3 { span[0] } else { 0. }) / tex[0],
                (at[1] + if i >= 2 { span[1] } else { 0. }) / tex[1],
            )
        });
        let mut n = normal;
        if mirror {
            vertices.reverse();
            n.x = -n.x
        }
        out.push(ModelPolygon::new(vertices, (rot * n).to_array()));
    }
    if out.len() == start {
        return Err("cube has no faces".into());
    }
    Ok(())
}
/// Read one Bedrock geometry. Pivot and cube positions are in model-local texels, Y up.
pub fn geometry(bytes: &[u8]) -> Result<ModelPart> {
    if bytes.len() > 4194304 {
        return Err("geometry size".into());
    }
    let doc: Value = serde_json::from_slice(bytes).map_err(err)?;
    let g = &doc["minecraft:geometry"][0];
    let desc = &g["description"];
    let tex = [num(&desc["texture_width"])?, num(&desc["texture_height"])?];
    if tex.iter().any(|n| *n <= 0.) {
        return Err("texture dimensions".into());
    }
    let bones = g["bones"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() < 256)
        .ok_or("bone count")?;
    let mut nodes = Map::new();
    let mut faces = 0;
    for b in bones {
        let name = b["name"]
            .as_str()
            .filter(|n| !n.is_empty() && n.len() <= 128 && !n.contains('/'))
            .ok_or("bone name")?;
        let pivot = opt(b, "pivot")?;
        let r = opt(b, "rotation")? * std::f32::consts::PI / 180.;
        let parent = b
            .get("parent")
            .map(|x| x.as_str().ok_or("parent name"))
            .transpose()?
            .unwrap_or("");
        let mut polys = vec![];
        if let Some(m) = b.get("poly_mesh") {
            mesh(m, pivot, tex, 8192 - faces, &mut polys)?;
            faces += polys.len();
        }
        if let Some(cubes) = b.get("cubes") {
            for c in cubes.as_array().ok_or("cube list")? {
                let before = polys.len();
                cube(c, b, pivot, tex, &mut polys)?;
                faces += polys.len() - before;
                if faces > 8192 {
                    return Err("face limit".into());
                }
            }
        }
        if nodes.insert(name, (parent, pivot, r, polys)).is_some() {
            return Err("duplicate bone".into());
        }
    }
    if faces == 0 {
        return Err("empty geometry".into());
    }
    let mut children: Map<&str, Vec<(String, ModelPart)>> = Map::new();
    for _ in 0..48 {
        if nodes.is_empty() {
            return Ok(ModelPart::new(
                vec![],
                children.remove("").unwrap_or_default(),
                PartPose::ZERO,
            ));
        }
        let parents: BTreeSet<_> = nodes.values().map(|v| v.0).collect();
        let leaves: Vec<_> = nodes
            .keys()
            .copied()
            .filter(|n| !parents.contains(n))
            .collect();
        if leaves.is_empty() {
            return Err("cyclic bones".into());
        }
        for name in leaves {
            let (parent, pivot, r, polys) = nodes.remove(name).unwrap();
            let pos = if parent.is_empty() {
                pivot
            } else {
                pivot - nodes.get(parent).ok_or("unknown parent")?.1
            };
            let pose = PartPose::offset_and_rotation(pos.x, pos.y, pos.z, r.x, r.y, r.z);
            let part = ModelPart::new(polys, children.remove(name).unwrap_or_default(), pose);
            children
                .entry(parent)
                .or_default()
                .push((name.into(), part));
        }
    }
    Err("bone depth".into())
}
fn image(bytes: &[u8]) -> Result<([u32; 2], Vec<u8>)> {
    let mut d = png::Decoder::new(Cursor::new(bytes));
    d.set_limits(png::Limits { bytes: 32 << 20 });
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = d.read_info().map_err(err)?;
    let info = reader.info();
    if info.width > 2048 || info.height > 2048 || info.animation_control.is_some() {
        return Err("expected static PNG up to 2048 per side".into());
    }
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("PNG size")?];
    let frame = reader.next_frame(&mut pixels).map_err(err)?;
    reader.finish().map_err(err)?;
    let mut out = Vec::with_capacity((frame.width * frame.height * 4) as usize);
    for c in pixels[..frame.buffer_size()].chunks_exact(frame.color_type.samples()) {
        match c {
            [g] => out.extend([*g, *g, *g, 255]),
            [g, a] => out.extend([*g, *g, *g, *a]),
            [r, g, b] => out.extend([*r, *g, *b, 255]),
            [_, _, _, _] => out.extend_from_slice(c),
            _ => return Err("PNG channels".into()),
        }
    }
    Ok(([frame.width, frame.height], out))
}

#[path = "model_binding.rs"]
mod binding;
/// A validated pack ready for client upload.
pub struct Pack {
    mappings: Value,
    model: ModelPart,
    size: [u32; 2],
    pixels: Vec<u8>,
    program: Option<std::sync::Arc<Program>>,
}
impl Pack {
    pub fn load_auto(files: &dyn ConfigFiles, dir: &str, texture: usize) -> Result<Self> {
        Self::load(files, dir, texture, &["@auto"])
    }
    /// Read files.player.model.main and the selected texture. Empty roots select static mode.
    pub fn load(
        files: &dyn ConfigFiles,
        dir: &str,
        texture: usize,
        roots: &[&str],
    ) -> Result<Self> {
        Self::decode(
            |file, limit| read(files, &path(dir, file)?, limit),
            texture,
            roots,
        )
    }
    fn decode(
        mut get: impl FnMut(&str, usize) -> Result<Vec<u8>>,
        texture: usize,
        roots: &[&str],
    ) -> Result<Self> {
        let manifest: Value = serde_json::from_slice(&get("ysm.json", 262144)?).map_err(err)?;
        let player = &manifest["files"]["player"];
        let main = player["model"]["main"].as_str().ok_or("model.main")?;
        let tex = player["texture"][texture].as_str().ok_or("texture index")?;
        let geo = get(main, 4 << 20)?;
        let model = geometry(&geo)?;
        let mappings = binding::mappings(&manifest, &geo)?;
        let program = if roots.is_empty() {
            None
        } else {
            let mut docs = vec![];
            let mut left = 4 << 20;
            let mut seen = BTreeSet::new();
            let animations = player
                .get("animation")
                .map(|a| a.as_object().ok_or("animation map"))
                .transpose()?;
            let controllers = player
                .get("animation_controllers")
                .map(|a| a.as_array().ok_or("controller list"))
                .transpose()?;
            for file in animations
                .into_iter()
                .flat_map(|a| a.values())
                .chain(controllers.into_iter().flatten())
            {
                let key = file.as_str().ok_or("animation filename")?;
                if !seen.insert(key) {
                    continue;
                }
                if docs.len() >= 64 {
                    return Err("too many animation files".into());
                }
                let bytes = get(key, left)?;
                left = left.checked_sub(bytes.len()).ok_or("animation size")?;
                docs.push(bytes);
            }
            binding::compile(&model, docs, roots)?
        };
        let (size, pixels) = image(&get(tex, 16 << 20)?)?;
        Ok(Self {
            mappings,
            model,
            size,
            pixels,
            program: program.map(std::sync::Arc::new),
        })
    }
    /// Use this exact tree to prepare resource and locator mappings.
    pub fn model(&self) -> &ModelPart {
        &self.model
    }
    /// Upload once; failed replacements retain the previous model and playback.
    pub fn install(
        self,
        cache: &mut EntitySkins,
        host: &mut dyn ClientHost,
        id: Identifier,
    ) -> Result<()> {
        let mut mappings = self.mappings;
        if let Some(map) = mappings["particle_effects"].as_object_mut() {
            map.retain(|_, v| {
                v.as_str()
                    .is_some_and(|id| cache.particles.contains_key(id))
            });
            for id in cache.particles.keys() {
                map.entry(id.clone())
                    .or_insert_with(|| Value::String(id.clone()));
            }
        }
        let res = super::ysm::Resources::compile(
            &self.model,
            &serde_json::to_vec(&mappings).map_err(err)?,
            |id| cache.particles.get(id).copied(),
        )?;
        cache
            .install(host, id.clone(), &self.model, self.size, &self.pixels)
            .map_err(|e| format!("{e:?}"))?;
        cache.entries.get_mut(&id).unwrap().resources = Some(res);
        if let Some(program) = self.program {
            cache.attach_program(&id, program)
        }
        Ok(())
    }
}
fn record(world: &str) -> Result<ConfigPath> {
    if !ConfigPath::is_valid_name(world) || world.len() > 96 {
        return Err("invalid world key".into());
    }
    path("skin-selections", &format!("{world}.json"))
}
fn encode(choices: &Map<u128, Identifier>) -> Result<Vec<u8>> {
    if choices.len() > 4096 {
        return Err("selection count".into());
    }
    let map: Map<_, _> = choices
        .iter()
        .map(|(uuid, id)| (format!("{uuid:032x}"), id.to_string()))
        .collect();
    let bytes = serde_json::to_vec(&map).map_err(err)?;
    if bytes.len() > 1048576 {
        return Err("selection size".into());
    }
    Ok(bytes)
}
fn decode_records(bytes: &[u8]) -> Result<Map<u128, Identifier>> {
    let map: Map<String, String> = serde_json::from_slice(bytes).map_err(err)?;
    if map.len() > 4096 {
        return Err("selection count".into());
    }
    let mut out = Map::new();
    for (key, name) in map {
        let uuid = u128::from_str_radix(&key, 16).map_err(err)?;
        if key != format!("{uuid:032x}") {
            return Err("invalid UUID".into());
        }
        out.insert(uuid, Identifier::parse_namespaced(&name).ok_or("skin id")?);
    }
    Ok(out)
}
impl EntitySkins {
    /// Persist stable IDs only. Pass a stable unique key per world or server.
    pub fn save_world(&self, files: &dyn ConfigFiles, world: &str) -> Result<()> {
        files
            .write(&record(world)?, &encode(self.world_choices())?)
            .map_err(err)
    }
    /// Replace the selection atomically. Uninstalled IDs resolve after their pack loads.
    pub fn restore_world(&mut self, files: &dyn ConfigFiles, world: &str) -> Result<usize> {
        let p = record(world)?;
        let choices = if files.stat(&p).map_err(err)?.is_some() {
            decode_records(&read(files, &p, 1048576)?)?
        } else {
            Map::new()
        };
        let count = choices.len();
        self.replace_choices(choices);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::{ConfigEntry, ConfigFileError, ConfigStat, KeptModel};
    use std::cell::RefCell;
    #[derive(Default)]
    pub(super) struct Disk(RefCell<Map<String, Vec<u8>>>);
    type Io<T> = std::result::Result<T, ConfigFileError>;
    impl ConfigFiles for Disk {
        fn read(&self, p: &ConfigPath) -> Io<Vec<u8>> {
            self.0
                .borrow()
                .get(p.as_str())
                .cloned()
                .ok_or(ConfigFileError::NotFound)
        }
        fn write(&self, p: &ConfigPath, b: &[u8]) -> Io<()> {
            self.0.borrow_mut().insert(p.as_str().into(), b.to_vec());
            Ok(())
        }
        fn stat(&self, p: &ConfigPath) -> Io<Option<ConfigStat>> {
            Ok(self.0.borrow().get(p.as_str()).map(|b| {
                mod_api::__private::built::ConfigStat {
                    kind: ConfigEntryKind::File,
                    len: b.len() as u64,
                    modified_millis: 0,
                }
                .into()
            }))
        }
        fn list(&self, p: &ConfigPath, after: Option<&str>, _: u32) -> Io<Vec<ConfigEntry>> {
            if after.is_some() {
                return Ok(vec![]);
            }
            let file = path(p.as_str(), "ysm.json").unwrap();
            Ok(vec![
                mod_api::__private::built::ConfigEntry {
                    name: "ysm.json".into(),
                    stat: self.stat(&file)?.unwrap(),
                }
                .into(),
            ])
        }
        fn delete(&self, _: &ConfigPath) -> Io<()> {
            unreachable!()
        }
    }
    fn id(name: &str) -> Identifier {
        Identifier::from_parts("maid", name).unwrap()
    }
    pub(super) const GEO:&[u8]=br#"{"minecraft:geometry":[{"description":{"texture_width":16,"texture_height":16},"bones":[{"name":"tail","parent":"body","pivot":[0,5,0],"cubes":[{"origin":[0,5,0],"size":[1,2,3],"uv":{"north":{"uv":[1,2],"uv_size":[1,2]}}}]},{"name":"body","pivot":[0,3,0],"cubes":[{"origin":[0,0,0],"size":[2,3,2],"uv":[0,0]}]}]}]}"#;
    #[test]
    fn load_open_animated_pack() {
        let d = Disk::default();
        let mut png = vec![];
        {
            let mut encoder = png::Encoder::new(&mut png, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&[12, 34, 56, 78])
                .unwrap();
        }
        let put = |file: &str, bytes: &[u8]| d.write(&path("fox", file).unwrap(), bytes).unwrap();
        put("ysm.json",br#"{"files":{"player":{"model":{"main":"model.json"},"texture":["skin.png"],"animation":{"main":"a.json"},"animation_controllers":["c.json"]}}}"#);
        put("model.json", GEO);
        put("skin.png", &png);
        put(
            "a.json",
            br#"{"animations":{"wave":{"bones":{"tail":{"rotation":[0,45,0]}}}}}"#,
        );
        put(
            "c.json",
            br#"{"animation_controllers":{"main":{"states":{"default":{"animations":["wave"]}}}}}"#,
        );
        assert!(Pack::load_auto(&d, "fox", 0).unwrap().program.is_some());
        let pack = Pack::load(&d, "fox", 0, &["main"]).unwrap();
        assert_eq!(pack.pixels, [12, 34, 56, 78]);
        let body = pack.model.get_child("body").unwrap();
        assert_eq!(body.polygons.len(), 6);
        let tail = body.get_child("tail").unwrap();
        assert_eq!(tail.y, 2.);
        assert_eq!(tail.polygons.len(), 1);
        assert_eq!(tail.polygons[0].vertices[0].u, 2. / 16.);
        let pose = pack
            .program
            .unwrap()
            .player()
            .sample(0., &Default::default());
        assert_eq!(pose[0].index, 2);
        assert_eq!(pose[0].pose.y_rot, 45f32.to_radians());
        put("skin.png", b"bad");
        assert!(Pack::load(&d, "fox", 0, &[]).is_err());
        assert!(path("fox", "../other").is_err());
        assert!(
            geometry(
                &String::from_utf8_lossy(GEO)
                    .replace("\"parent\":\"body\"", "\"parent\":\"tail\"")
                    .into_bytes()
            )
            .is_err()
        );
    }
    #[test]
    fn restart_two_entities_before_resource_reload() {
        let disk = Disk::default();
        let mut cache = EntitySkins::new(&id("uuid"));
        for (uuid, name) in [(1, "red"), (u128::MAX, "blue")] {
            cache.publish(id(name), id(name), KeptModel::new(1, 1));
            assert!(cache.select(uuid, &id(name)));
        }
        cache.save_world(&disk, "world1").unwrap();
        drop(cache);
        let mut next = EntitySkins::new(&id("uuid"));
        assert_eq!(next.restore_world(&disk, "world1").unwrap(), 2);
        for (uuid, name, handle) in [(1, "red", 5), (u128::MAX, "blue", 7)] {
            assert!(next.frame_at(uuid, 0., &Default::default()).is_none());
            next.publish(id(name), id(name), KeptModel::new(handle, 1));
            assert_eq!(
                next.frame_at(uuid, 0., &Default::default())
                    .unwrap()
                    .0
                    .model
                    .handle,
                handle
            );
        }
        disk.write(&record("world1").unwrap(), b"{").unwrap();
        assert!(next.restore_world(&disk, "world1").is_err());
        assert_eq!(next.selected(1), Some(&id("red")));
        assert_eq!(next.restore_world(&disk, "world2").unwrap(), 0);
        assert!(next.selected(1).is_none());
    }
}
