//! 1.21.5's player commands and hanging-entity metadata, from vanilla's codecs/registrations.
use super::*;
use crate::adapter::pinned_ids::entity_type as entity;

// In 770, section data has no long-array lengths but vanilla still
// includes their VarInt sizes in the allocation. Proxies may remove any
// part of that tail. Only the selected dimension tells us where to stop.
#[derive(Default)]
pub(in crate::adapter) struct ChunkShape {
    counts: Vec<usize>,
    pub(in crate::adapter) active: usize,
}

impl ChunkShape {
    pub(super) fn select(&mut self, id: i32, level: &str) -> Result<()> {
        // Some peers skip synchronization for an entirely vanilla registry.
        // Never carry over the previous dimension on a failed lookup.
        self.active = 0;
        self.active = if self.counts.is_empty()
            && matches!(
                level,
                "minecraft:overworld" | "minecraft:the_nether" | "minecraft:the_end"
            ) {
            crate::registry::DimensionType::vanilla(level).sections()
        } else {
            *self
                .counts
                .get(id as usize)
                .ok_or_else(|| crate::Error::new("unknown 1.21.5 dimension type"))?
        };
        Ok(())
    }
}

fn sections(r: &mut Reader, w: &mut Writer, count: usize, biomes_only: bool) -> Result<()> {
    if count == 0 {
        return Err(crate::Error::new("missing 1.21.5 dimension"));
    }
    let size = r.count(r.remaining())?;
    let mut data = Reader::new(r.bytes(size)?);
    let mut out = Writer::new();
    let mut padding = 0;
    for _ in 0..count {
        if !biomes_only {
            out.i16(data.i16()?);
        }
        for strategy in [Strategy::Blocks, Strategy::Biomes]
            .into_iter()
            .skip(usize::from(biomes_only))
        {
            let palette = Paletted::read(&mut data, strategy, 0)?;
            padding +=
                ((usize::BITS - palette.data.len().max(1).leading_zeros()).div_ceil(7)) as usize;
            palette.write(&mut out);
        }
    }
    if data.remaining() > padding {
        return Err(crate::Error::new("invalid 1.21.5 chunk padding"));
    }
    w.byte_array(&out.data);
    Ok(())
}

