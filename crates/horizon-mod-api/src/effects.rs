use super::*;
use mod_api::{ClientHost, ParticleOptions, SoundPlay, SoundSource};

/// An event is queued during sampling, then consumed once in a writable client hook.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// A logical sound name, gain and playback rate.
    Sound {
        name: String,
        volume: f32,
        pitch: f32,
    },
    /// A logical particle name and optional model locator.
    Particle {
        name: String,
        locator: Option<String>,
        bind_to_actor: bool,
    },
}
impl Effect {
    /// Resolve aliases using the owning mod's registered resources. Supply the
    /// locator's world position (or the entity origin) and initial velocity.
    pub fn emit(
        &self,
        host: &mut dyn ClientHost,
        at: [f64; 3],
        velocity: [f64; 3],
        sound: impl FnOnce(&str) -> Option<String>,
        particle: impl FnOnce(&str) -> Option<ParticleOptions>,
    ) -> bool {
        if !at.iter().chain(&velocity).all(|x| x.is_finite()) {
            return false;
        }
        match self {
            Self::Sound {
                name,
                volume,
                pitch,
            } => sound(name).is_some_and(|id| {
                let play = SoundPlay::at(&id, SoundSource::Neutral, at)
                    .with_volume(*volume)
                    .with_pitch(*pitch);
                host.play_local_sound(&play, 0).is_some()
            }),
            Self::Particle { name, .. } => {
                particle(name).is_some_and(|options| host.add_particle(&options, at, velocity))
            }
        }
    }
}
pub(super) struct Cue {
    at: f32,
    kind: Kind,
}
enum Kind {
    Sound(String, Expr, Expr),
    Particle(String, Option<String>, bool, Scripts),
    Script(Scripts),
}
fn entries(value: &Value) -> &[Value] {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(value))
}
fn code(value: &Value) -> Result<Scripts> {
    if value.is_null() {
        return Ok(vec![]);
    }
    if value.is_string() {
        scripts(&Value::Array(vec![value.clone()]))
    } else {
        scripts(value)
    }
}
pub(super) fn cues(data: &Value, clip: bool) -> Result<Vec<Cue>> {
    let mut out = vec![];
    for field in ["timeline", "sound_effects", "particle_effects"] {
        let Some(values) = data.get(field) else {
            continue;
        };
        let mut insert = |at: f32, value: &Value| -> Result<()> {
            if !at.is_finite() || !(0.0..=1e6).contains(&at) {
                return Err("invalid event time".into());
            }
            for item in entries(value) {
                if out.len() >= 256 {
                    return Err("event limit".into());
                }
                let kind = if field == "timeline" {
                    Kind::Script(code(item)?)
                } else {
                    let name = item
                        .as_str()
                        .or_else(|| item["effect"].as_str())
                        .filter(|n| !n.is_empty() && n.len() <= 256)
                        .ok_or("missing effect name")?
                        .to_owned();
                    if field == "sound_effects" {
                        let param = |k: &str| item.get(k).map(expr).unwrap_or(Ok(Expr::Num(1.)));
                        Kind::Sound(name, param("volume")?, param("pitch")?)
                    } else {
                        let loc = item
                            .get("locator")
                            .map(|x| {
                                x.as_str()
                                    .filter(|s| s.len() <= 256)
                                    .map(str::to_owned)
                                    .ok_or("bad locator")
                            })
                            .transpose()?;
                        let bind = item
                            .get("bind_to_actor")
                            .map(|x| x.as_bool().ok_or("bad binding"))
                            .transpose()?
                            .unwrap_or(true);
                        Kind::Particle(name, loc, bind, code(&item["pre_effect_script"])?)
                    }
                };
                out.push(Cue { at, kind });
            }
            Ok(())
        };
        if clip {
            for (key, val) in obj(values)? {
                insert(key.parse().map_err(|_| "invalid event time")?, val)?
            }
        } else {
            insert(0., values)?
        }
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    Ok(out)
}
pub(super) fn end(cues: &[Cue]) -> f32 {
    cues.last().map_or(0., |c| c.at)
}
fn fire(cue: &Cue, f: &Frame, v: &mut Vars, out: &mut Vec<Effect>) {
    let frame = Frame { time: cue.at, ..*f };
    match &cue.kind {
        Kind::Script(s) => run(s, &frame, v),
        Kind::Sound(name, volume, pitch) => {
            if out.len() < 128 {
                out.push(Effect::Sound {
                    name: name.clone(),
                    volume: volume.eval(&frame, v).clamp(0., 4.),
                    pitch: pitch.eval(&frame, v).clamp(0.01, 4.),
                });
            }
        }
        Kind::Particle(name, locator, bind_to_actor, s) => {
            run(s, &frame, v);
            if out.len() < 128 {
                out.push(Effect::Particle {
                    name: name.clone(),
                    locator: locator.clone(),
                    bind_to_actor: *bind_to_actor,
                })
            }
        }
    }
}
pub(super) fn entered(
    a: &Active,
    p: &Program,
    input: &Inputs,
    v: &mut Vars,
    out: &mut Vec<Effect>,
) {
    let f = a.frame(p, a.start, input);
    for cue in &a.state(p).cues {
        fire(cue, &f, v, out)
    }
    crossed(a, p, &f, -1., v, out);
}
// Merge clip timelines in chronological order. Keep at most the most recent
// eight cycles after a long absence. Never iterate over elapsed wall-clock ticks.
pub(super) fn crossed(
    a: &Active,
    p: &Program,
    f: &Frame,
    prev: f32,
    v: &mut Vars,
    out: &mut Vec<Effect>,
) {
    if f.time <= prev {
        return;
    }
    let mut due = Vec::new();
    for (i, weight) in &a.state(p).clips {
        let c = &p.clips[*i];
        if c.cues.is_empty() || weight.eval(f, v) <= 0. {
            continue;
        }
        let looping = c.repeat && c.length > 0.;
        let cycle = |t: f32| {
            if looping {
                (t.max(0.) / c.length).floor() as u64
            } else {
                0
            }
        };
        let last = cycle(f.time);
        // Check one preceding cycle too: a decimal boundary may round up
        // in division but down when the period is multiplied back.
        for n in cycle(prev).saturating_sub(1).max(last.saturating_sub(7))
            ..=last
                .saturating_add(1)
                .min(if looping { u64::MAX } else { 0 })
        {
            let start = n as f32 * c.length;
            for cue in &c.cues {
                let t = if looping && cue.at == c.length {
                    (n.saturating_add(1) as f32) * c.length
                } else {
                    start + cue.at
                };
                if t > prev && t <= f.time && due.len() < 256 {
                    due.push((t, cue))
                }
            }
        }
    }
    due.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, cue) in due {
        fire(cue, f, v, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    fn make(json: &[u8]) -> Result<Player> {
        let root = ModelPart::new(vec![], vec![], PartPose::ZERO);
        Ok(Arc::new(Program::compile(&root, &[json], &["main"])?).player())
    }
    #[test]
    fn looping_crossings_and_one_shot_delivery() {
        let mut p=make(br#"{
      "animations":{"step":{"loop":true,"animation_length":1,
        "sound_effects":{"0":{"effect":"left"},"0.5":{"effect":"right","pitch":"math.clamp(v.pitch,0.1,2)"}},
        "timeline":{"0.25":"v.pitch += 0.5;"},
        "particle_effects":{"0.25":{"effect":"dust","locator":"foot","bind_to_actor":false,"pre_effect_script":"v.pitch+=0.25;"}}}},
      "animation_controllers":{"main":{"states":{"default":{"animations":["step"],"on_entry":"v.pitch=0.5;"}}}}
    }"#).unwrap();
        let input = Inputs::default();
        p.sample(0., &input);
        assert_eq!(p.take_effects().len(), 1);
        p.sample(0., &input);
        assert!(p.take_effects().is_empty());
        p.sample(1.5, &input);
        let e = p.take_effects();
        assert_eq!(e.len(), 5);
        assert_eq!(
            e[0],
            Effect::Particle {
                name: "dust".into(),
                locator: Some("foot".into()),
                bind_to_actor: false
            }
        );
        assert_eq!(
            e[1],
            Effect::Sound {
                name: "right".into(),
                volume: 1.,
                pitch: 1.25
            }
        );
        assert_eq!(
            e[4],
            Effect::Sound {
                name: "right".into(),
                volume: 1.,
                pitch: 2.
            }
        );
        p.sample(1.6, &input);
        assert!(p.take_effects().is_empty());
        p.sample(1e5, &input);
        assert!(p.take_effects().len() <= 24);
    }
    #[test]
    fn terminal_cue_precedes_new_state_and_isolated_instances() {
        let json=br#"{"animations":{"a":{"animation_length":1,"sound_effects":{"1":{"effect":"end"}}}},
    "animation_controllers":{"main":{"states":{"default":{"animations":["a"],"transitions":[{"next":"q.all_animations_finished"}]},
    "next":{"particle_effects":[{"effect":"flash"}],"sound_effects":[{"effect":"bell"}]}}}}}"#;
        let mut a = make(json).unwrap();
        let mut b = a.program.player();
        let input = Inputs::default();
        a.sample(0., &input);
        b.sample(0., &input);
        a.sample(2., &input);
        let e = a.take_effects();
        assert_eq!(e.len(), 3);
        assert!(matches!(&e[0],Effect::Sound{name,..} if name=="end"));
        assert!(b.take_effects().is_empty());
        a.sample(3., &input);
        assert!(a.take_effects().is_empty());
        b.sample(1., &input);
        assert_eq!(b.take_effects(), e);
    }
    #[test]
    fn expression_blocks_and_arities() {
        let input = Inputs::default();
        let f = Frame {
            input: &input,
            time: 0.,
            any: false,
            all: false,
        };
        let check = |s| expression(s).unwrap().eval(&f, &Vars::new());
        assert_eq!(
            check("t.a=v.missing ?? 3; t.a*=2; return math.lerp(t.a, 10, 0.5);"),
            8.
        );
        assert_eq!(check("math.min(math.max(1,4),math.pow(2,3))"), 4.);
        assert_eq!(check("math.atan2(1,0)"), 90.);
        assert_eq!(check("math.lerprotate(170,-170,0.5)"), -180.);
        assert_eq!(check("math.sqrt(-1)"), 0.);
        assert_eq!(check("q.in_range(2,1,3) && math.round(math.pi)==3"), 1.);
        for bad in [
            "math.pow(2)",
            "math.clamp(1,2,3,4)",
            "t.a=1;",
            "math.exec(3)",
        ] {
            assert!(expression(bad).is_err(), "{bad}")
        }
    }
    #[test]
    fn rejects_invalid_events_and_caps_backlog() {
        let mut doc = serde_json::json!({"animation_controllers":{"main":{"states":{"default":{"particle_effects":[{"effect":""}]}}}}});
        assert!(make(doc.to_string().as_bytes()).is_err());
        doc["animation_controllers"]["main"]["states"]["default"]["particle_effects"] =
            serde_json::json!(vec!["spark"; 150]);
        let mut p = make(doc.to_string().as_bytes()).unwrap();
        p.sample(0., &Inputs::default());
        assert_eq!(p.take_effects().len(), 128);
        doc["animations"] = serde_json::json!({"bad":{"sound_effects":{"NaN":"boom"}}});
        assert!(make(doc.to_string().as_bytes()).is_err());
    }
}
