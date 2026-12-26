use super::*;
use serde_json::json;

pub(super) fn compile(
    model: &ModelPart,
    mut docs: Vec<Vec<u8>>,
    roots: &[&str],
) -> Result<Option<Program>> {
    let auto = roots == ["@auto"];
    let mut top = BTreeSet::new();
    let mut children = BTreeSet::new();
    let mut clips = BTreeSet::new();
    if auto {
        for data in &docs {
            let doc: Value = serde_json::from_slice(data).map_err(err)?;
            if let Some(a) = doc.get("animations") {
                clips.extend(a.as_object().ok_or("animation object")?.keys().cloned());
            }
            if let Some(c) = doc.get("animation_controllers") {
                for (id, controller) in c.as_object().ok_or("controller object")? {
                    top.insert(id.clone());
                    for name in controller["states"]
                        .as_object()
                        .ok_or("controller states")?
                        .keys()
                    {
                        if let Some(s) = name.strip_prefix("ysm-entry-") {
                            children.insert(format!("{id}.{s}"));
                        }
                    }
                }
            }
        }
        top.retain(|name| !children.contains(name));
        if top.is_empty() {
            if clips.is_empty() {
                return if docs.is_empty() {
                    Ok(None)
                } else {
                    Err("no supported animations".into())
                };
            }
            let pick = |names: &[&str]| {
                names.iter().find_map(|name| {
                    clips
                        .iter()
                        .find(|k| k.rsplit('.').next().unwrap_or(k).eq_ignore_ascii_case(name))
                })
            };
            let idle = pick(&["idle", "stand", "default"])
                .or_else(|| (clips.len() == 1).then(|| clips.first().unwrap()))
                .ok_or("no idle clip or controller")?;
            let mut states = json!({"default":{"animations":[idle]}});
            if let Some(walk) = pick(&["walk", "move", "run"]).filter(|x| *x != idle) {
                states["default"]["transitions"] =
                    json!([{"moving":"query.modified_move_speed > 0.01"}]);
                states["moving"] = json!({"animations":[walk],"transitions":[{"default":"query.modified_move_speed <= 0.01"}]});
            }
            top.insert("nclr.auto".to_owned());
            docs.push(
                serde_json::to_vec(
                    &json!({"animation_controllers":{"nclr.auto":{"states":states}}}),
                )
                .map_err(err)?,
            );
        }
    }
    let detected = top.iter().map(String::as_str).collect::<Vec<_>>();
    Program::compile(
        model,
        &docs.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        if auto { &detected } else { roots },
    )
    .map(Some)
}

pub(super) fn mappings(manifest: &Value, geo: &[u8]) -> Result<Value> {
    let mut map = json!({"locators":{},"sound_effects":{},"particle_effects":{}});
    let geometry: Value = serde_json::from_slice(geo).map_err(err)?;
    for bone in geometry["minecraft:geometry"][0]["bones"]
        .as_array()
        .ok_or("bones")?
    {
        if let Some(locators) = bone["locators"].as_object() {
            let pivot = opt(bone, "pivot")?;
            for (name, v) in locators {
                let offset = xyz(v.get("offset").unwrap_or(v))? - pivot;
                if map["locators"].get(name).is_some() {
                    return Err(format!("duplicate locator {name}"));
                }
                map["locators"][name] = json!({"bone":bone["name"],"offset":offset.to_array()});
            }
        }
    }
    for src in [
        manifest,
        &manifest["files"]["player"],
        &manifest["resources"],
    ] {
        for field in ["locators", "sound_effects", "particle_effects"] {
            if let Some(entries) = src[field].as_object() {
                for (key, v) in entries {
                    map[field][key] = if field != "locators"
                        && v.is_string()
                        && !v.as_str().unwrap().contains(':')
                    {
                        Value::String(format!("minecraft:{}", v.as_str().unwrap()))
                    } else {
                        v.clone()
                    };
                }
            }
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inferred_idle_and_walk() {
        let model = geometry(super::super::tests::GEO).unwrap();
        let docs=vec![br#"{"animations":{"animation.fox.idle":{"bones":{"tail":{"rotation":[1,0,0]}}},"animation.fox.walk":{"bones":{"tail":{"rotation":[2,0,0]}}}}}"#.to_vec()];
        let p = compile(&model, docs, &["@auto"]).unwrap().unwrap();
        let mut player = std::sync::Arc::new(p).player();
        let mut input = super::super::super::ysm::Inputs::default();
        player.sample(0., &input);
        input.set("query.modified_move_speed", 1.);
        player.sample(0.1, &input);
        assert_eq!(player.state("nclr.auto"), Some("moving"));
    }
    #[test]
    fn aliases_and_locator() {
        let mut geo: Value = serde_json::from_slice(super::super::tests::GEO).unwrap();
        geo["minecraft:geometry"][0]["bones"][1]["locators"] = json!({"nose":[1,4,2]});
        let m=mappings(&json!({"resources":{"sound_effects":{"step":"block.grass.step"},"particle_effects":{"p":"minecraft:cloud"}}}),&serde_json::to_vec(&geo).unwrap()).unwrap();
        assert_eq!(m["sound_effects"]["step"], "minecraft:block.grass.step");
        assert_eq!(m["locators"]["nose"]["offset"], json!([1.0, 1.0, 2.0]));
    }
}