pub(super) fn clientbound(
    session: &Session,
    state: State,
    id: i32,
    payload: &[u8],
) -> Result<Option<Vec<u8>>> {
    if session.version != ServerVersion::V1_21_5 {
        return Ok(None);
    }
    use packet_ids::{configuration::clientbound as cfg, play::clientbound as cb};
    let mut r = Reader::new(payload);
    let mut w = Writer::new();
    match (state, id) {
        (State::Configuration, cfg::REGISTRY_DATA) => {
            if r.string(32767)? == "minecraft:dimension_type" {
                let packet = configuration::RegistryData::read(&mut Reader::new(payload))?;
                let n = packet.entries.len();
                let mut registry = crate::registry::Dynamic::default();
                registry.try_add(packet).map_err(crate::Error::new)?;
                session.chunk_shape.lock().unwrap().counts = (0..n)
                    .map(|i| registry.dimension(i as i32).sections())
                    .collect();
            }
            return Ok(None);
        }
        (State::Play, cb::START_CONFIGURATION) => {
            *session.chunk_shape.lock().unwrap() = Default::default();
            return Ok(None);
        }
        (State::Play, cb::LEVEL_CHUNK_WITH_LIGHT) => {
            let count = session.chunk_shape.lock().unwrap().active;
            w.bytes(r.bytes(8)?);
            crate::chunk::Heightmaps::write(&crate::chunk::Heightmaps::read(&mut r)?, &mut w);
            sections(&mut r, &mut w, count, false)?;
            w.bytes(r.rest());
        }
        (State::Play, cb::CHUNKS_BIOMES) => {
            let count = session.chunk_shape.lock().unwrap().active;
            let n = r.count(r.remaining() / 9)?;
            w.varint(n as i32);
            for _ in 0..n {
                w.i64(r.i64()?);
                sections(&mut r, &mut w, count, true)?;
            }
            if r.remaining() != 0 {
                return Err(crate::Error::new("trailing 1.21.5 biome data"));
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(w.data))
}

/// 1.21.6 removed PRESS_SHIFT_KEY and RELEASE_SHIFT_KEY, shifting every other action by two.
pub(super) fn player_command(payload: &[u8]) -> Result<Vec<u8>> {
    let mut r = Reader::new(payload);
    let mut w = Writer::new();
    w.varint(r.varint()?);
    w.varint(r.varint()? + 2);
    w.varint(r.varint()?);
    Ok(w.data)
}

/// Input still has the shift bit, but the 1.21.5 server changes the entity flag only on a command.
pub(super) fn input(session: &Session, payload: &[u8]) -> Result<()> {
    let shift = Reader::new(payload).u8()? & 32 != 0;
    let mut local = session.local_player.lock().unwrap();
    if let Some((entity, was_shift)) = local.as_mut()
        && *was_shift != shift
    {
        let mut w = Writer::new();
        w.varint(
            session
                .version
                .serverbound_id(State::Play, packet_ids::play::serverbound::PLAYER_COMMAND)
                .unwrap(),
        );
        w.varint(*entity);
        w.varint(if shift { 0 } else { 1 });
        w.varint(0);
        session.outgoing.lock().unwrap().push(w.data);
        *was_shift = shift;
    }
    Ok(())
}

/// HangingEntity added DATA_DIRECTION at index 8; the subclasses' existing fields moved up one.
pub(super) fn entity_data(session: &Session, data: &mut play::SetEntityData) {
    if matches!(
        session.kinds.lock().unwrap().get(&data.id).copied(),
        Some(entity::GLOW_ITEM_FRAME | entity::ITEM_FRAME | entity::PAINTING)
    ) {
        for (index, _, _) in &mut data.values {
            if *index >= 8 {
                *index += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity_data::{Value, serializer};

    #[test]
    fn commands_keep_their_actions_and_shift_only_sends_transitions() {
        let session = Session::new(ServerVersion::V1_21_5);
        *session.local_player.lock().unwrap() = Some((42, false));
        for action in 0..=6 {
            let (id, body) = super::super::serverbound(
                &session,
                State::Play,
                packet_ids::play::serverbound::PLAYER_COMMAND,
                &[42, action, 75],
            )
            .unwrap()
            .unwrap();
            assert_eq!((id, body), (40, vec![42, action + 2, 75])); // vanilla 1.21.5 packet table
        }
        for (input, command) in [
            (0, None),
            (32, Some(0)),
            (33, None),
            (0, Some(1)),
            (1, None),
        ] {
            let (_, body) = super::super::serverbound(
                &session,
                State::Play,
                packet_ids::play::serverbound::PLAYER_INPUT,
                &[input],
            )
            .unwrap()
            .unwrap();
            assert_eq!(body, [input]);
            let extra = session.take_outgoing();
            assert_eq!(
                extra,
                command
                    .map(|action| vec![40, 42, action, 0])
                    .into_iter()
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn swings_attacks_and_both_interactions_use_the_1_21_5_packet_ids() {
        let session = Session::new(ServerVersion::V1_21_5);
        use packet_ids::play::serverbound as sb;
        assert_eq!(
            super::super::serverbound(&session, State::Play, sb::PUNCH, &[]).unwrap(),
            Some((59, vec![0]))
        );
        assert_eq!(
            super::super::serverbound(&session, State::Play, sb::ATTACK, &[42]).unwrap(),
            Some((24, vec![42, 1, 0]))
        );
        let mut w = Writer::new();
        w.varint(42);
        w.varint(0);
        crate::buf::LpVec3::write(&[0.0, 0.0, 0.0], &mut w);
        w.bool(false);
        let (id, body) = super::super::serverbound(&session, State::Play, sb::INTERACT, &w.data)
            .unwrap()
            .unwrap();
        assert_eq!(id, 24);
        assert_eq!(body[..2], [42, 2]);
        assert_eq!(session.take_outgoing(), [vec![24, 42, 0, 0, 0]]);
    }

    #[test]
    fn hanging_fields_move_but_other_entity_fields_stay() {
        let session = Session::new(ServerVersion::V1_21_5);
        for kind in [61, 74, 94, 159] {
            session.kinds.lock().unwrap().insert(42, kind);
            let mut data = play::SetEntityData {
                id: 42,
                values: vec![
                    (0, serializer::BYTE, Value::Byte(2)),
                    (8, serializer::INT, Value::Int(3)),
                    (9, serializer::INT, Value::Int(4)),
                ],
            };
            entity_data(&session, &mut data);
            let indices: Vec<_> = data.values.iter().map(|v| v.0).collect();
            assert_eq!(
                indices,
                if kind == 159 {
                    vec![0, 8, 9]
                } else {
                    vec![0, 9, 10]
                }
            );
        }
    }

    #[test]
    fn dimension_selects_exact_section_count_even_for_tightly_packed_air() {
        use horizon_core::nbt::Tag;
        use packet_ids::{configuration::clientbound as cfg, play::clientbound as cb};
        let s = Session::new(ServerVersion::V1_21_5);
        let mut registry = Writer::new();
        configuration::RegistryData::write(
            &configuration::RegistryData {
                registry: "minecraft:dimension_type".into(),
                entries: [384, 256, 320]
                    .into_iter()
                    .map(|height| configuration::RegistryEntry {
                        id: format!("test:world_{height}"),
                        data: Some(Tag::compound([
                            ("height", Tag::Int(height)),
                            ("min_y", Tag::Int(-64)),
                        ])),
                    })
                    .collect(),
            },
            &mut registry,
        );
        clientbound(&s, State::Configuration, cfg::REGISTRY_DATA, &registry.data).unwrap();
        let column = |n: usize, padding: usize| {
            let mut data = [0, 0, 0, 0, 0, 7].repeat(n);
            data.extend(vec![0xab; padding]);
            let mut w = Writer::new();
            w.bytes(&[0; 9]);
            w.byte_array(&data);
            w.bytes(&[0; 7]);
            w.data
        };
        for (dimension, count) in [(0, 24), (1, 16), (2, 20)] {
            s.chunk_shape
                .lock()
                .unwrap()
                .select(dimension, "test:custom")
                .unwrap();
            for pad in [0, 1, count * 2] {
                let (id, data) = super::super::clientbound(
                    &s,
                    State::Play,
                    cb::LEVEL_CHUNK_WITH_LIGHT,
                    &column(count, pad),
                )
                .unwrap()
                .unwrap();
                let play::Clientbound::LevelChunkWithLight(p) =
                    play::Clientbound::decode(id, &data.unwrap()).unwrap()
                else {
                    panic!()
                };
                let sections = p.chunk.sections(count, 16, 8).unwrap();
                assert_eq!(sections.last().unwrap().biomes.get(63), 7);
            }
            for bad in [column(count - 1, 0), column(count, 2 * count + 1)] {
                assert!(clientbound(&s, State::Play, cb::LEVEL_CHUNK_WITH_LIGHT, &bad).is_err());
            }
            let mut updates = Writer::new();
            updates.varint(2);
            for pad in [0, count] {
                updates.i64(123);
                let mut data = [0, 7].repeat(count);
                data.extend(vec![0xff; pad]);
                updates.byte_array(&data);
            }
            let bytes = clientbound(&s, State::Play, cb::CHUNKS_BIOMES, &updates.data)
                .unwrap()
                .unwrap();
            let mut r = Reader::new(&bytes);
            assert_eq!(r.varint().unwrap(), 2);
            for _ in 0..2 {
                assert_eq!(r.i64().unwrap(), 123);
                assert_eq!(r.byte_array(1024).unwrap(), [0, 7].repeat(count));
            }
            assert_eq!(r.remaining(), 0);
        }
        clientbound(&s, State::Play, cb::START_CONFIGURATION, &[]).unwrap();
        assert!(
            s.chunk_shape
                .lock()
                .unwrap()
                .select(0, "test:custom")
                .is_err()
        );
    }

    #[test]
    fn vanilla_chunk_padding_is_removed_without_losing_sections() {
        let session = Session::new(ServerVersion::V1_21_5);
        session.chunk_shape.lock().unwrap().active = 2;
        let mut sections = Writer::new();
        // Singleton stone/biome 7. Vanilla writes no lengths, but over-allocates two bytes here.
        sections.bytes(&[0x10, 0, 0, 1, 0, 7]);
        sections.i16(2048);
        sections.bytes(&[4, 2, 0, 1]); // local block palette
        for _ in 0..256 {
            sections.i64(0x1010_1010_1010_1010);
        }
        sections.u8(6); // global biome palette, seven longs
        for _ in 0..7 {
            sections.i64(0);
        }
        sections.bytes(&[0, 0, 0, 0, 0]); // VarInt sizes: singleton 1+1, local/global 2+1.
        let tail = sections.data.len() - 1;
        sections.data[tail] = 0x7f; // non-zero allocator tail from a proxy
        let mut w = Writer::new();
        w.i32(2);
        w.i32(-3);
        w.varint(0); // x/z, heightmaps
        w.byte_array(&sections.data);
        for _ in 0..7 {
            w.varint(0);
        } // block entities, four masks, two light arrays
        let (id, body) = super::super::clientbound(
            &session,
            State::Play,
            packet_ids::play::clientbound::LEVEL_CHUNK_WITH_LIGHT,
            &w.data,
        )
        .unwrap()
        .unwrap();
        let play::Clientbound::LevelChunkWithLight(p) =
            play::Clientbound::decode(id, &body.unwrap()).unwrap()
        else {
            panic!("chunk")
        };
        assert_eq!((p.x, p.z), (2, -3));
        let sections = p.chunk.sections(2, 16, 6).unwrap();
        assert_eq!(
            (
                sections[0].states.get(0),
                sections[0].biomes.get(0),
                sections[0].fluids
            ),
            (1, 7, 0)
        );
        assert_eq!(sections[1].states.palette, [0, 1]);
        assert_eq!(
            (
                sections[1].states.get(0),
                sections[1].states.get(1),
                sections[1].biomes.get(63)
            ),
            (0, 1, 0)
        );
    }

    #[test]
    fn command_parser_ids_are_mapped_before_reading_their_properties() {
        // Old component (17) has no properties; time (42) has an i32; resource (45) a registry name.
        let mut w = Writer::new();
        w.varint(3);
        for (name, parser) in [("text", 17), ("duration", 42), ("item", 45)] {
            w.bytes(&[2, 0]);
            w.string(name);
            w.varint(parser);
            if parser == 42 {
                w.i32(20);
            }
            if parser == 45 {
                w.string("minecraft:item");
            }
        }
        w.varint(0);
        let session = Session::new(ServerVersion::V1_21_5);
        let (id, body) = super::super::clientbound(
            &session,
            State::Play,
            packet_ids::play::clientbound::COMMANDS,
            &w.data,
        )
        .unwrap()
        .unwrap();
        let play::Clientbound::Commands(p) = play::Clientbound::decode(id, &body.unwrap()).unwrap()
        else {
            panic!("commands")
        };
        assert_eq!(
            p.nodes
                .iter()
                .map(|n| n.parser.as_ref().unwrap().0)
                .collect::<Vec<_>>(),
            [18, 43, 46]
        );
        assert_eq!(p.nodes[1].parser.as_ref().unwrap().1, 20i32.to_be_bytes());
        assert_eq!(p.nodes[2].name, "item");
    }
}
