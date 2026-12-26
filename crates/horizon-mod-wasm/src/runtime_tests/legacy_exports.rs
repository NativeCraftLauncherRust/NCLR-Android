//! Runtime regression tests for the legacy ABI 1 payload projections on the changed exports.
//!
//! Each test drives the production generated wrapper with a hand-written old-layout guest. The
//! guest's `horizon_layout` is a value other than the current `mod_api::wire::LAYOUT`, so the
//! wrapper takes its `layout_mismatch` (legacy) branch, and its CALLS table advertises the real
//! 87f37a signature hash for the hook, so the load-time compatibility allowlist is really used
//! (`legacy_guest_module` asserts that hash differs from the current one).
//!
//! The guest records the exact bytes the host wrote before answering in the old wire shape:
//! the assertions compare those bytes with the old-format value (`*V1`) the 87f37a SDK's codecs
//! would read, and then check that the host lifted the old-shaped reply back correctly.
//!
//! The 87f37a wire layout fingerprint itself is not recoverable from the frozen surface hash
//! artifacts; the host only compares it for inequality here, so any other value is equivalent
//! for these projections. The hashes below come from the 87f37a `calls` surface
//! (`abi-old87-calls.json` from the local ABI diff artifact).

use super::*;

/// A layout fingerprint deliberately unlike the current `mod_api::wire::LAYOUT` and unlike the
/// ancient 69ab572 profile (whose numeric export ids follow a different mapping).
const SYNTHETIC_OLD_LAYOUT: u64 = 0x07f3_7a00_0000_0001;

// 87f37a signature hashes of the changed exports (abi-old87-calls.json, `signature` fields).
const OLD87_RUN_MOD_COMMAND: u64 = 0x7e99_724f_7299_a609;
const OLD87_ITEM_ATTRIBUTE_MODIFIER: u64 = 0x4f6f_7729_7d65_0c06;
const OLD87_REGISTER_RENDER_PIPELINES: u64 = 0xd3db_28ce_27fc_cf84;
const OLD87_RENDER_FIRST_PERSON_BODY: u64 = 0x6bdd_b9cd_3ff7_20f1;
const OLD87_LIVING_MODEL_POSED: u64 = 0x955a_24ca_9547_8ea8;
const OLD87_PLAY_SOUND: u64 = 0xc9ed_89eb_df98_f435;
const OLD87_PLAY_SOUND_SOURCE: u64 = 0x460c_5336_2db5_b839;
const OLD87_PLAY_STREAMING_SOURCE: u64 = 0x9b3c_baee_591f_9df0;
const OLD87_TOAST_ADD: u64 = 0x6b09_de5d_3fd7_818b;
const OLD87_VALIDATE_TICKETS: u64 = 0xfd3d_ea9a_62d1_ecd5;
const OLD87_BLOCK_ENTITY_SCREEN: u64 = 0xaaed_d8b8_6753_863c;
const OLD87_BLOCK_ENTITY_CAN_PLACE_ITEM: u64 = 0x7f25_3512_c947_4e10;
const OLD87_MENU_SCREEN: u64 = 0x8d13_c5ee_517d_4cd2;
const OLD87_ENTITY_RENDER_LAYER_SUBMIT: u64 = 0x66fe_22d9_c56a_dd71;
const OLD87_ENTITY_RENDERER_SUBMIT: u64 = 0x1eb0_81a3_0afb_0dbe;
const OLD87_COMMAND_ARGUMENT_KIND: u64 = 0x94f5_b308_4c57_307d;

// Guest memory layout for the synthetic guest: the host writes the request to `INPUT_AT`;
// `horizon_in` records its length at `RECORD_AT`; the guest writes its reply at `REPLY_AT`;
// the CALLS table lives at `TABLE_AT` (well above both buffers).
const RECORD_AT: u32 = 512;
const INPUT_AT: u32 = 1024;
const REPLY_AT: u32 = 32768;
const TABLE_AT: u32 = 49152;

/// Hand-written old-layout guest exporting only `key`: it returns `reply` for every hook call
/// other than the CALLS query, whose answer advertises the old signature hash.
fn legacy_guest(key: &str, old_hash: u64, reply: &[u8]) -> Vec<u8> {
    let mut table = Writer::new();
    table.put(&vec![(key.to_owned(), old_hash, true)]);
    let stores = |at: u32, bytes: &[u8]| -> String {
        bytes
            .iter()
            .enumerate()
            .map(|(i, byte)| format!("i32.const {} i32.const {byte} i32.store8 ", at + i as u32))
            .collect()
    };
    let table_stores = stores(TABLE_AT, table.bytes());
    let reply_stores = stores(REPLY_AT, reply);
    let table_answer = (u64::from(TABLE_AT) << 32) | table.bytes().len() as u64;
    let reply_answer = (u64::from(REPLY_AT) << 32) | reply.len() as u64;
    wat::parse_str(format!(
        r#"(module
          (@custom "dylink.0" "\01\04\00\00\00\00")
          (import "env" "memory" (memory 1))
          (func (export "horizon_layout") (result i64) i64.const {layout})
          (func (export "horizon_in") (param i32) (result i32)
            i32.const {RECORD_AT} local.get 0 i32.store
            i32.const {INPUT_AT})
          (func (export "horizon_hook") (param i32) (result i64)
            local.get 0
            i32.const {calls}
            i32.eq
            if (result i64)
              {table_stores}
              i64.const {table_answer}
            else
              {reply_stores}
              i64.const {reply_answer}
            end))"#,
        layout = SYNTHETIC_OLD_LAYOUT as i64,
        calls = mod_api::wire::CALLS as i32,
    ))
    .expect("old-layout test guest is valid wasm text")
}

/// Load `guest` through the production runtime. A guest without `horizon_mod_abi` is ABI 1,
/// which the current game still accepts with a mismatched layout fingerprint.
fn load_legacy_guest(guest: &[u8]) -> WasmMod {
    assert_ne!(SYNTHETIC_OLD_LAYOUT, *mod_api::wire::LAYOUT);
    let modules = WasmMod::instantiate(
        &engine().unwrap(),
        DEFAULT_GROUP_MEMORY_MIB,
        &[Member {
            name: "legacy87",
            module: guest,
        }],
        None,
    )
    .expect("an old-layout guest with an old 87f37a export hash must load");
    assert_eq!(modules.len(), 1);
    let module = modules.into_iter().next().unwrap();
    assert!(
        module.layout_mismatch,
        "the synthetic guest must take the legacy projection branch"
    );
    module
}

fn legacy_guest_module(key: &str, old_hash: u64, reply: &[u8]) -> WasmMod {
    let (_, now, export) = mod_api::call_layouts()
        .into_iter()
        .find(|(other, ..)| *other == key)
        .unwrap_or_else(|| panic!("{key} is not a game call"));
    assert!(export, "{key} must be an export");
    assert_ne!(
        now, old_hash,
        "{key}: the 87f37a hash should differ from the current signature hash"
    );
    load_legacy_guest(&legacy_guest(key, old_hash, reply))
}

/// What the host wrote into the guest's input buffer for the last hook call.
fn recorded_input(module: &WasmMod) -> Vec<u8> {
    let group = module.running.group.lock().unwrap();
    let memory = group.memory.data(&group.store);
    let len = u32::from_le_bytes(
        memory[RECORD_AT as usize..RECORD_AT as usize + 4]
            .try_into()
            .unwrap(),
    ) as usize;
    memory[INPUT_AT as usize..INPUT_AT as usize + len].to_vec()
}

fn assert_legacy_input(module: &WasmMod, expected: &[u8]) {
    let seen = recorded_input(module);
    if seen != expected {
        let at = seen
            .iter()
            .zip(expected.iter())
            .position(|(a, b)| a != b)
            .unwrap_or_else(|| seen.len().min(expected.len()));
        panic!(
            "the old guest was sent {} bytes, expected {}; first difference at {at}:\n  seen:     {seen:?}\n  expected: {expected:?}",
            seen.len(),
            expected.len()
        );
    }
}

/// A successful call leaves no refusal note. `take_refusal` answers the literal "refused" when
/// the thread never recorded one.
fn assert_not_refused() {
    let refusal = take_refusal();
    assert_eq!(refusal, "refused", "the host refused the legacy call: {refusal}");
}

struct LegacyLoop;
impl mod_api::LoopContext for LegacyLoop {
    fn mod_recipe_property_contains(&self, _: &str, _: mod_api::ItemKey) -> bool {
        false
    }
    fn side(&self) -> mod_api::LoopSide {
        mod_api::LoopSide::Client
    }
    fn registry(&self, _: &str) -> Option<std::sync::Arc<[String]>> {
        None
    }
    fn setting(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn mods(&self) -> mod_api::LoadedMods {
        unreachable!("the legacy listener tests do not read the loaded-mod list")
    }
}

/// A current render state that carries the field 2da1c007 added (`item`): the old wire shape
/// must drop it.
fn render_state_with_item() -> mod_api::EntityRenderState {
    mod_api::__private::built::EntityRenderState {
        id: 41,
        partial: 0.25,
        age: 12.5,
        yaw: 30.0,
        pitch: -10.0,
        living: None,
        item: Some(
            mod_api::__private::built::ItemRenderState {
                stack: None,
                bob_offset: 0.5,
                despawn_in: Some(12.0),
            }
            .into(),
        ),
        values: Default::default(),
    }
    .into()
}

// ---------------------------------------------------------------------------------------------
// Hooks implemented by WasmMod itself.
// ---------------------------------------------------------------------------------------------

/// 2da1c007 added `ToastKind::Mod`; old guests know only `Other`. The old guest must see
/// `Other` in the request, and its old-shaped reply must be decoded and applied.
#[test]
fn legacy_toast_add_maps_mod_kind_to_other_and_applies_the_old_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let host = mod_api::testing::FakeHost::new();
        let title = mod_api::Text::literal("title");
        let description = Some(mod_api::Text::literal("description"));
        let mut event_title = title.clone();
        let mut event_description = description.clone();
        let mut event = mod_api::ToastAddEvent {
            kind: mod_api::ToastKind::Mod,
            title: &mut event_title,
            description: &mut event_description,
            cancelled: false,
        };
        let mut expected = Writer::new();
        expected.put(&mod_api::ToastKind::Other);
        expected.put(&title);
        expected.put(&description);
        expected.put(&false);

        let reply_title = mod_api::Text::literal("changed title");
        let mut reply = Writer::new();
        reply.put(&mod_api::Flow::Continue);
        reply.put(&mod_api::ToastKind::Other);
        reply.put(&true);
        reply.put(&reply_title);
        reply.put(&None::<mod_api::Text>);

        let module = legacy_guest_module("Hooks::toast_add", OLD87_TOAST_ADD, reply.bytes());
        let flow = module.toast_add(&host, &mut event);
        assert_eq!(flow, mod_api::Flow::Continue);
        assert_eq!(event.kind, mod_api::ToastKind::Other);
        assert!(event.cancelled);
        assert_eq!(*event.title, reply_title);
        assert_eq!(*event.description, None);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 added `SoundPlay::effects`; the old request is the 9-field `SoundPlayV1` and the
/// reply's `Option<SoundPlayV1>` must lift back into `Option<SoundPlay>`.
#[test]
fn legacy_play_sound_uses_v1_request_and_lifts_the_v1_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loop_context = LegacyLoop;
        let effects = mod_api::SoundEffects {
            gain: 0.5,
            ..mod_api::SoundEffects::NONE
        };
        let original = mod_api::SoundPlay::ui("example:original")
            .with_volume(0.75)
            .with_effects(effects);
        let mut sound = Some(mod_api::SoundPlay::ui("example:edited").with_pitch(1.25));
        let mut expected = Writer::new();
        expected.put(&41u64);
        expected.put(&true);
        expected.put(&mod_api::SoundPlayV1::from(original.clone()));
        expected.put(
            &sound
                .as_ref()
                .map(|edited| mod_api::SoundPlayV1::from(edited.clone())),
        );
        let mut event = mod_api::PlaySoundEvent {
            instance: 41,
            starting: true,
            original: &original,
            sound: &mut sound,
        };

        let reply_sound = mod_api::SoundPlay::ui("example:reply").with_volume(0.3);
        let mut reply = Writer::new();
        reply.put(&());
        reply.put(&777u64);
        reply.put(&false);
        reply.put(&Some(mod_api::SoundPlayV1::from(reply_sound.clone())));

        let module = legacy_guest_module("Hooks::play_sound", OLD87_PLAY_SOUND, reply.bytes());
        module.play_sound(&loop_context, &mut event);
        assert_eq!(event.instance, 777);
        assert!(!event.starting);
        let expected_sound: mod_api::SoundPlay =
            mod_api::SoundPlayV1::from(reply_sound).into();
        assert_eq!(sound, Some(expected_sound));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

#[test]
fn legacy_play_sound_source_sends_the_v1_sound_shape() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loop_context = LegacyLoop;
        let sound = mod_api::SoundPlay::ui("example:source").with_volume(0.5);
        let channel: mod_api::ChannelRef = mod_api::__private::built::ChannelRef { id: 99 }.into();
        let mut event = mod_api::PlaySoundSourceEvent {
            sound: &sound,
            channel: &channel,
        };
        let mut expected = Writer::new();
        expected.put(&mod_api::SoundPlayV1::from(sound.clone()));
        expected.put(&channel);
        let mut reply = Writer::new();
        reply.put(&());

        let module = legacy_guest_module(
            "Hooks::play_sound_source",
            OLD87_PLAY_SOUND_SOURCE,
            reply.bytes(),
        );
        module.play_sound_source(&loop_context, &mut event);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

#[test]
fn legacy_play_streaming_source_sends_the_v1_sound_shape() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loop_context = LegacyLoop;
        let sound = mod_api::SoundPlay::ui("example:stream").looping(20);
        let channel: mod_api::ChannelRef = mod_api::__private::built::ChannelRef { id: 101 }.into();
        let mut event = mod_api::PlayStreamingSourceEvent {
            sound: &sound,
            channel: &channel,
        };
        let mut expected = Writer::new();
        expected.put(&mod_api::SoundPlayV1::from(sound.clone()));
        expected.put(&channel);
        let mut reply = Writer::new();
        reply.put(&());

        let module = legacy_guest_module(
            "Hooks::play_streaming_source",
            OLD87_PLAY_STREAMING_SOURCE,
            reply.bytes(),
        );
        module.play_streaming_source(&loop_context, &mut event);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 gave `NamedSlotGroup` a wire shape carrying optional `slots`. The old guest gets
/// the plain name string, and the old reply lifts back (named groups arrive with `slots: None`).
#[test]
fn legacy_item_attribute_modifier_uses_the_v1_modifier_chain() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let attribute = mod_api::Identifier::parse("minecraft:luck").unwrap();
        let group = mod_api::NamedSlotGroup::new(
            "curios:ring",
            Some([mod_api::EquipmentSlot::MainHand].into_iter().collect()),
        )
        .unwrap();
        let modifier = mod_api::AttributeModifier::new(
            mod_api::Identifier::parse("example:charm").unwrap(),
            1.5,
            mod_api::AttributeOperation::AddValue,
        );
        let item = mod_api::__private::parts_installation::item_key(0);
        let stack = mod_api::ItemStack::new(item, 3).unwrap();
        let mut modifiers = mod_api::ItemAttributeModifiers::default();
        assert!(modifiers.add_named(attribute.clone(), modifier.clone(), group));
        assert!(modifiers.add(
            attribute.clone(),
            mod_api::AttributeModifier::new(
                mod_api::Identifier::parse("example:plain").unwrap(),
                2.0,
                mod_api::AttributeOperation::AddMultipliedBase,
            ),
            mod_api::EquipmentSlotGroup::Hand,
        ));
        let before = modifiers.clone();

        // The old NamedSlotGroup wire shape carries only the name: a slotted group cannot cross
        // it, so the old reply names a group with no slot coverage.
        let reply_group = mod_api::NamedSlotGroup::new("curios:reply", None).unwrap();
        let reply_modifier = mod_api::AttributeModifier::new(
            mod_api::Identifier::parse("example:reply").unwrap(),
            0.5,
            mod_api::AttributeOperation::AddValue,
        );
        let mut reply_modifiers = mod_api::ItemAttributeModifiers::default();
        assert!(reply_modifiers.add_named(attribute, reply_modifier, reply_group));

        let mut expected = Writer::new();
        expected.put(&stack);
        expected.put(&mod_api::ItemAttributeModifiersV1::from(&before));
        let mut reply = Writer::new();
        reply.put(&());
        reply.put(&mod_api::ItemAttributeModifiersV1::from(&reply_modifiers));

        let module = legacy_guest_module(
            "Hooks::item_attribute_modifier",
            OLD87_ITEM_ATTRIBUTE_MODIFIER,
            reply.bytes(),
        );
        let mut event = mod_api::ItemAttributeModifierEvent {
            stack: &stack,
            modifiers: &mut modifiers,
        };
        module.item_attribute_modifier(&mut event);
        assert_eq!(modifiers, reply_modifiers);
        // The old reply's named group has no slots; it lifts to the all-slots default.
        assert!(modifiers
            .iter()
            .any(|entry| entry.named_slot.as_ref().is_some_and(|slot| slot.name == "curios:reply" && slot.slots.is_none())));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

struct LegacyValidation;
impl mod_api::TicketValidation for LegacyValidation {
    fn block_tickets(&self) -> Vec<([i32; 3], mod_api::TicketSet)> {
        Vec::new()
    }
    fn entity_tickets(&self) -> Vec<(u128, mod_api::TicketSet)> {
        Vec::new()
    }
    fn remove_block_tickets(&mut self, _: [i32; 3]) -> usize {
        0
    }
    fn remove_entity_tickets(&mut self, _: u128) -> usize {
        0
    }
    fn remove_block_ticket(&mut self, _: [i32; 3], _: [i32; 2], _: bool) -> bool {
        false
    }
    fn remove_entity_ticket(&mut self, _: u128, _: [i32; 2], _: bool) -> bool {
        false
    }
}

/// 2da1c007 gave `TicketController` a registered-id string. The old guest sends and receives
/// only the u32 slot; the host resolves the returned slot back through the controller table.
#[test]
fn legacy_validate_tickets_uses_the_u32_slot_for_request_and_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let controllers = vec![
            mod_api::__private::parts_installation::ControllerInfoInput {
                id: "example:first".into(),
                mod_id: "legacy",
                validates: true,
            },
            mod_api::__private::parts_installation::ControllerInfoInput {
                id: "example:second".into(),
                mod_id: "legacy",
                validates: false,
            },
        ];
        mod_api::testing::with_controller_tables(controllers, Vec::new(), || {
            let first = mod_api::TicketController::from_slot(0).unwrap();
            let second = mod_api::TicketController::from_slot(1).unwrap();
            let mut server = mod_api::testing::FakeHost::new();
            let mut validation = LegacyValidation;
            let mut event = mod_api::ValidateTicketsEvent {
                dimension: "example:quarry",
                controller: first,
                validation: &mut validation,
            };
            let mut expected = Writer::new();
            expected.put("example:quarry");
            expected.put(&0u32);
            let mut reply = Writer::new();
            reply.put(&());
            reply.put(&1u32);

            let module = legacy_guest_module(
                "Hooks::validate_tickets",
                OLD87_VALIDATE_TICKETS,
                reply.bytes(),
            );
            module.validate_tickets(&mut server, &mut event);
            assert_eq!(event.controller, second);
            assert_eq!(event.controller.slot(), 1);
            assert_eq!(event.controller.id(), "example:second");
            assert_legacy_input(&module, expected.bytes());
            assert_not_refused();
        });
    });
}

/// `CommandArgumentValue::Long` was inserted in the middle of the enum, so old guests must get
/// the old value encoding (`CommandInvocationV1`) while the reply (`Flow` + cancelled) is the
/// same shape as today.
#[test]
fn legacy_run_mod_command_uses_the_v1_invocation_and_applies_the_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let source = mod_api::CommandSource::Console {
            permission: mod_api::PermissionLevel::All,
        };
        let command = mod_api::CommandInvocation::new(
            vec!["example".to_owned(), "legacy".to_owned()],
            vec![mod_api::CommandArgument::new(
                "level".to_owned(),
                mod_api::CommandArgumentValue::Long(41),
            )],
            mod_api::DimensionKey::OVERWORLD,
            [1.0, 2.0, 3.0],
        )
        .with_rotation([15.0, 30.0]);
        let mut event = mod_api::RunModCommandEvent {
            source: &source,
            command: &command,
            cancelled: false,
        };
        let mut expected = Writer::new();
        expected.put(&source);
        expected.put(&mod_api::CommandInvocationV1::from(command.clone()));
        expected.put(&false);
        let mut reply = Writer::new();
        reply.put(&mod_api::Flow::Cancel);
        reply.put(&true);

        let module =
            legacy_guest_module("Hooks::run_mod_command", OLD87_RUN_MOD_COMMAND, reply.bytes());
        let mut server = mod_api::testing::FakeHost::new();
        let flow = module.run_mod_command(&mut server, &mut event);
        assert_eq!(flow, mod_api::Flow::Cancel);
        assert!(event.cancelled);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 added `RenderPipeline::{vertex, defines}`. The old guest gets `RenderPipelineV1`
/// entries and its old-shaped reply must lift back with those new fields empty.
#[test]
fn legacy_register_render_pipelines_uses_v1_entries_for_request_and_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        use mod_api::__private::game::RegistrationContextNew as _;
        let context = mod_api::RegistrationContext::new();
        let id = mod_api::Identifier::parse("example:legacy_glow").unwrap();
        let fragment = mod_api::Identifier::parse("example:legacy_fragment").unwrap();
        let vertex = mod_api::Identifier::parse("example:legacy_vertex").unwrap();
        let pipeline = mod_api::RenderPipeline::new(
            id,
            fragment,
            mod_api::PipelineBlend::Additive,
            mod_api::WorldDepth::ThroughWalls,
        )
        .vertex_shader(vertex)
        .define("LEGACY_DEFINE");
        assert!(pipeline.vertex.is_some() && !pipeline.defines.is_empty());

        let reply_id = mod_api::Identifier::parse("example:reply_pipeline").unwrap();
        let reply_fragment = mod_api::Identifier::parse("example:reply_fragment").unwrap();
        let reply_pipeline = mod_api::RenderPipeline::new(
            reply_id,
            reply_fragment,
            mod_api::PipelineBlend::Translucent,
            mod_api::WorldDepth::Tested,
        );
        let old_reply = vec![mod_api::RenderPipelineV1::from(&reply_pipeline)];

        let mut pipelines = vec![pipeline.clone()];
        let mut expected = Writer::new();
        expected.put(&context);
        expected.put(&vec![mod_api::RenderPipelineV1::from(&pipeline)]);
        let mut reply = Writer::new();
        reply.put(&());
        reply.put(&old_reply);

        let module = legacy_guest_module(
            "Hooks::register_render_pipelines",
            OLD87_REGISTER_RENDER_PIPELINES,
            reply.bytes(),
        );
        let mut event = mod_api::RegisterRenderPipelinesEvent {
            pipelines: &mut pipelines,
        };
        module.register_render_pipelines(&context, &mut event);
        assert_eq!(
            pipelines,
            vec![mod_api::RenderPipeline::from(
                mod_api::RenderPipelineV1::from(&reply_pipeline)
            )]
        );
        assert!(pipelines[0].vertex.is_none() && pipelines[0].defines.is_empty());
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 added `EntityRenderState::item`; old guests get `EntityRenderStateV1` here while
/// the `FrameModelPoseEdit` reply keeps its current shape and is applied to the event.
#[test]
fn legacy_living_model_posed_sends_v1_state_and_applies_the_pose_edit() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loop_context = LegacyLoop;
        let state = render_state_with_item();
        let initial = mod_api::PartPose::offset(1.0, 2.0, 3.0);
        let current = mod_api::PartPose::offset(4.0, 5.0, 6.0);
        let mut model =
            mod_api::FrameModelPoseEdit::new(vec![("head".to_owned(), current, initial)]);
        let model_before = model.clone();

        let mut expected = Writer::new();
        expected.put(&mod_api::EntityRenderStateV1::from(&state));
        expected.put("minecraft:head");
        expected.put(&model_before);

        let reply_pose = mod_api::PartPose::offset(9.0, 8.0, 7.0);
        let reply_model =
            mod_api::FrameModelPoseEdit::new(vec![("head".to_owned(), reply_pose, initial)]);
        let mut reply = Writer::new();
        reply.put(&());
        reply.put(&reply_model);

        let module = legacy_guest_module(
            "Hooks::living_model_posed",
            OLD87_LIVING_MODEL_POSED,
            reply.bytes(),
        );
        let mut event = mod_api::LivingModelPosedEvent {
            entity: &state,
            layer: "minecraft:head",
            model: &mut model,
        };
        module.living_model_posed(&loop_context, &mut event);
        assert_eq!(model, reply_model);
        assert_eq!(model.pose_by_name("head"), Some(reply_pose));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 added `EntityRenderState::item`; old guests get `EntityRenderStateV1` and the
/// reply's `FirstPersonBody` + `riding` must be applied.
#[test]
fn legacy_render_first_person_body_sends_v1_state_and_applies_the_body() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let host = mod_api::testing::FakeHost::new();
        let state = render_state_with_item();
        let mut body = mod_api::FirstPersonBody::default();
        body.show = true;
        body.offset = [0.5, 0.25, -0.5];
        let body_before = body.clone();
        let mut expected = Writer::new();
        expected.put(&mod_api::EntityRenderStateV1::from(&state));
        expected.put(&false);
        expected.put(&body_before);

        let mut reply_body = mod_api::FirstPersonBody::default();
        reply_body.show = true;
        reply_body.offset = [1.0, 2.0, 3.0];
        let mut reply = Writer::new();
        reply.put(&());
        reply.put(&true);
        reply.put(&reply_body);

        let module = legacy_guest_module(
            "Hooks::render_first_person_body",
            OLD87_RENDER_FIRST_PERSON_BODY,
            reply.bytes(),
        );
        let mut event = mod_api::RenderFirstPersonBodyEvent {
            player: &state,
            riding: false,
            body: &mut body,
        };
        module.render_first_person_body(&host, &mut event);
        assert!(event.riding);
        assert_eq!(body, reply_body);
        assert!(body.show);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

// ---------------------------------------------------------------------------------------------
// Hooks implemented by WasmHandler (a part instance created by the guest).
// ---------------------------------------------------------------------------------------------

/// One registered block with a default state, so that a real `BlockState` value can cross the
/// boundary (its transport validates the block-key slot).
fn test_block_state() -> mod_api::BlockState {
    let _ = mod_api::__private::resolve_block_keys(["minecraft:stone"], |_| {
        Ok(horizon_mod_runtime::block_definitions::BlockDefinition::new(
            &[&std::collections::BTreeMap::new()],
            0,
        )
        .unwrap())
    });
    let block = mod_api::__private::block_key("minecraft:stone").unwrap();
    mod_api::BlockStateRecord::new(block, 0).into()
}

struct LegacyDraw;
impl mod_api::BlockEntityDrawContext for LegacyDraw {}

/// 2da1c007 added `CanPlaceItemEvent::state` and changed the reply's position from `[i32; 3]`
/// to `BlockPos` (same three numbers). The old guest must see the four old fields and its old
/// reply must lift to BlockPos while keeping the current state.
#[test]
fn legacy_can_place_item_sends_the_old_event_and_lifts_the_old_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::BlockEntityPart as _;
        let state = test_block_state();
        let entity =
            mod_api::ModBlockEntity::new("example:machine".to_owned(), Default::default());
        let item = mod_api::__private::parts_installation::item_key(0);
        let stack = mod_api::ItemStack::new(item, 5).unwrap();
        let pos = mod_api::BlockPos::new(3, 4, 5);
        let mut event = mod_api::CanPlaceItemEvent {
            pos,
            state,
            entity: &entity,
            slot: 2,
            stack: &stack,
        };
        // No `state` field between the position and the entity, unlike the current event.
        let mut expected = Writer::new();
        expected.put(&Id(1));
        expected.put(&pos);
        expected.put(&entity);
        expected.put(&2u32);
        expected.put(&stack);

        let mut reply = Writer::new();
        reply.put(&Some(true));
        reply.put(&[11i32, -22, 33]);
        reply.put(&7u32);
        let module = legacy_guest_module(
            "BlockEntityPart::can_place_item",
            OLD87_BLOCK_ENTITY_CAN_PLACE_ITEM,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let answer = handler.can_place_item(&mut event);
        assert_eq!(answer, Some(true));
        assert_eq!(event.pos, mod_api::BlockPos::new(11, -22, 33));
        assert_eq!(event.slot, 7);
        assert_eq!(event.state, state);
        assert_eq!(event.stack, &stack);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

fn test_screen_reply(width: f32) -> mod_api::ScreenV1 {
    mod_api::ScreenV1 {
        width,
        height: 190.0,
        slots: vec![
            Some(mod_api::ScreenSlot {
                position: [8.0, 9.0],
                no_item_icon: Some("example:icon".to_owned()),
            }),
            None,
        ],
        inventory_y: 84.0,
        inventory_x: 8.0,
        own_labels: true,
        own_background: false,
        recipe_book: None,
        recipe_book_toggle: Some([4.0, 5.0]),
    }
}

/// 2da1c007 added the armor/off-hand geometry to `Screen`. The old `Option<ScreenV1>` reply
/// must decode through the layout-mismatch branch (the new fields take their defaults).
#[test]
fn legacy_block_entity_screen_lifts_the_old_screen_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::BlockEntityPart as _;
        let host = mod_api::testing::FakeHost::new();
        let mut event = mod_api::ScreenEvent {
            block: "example:machine",
        };
        let reply_screen = test_screen_reply(210.0);
        let mut reply = Writer::new();
        reply.put(&Some(reply_screen.clone()));

        let module = legacy_guest_module(
            "BlockEntityPart::screen",
            OLD87_BLOCK_ENTITY_SCREEN,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let mut expected = Writer::new();
        expected.put(&Id(1));
        expected.put("example:machine");
        let answer = handler.screen(&host, &mut event);
        assert_eq!(answer, Some(mod_api::Screen::from(reply_screen)));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// `MenuPart::menu_screen` also returns `Option<Screen>`; old guests return `Option<ScreenV1>`.
#[test]
fn legacy_menu_screen_lifts_the_old_screen_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::MenuPart as _;
        let host = mod_api::testing::FakeHost::new();
        let mut event = mod_api::MenuScreenEvent {
            menu: "example:menu",
        };
        let reply_screen = test_screen_reply(230.0);
        let mut reply = Writer::new();
        reply.put(&Some(reply_screen.clone()));

        let module = legacy_guest_module(
            "MenuPart::menu_screen",
            OLD87_MENU_SCREEN,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let mut expected = Writer::new();
        expected.put(&Id(1));
        expected.put("example:menu");
        let answer = handler.menu_screen(&host, &mut event);
        assert_eq!(answer, Some(mod_api::Screen::from(reply_screen)));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// 2da1c007 added `EntityRenderState::item`. The old guest gets `EntityRenderStateV1` plus the
/// optional posed parts in `EntityRenderLayer::submit`, and its `Result` reply is returned.
#[test]
fn legacy_entity_render_layer_submit_sends_the_v1_state() {
    crate::test_stack::on_guest_stack(|| {
        let state = render_state_with_item();
        let still = [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let parts = mod_api::PosedParts::new(|_| Some((still, true))).unwrap();
        let mut draw = LegacyDraw;
        let mut reply = Writer::new();
        reply.put(&Ok::<(), String>(()));
        let module = legacy_guest_module(
            "EntityRenderLayer::submit",
            OLD87_ENTITY_RENDER_LAYER_SUBMIT,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let mut expected = Writer::new();
        expected.put(&Id(1));
        expected.put(&mod_api::EntityRenderStateV1::from(&state));
        expected.put_opt(Some(&parts));
        let answer =
            mod_api::EntityRenderLayer::submit(&handler, &state, Some(&parts), &mut draw);
        assert_eq!(answer, Ok(()));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// The same `EntityRenderStateV1` request shape for the plain entity renderer callback.
#[test]
fn legacy_entity_renderer_submit_sends_the_v1_state() {
    crate::test_stack::on_guest_stack(|| {
        let state = render_state_with_item();
        let mut draw = LegacyDraw;
        let mut reply = Writer::new();
        reply.put(&Ok::<(), String>(()));
        let module = legacy_guest_module(
            "EntityRenderer::submit",
            OLD87_ENTITY_RENDERER_SUBMIT,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let mut expected = Writer::new();
        expected.put(&Id(1));
        expected.put(&mod_api::EntityRenderStateV1::from(&state));
        let answer = mod_api::EntityRenderer::submit(&handler, &state, &mut draw);
        assert_eq!(answer, Ok(()));
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

/// The sixteenth changed export: `CommandArgumentType::kind` was allowlist-safe because
/// 2da1c007 only appended `CommandArgumentKind` variants (87f37a's enum has
/// Word/Greedy/Quotable/Id; Integer/Long came with the newer API). Here a synthetic old guest
/// replies with `Word`, an actual 87f37a variant, which still decodes unchanged; the handler
/// only receives the handler id. The real v0.2.0 listener's Word reply is covered by
/// `real_87f37a_listener_v020_registered_parts_and_argument_kind_roundtrip`.
#[test]
fn legacy_command_argument_kind_reply_decodes_an_old_variant() {
    crate::test_stack::on_guest_stack(|| {
        let old = mod_api::CommandArgumentKind::Word;
        let mut reply = Writer::new();
        reply.put(&old);
        let module = legacy_guest_module(
            "CommandArgumentType::kind",
            OLD87_COMMAND_ARGUMENT_KIND,
            reply.bytes(),
        );
        let handler = WasmHandler::new(&module, Id(1));
        let mut expected = Writer::new();
        expected.put(&Id(1));
        let answer = mod_api::CommandArgumentType::kind(&handler);
        assert_eq!(answer, old);
        assert_legacy_input(&module, expected.bytes());
        assert_not_refused();
    });
}

// ---------------------------------------------------------------------------------------------
// The real 87f37a-built listener package (`fixtures/compat/nclr_legacy_listener-*.hmod` in
// NCLR-work). It was compiled against the 87f37a `horizon-mod-api`; its toast_add and play_sound
// handlers decode the old payload shapes and write marker strings derived from what they read.
// ---------------------------------------------------------------------------------------------

/// Find a file in the NCLR repository that owns this checkout. `CARGO_MANIFEST_DIR` is
/// `<repo>/.local/merge-2da/crates/horizon-mod-wasm` in the engine scratch tree and
/// `<repo>/horizon/crates/horizon-mod-wasm` in a prepared tree, so walk up for the repository
/// fixtures. `prepare-horizon.sh`'s default puts the engine in `<repo>/../horizon`; the sibling
/// lookup covers that layout. `NCLR_WORK_ROOT` can name the NCLR-work checkout explicitly.
fn nclr_repo_file(relative: &str) -> std::path::PathBuf {
    if let Some(root) = std::env::var_os("NCLR_WORK_ROOT") {
        let candidate = std::path::PathBuf::from(root).join(relative);
        if candidate.is_file() {
            return candidate;
        }
    }
    let start = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for ancestor in start.ancestors() {
        let candidate = ancestor.join(relative);
        if candidate.is_file() {
            return candidate;
        }
    }
    for ancestor in start.ancestors() {
        let Ok(entries) = std::fs::read_dir(ancestor) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path().join(relative);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    panic!(
        "cannot find the NCLR repository file {relative}; set NCLR_WORK_ROOT to the \
         NCLR-work checkout (the real 87f37a listener fixture lives there)"
    );
}

/// Load the 87f37a-built listener through the production package loader with the repository's
/// wasm std, check its subscriptions, and run its initialization as the game does.
fn real_87f37a_listener_fixture(filename: &str) -> crate::Loaded {
    let hmod = nclr_repo_file(&format!("fixtures/compat/{filename}"));
    let std_path = nclr_repo_file("ios/wasm-std/horizon-wasm-std-1.99.1.wasm");
    let std = std::fs::read(&std_path).expect("read the repository wasm std");
    let package = horizon_mod_package::manifest::Package::read(&hmod)
        .unwrap_or_else(|error| panic!("{}: {error}", hmod.display()));
    let module = package
        .wasm(&hmod)
        .unwrap_or_else(|error| panic!("{}: {error}", hmod.display()));
    let manifest = package.manifest;
    let info = mod_api::PackageInfo::new(
        manifest.id.clone(),
        manifest.version.clone(),
        mod_api::PackageKind::Code,
        mod_api::Side::Both,
        vec![manifest.id.clone()],
        Vec::new(),
    );
    let loaded = crate::load(&std, vec![crate::WasmPackage { manifest, module }]);
    assert!(
        loaded.refused.is_empty(),
        "the real 87f37a listener must load: {:?}",
        loaded.refused
    );
    assert_eq!(loaded.mods.len(), 1);
    assert_eq!(loaded.manifests[0].id, "nclr_legacy_listener");
    assert!(loaded.stopped_modules().is_empty());
    loaded
        .initialize(std::slice::from_ref(&info))
        .unwrap_or_else(|errors| panic!("initializing the real 87f37a listener: {errors:?}"));
    assert!(
        loaded.stopped_modules().is_empty(),
        "initialization stopped the listener"
    );
    loaded
}

/// The v0.1.0 fixture covers toast_add and play_sound only.
fn real_87f37a_listener() -> crate::Loaded {
    real_87f37a_listener_fixture("nclr_legacy_listener-0.1.0-87f37a.hmod")
}

/// The v0.2.0 fixture implements all 16 changed exports (and registration of its parts).
fn real_87f37a_listener_v020() -> crate::Loaded {
    real_87f37a_listener_fixture("nclr_legacy_listener-0.2.0-87f37a.hmod")
}

/// The real 87f37a `toast_add` listener: the current `ToastKind::Mod` reaches the old guest as
/// `Other`, and its old-shape reply (Flow::Cancel, rewritten title/description) is decoded and
/// written back by the generated host wrapper.
#[test]
fn real_87f37a_listener_toast_add_decodes_old_payload_and_applies_reply() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loaded = real_87f37a_listener();
        let host = mod_api::testing::FakeHost::new();
        let mut title = mod_api::Text::literal("NCLR87 input title");
        let mut description = Some(mod_api::Text::literal("NCLR87 input description"));
        let mut event = mod_api::ToastAddEvent {
            kind: mod_api::ToastKind::Mod,
            title: &mut title,
            description: &mut description,
            cancelled: false,
        };
        let flow = loaded.modules[0].toast_add(&host, &mut event);
        assert_eq!(flow, mod_api::Flow::Cancel, "the old listener returned Flow::Cancel");
        assert_eq!(
            event.kind,
            mod_api::ToastKind::Other,
            "the old listener saw the projected old ToastKind (its marker says kind=Other)\n\
             title after reply: {:?}",
            event.title.plain()
        );
        assert!(
            !event.cancelled,
            "the old listener returns Flow::Cancel without setting the cancelled field"
        );
        assert_eq!(
            *event.title,
            mod_api::Text::literal(
                "NCLR87-TOAST[kind=Other;title=NCLR87 input title;description=NCLR87 input description]"
            ),
            "the old guest's reply title must carry the fields it decoded from the old request"
        );
        assert_eq!(
            *event.description,
            Some(mod_api::Text::literal("NCLR87-TOAST-ACK"))
        );
        assert_not_refused();

        // The old guest was loaded through the production subscription path; the engine-level
        // dispatch over `loaded.mods` must therefore reach it too, and Flow::Cancel must cancel.
        assert!(loaded.modules[0]
            .subscribed
            .iter()
            .flatten()
            .any(|hook| matches!(hook, mod_api::HookId::ToastAdd)));
        let mods: mod_api::Mods = loaded.mods.into();
        let mut dispatch_title = mod_api::Text::literal("NCLR87 dispatch title");
        let mut dispatch_description = Some(mod_api::Text::literal("NCLR87 dispatch description"));
        let mut cancel = false;
        mod_api::testing::with_mods(mods, || {
            let host = mod_api::testing::FakeHost::new();
            mod_api::dispatch_toast_add(
                &host,
                mod_api::ToastKind::Mod,
                &mut dispatch_title,
                &mut dispatch_description,
                &mut cancel,
            );
        });
        assert!(cancel, "the old listener's Flow::Cancel must cancel the toast");
        assert_eq!(
            dispatch_title,
            mod_api::Text::literal(
                "NCLR87-TOAST[kind=Other;title=NCLR87 dispatch title;description=NCLR87 dispatch description]"
            )
        );
        assert_eq!(
            dispatch_description,
            Some(mod_api::Text::literal("NCLR87-TOAST-ACK"))
        );
    });
}

/// The real 87f37a `play_sound` listener decodes the nine-field request and echoes distinctive
/// transformations of it back in the old `SoundPlayV1` reply. The host lifts the reply into the
/// current `SoundPlay`, whose new `effects` field is the default `SoundEffects::NONE` (the old
/// guest never saw the non-default effects of the request).
#[test]
fn real_87f37a_listener_play_sound_echoes_old_fields_and_lifts_default_effects() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loaded = real_87f37a_listener();
        let loop_context = LegacyLoop;
        let effects = mod_api::SoundEffects {
            gain: 0.5,
            lowpass: 4_000.0,
            ..mod_api::SoundEffects::NONE
        };
        let original = mod_api::SoundPlay::at(
            "nclr87:probe/echo",
            mod_api::SoundSource::Blocks,
            [10.0, 20.0, 30.0],
        )
        .with_volume(0.75)
        .with_pitch(1.25)
        .looping(7)
        .with_effects(effects);
        assert_ne!(effects, mod_api::SoundEffects::NONE);
        let mut sound = Some(original.clone());
        let mut event = mod_api::PlaySoundEvent {
            instance: 4242,
            starting: true,
            original: &original,
            sound: &mut sound,
        };
        loaded.modules[0].play_sound(&loop_context, &mut event);

        let mut expected = original.clone();
        expected.identifier = format!("nclr87:echo/{}", original.identifier);
        // The listener swaps volume and pitch, shifts the position, flips looping and relative
        // and delays the loop by 11 ticks: each reply field is derived from old request fields.
        expected.volume = original.pitch;
        expected.pitch = original.volume;
        expected.position = [
            original.position[0] + 1.0,
            original.position[1] + 2.0,
            original.position[2] + 3.0,
        ];
        expected.looping = !original.looping;
        expected.delay = original.delay + 11;
        expected.relative = !original.relative;
        expected.effects = mod_api::SoundEffects::NONE;

        assert_eq!(event.instance, 4242);
        assert!(event.starting);
        assert_eq!(
            event.sound.as_ref(),
            Some(&expected),
            "the old listener's echoed SoundPlayV1 reply must lift into SoundPlay"
        );
        assert_eq!(
            event.sound.as_ref().unwrap().effects,
            mod_api::SoundEffects::NONE,
            "the added effects field takes its default after the old reply is lifted"
        );
        assert_not_refused();

        // The loaded mod subscribed to PlaySound through its old SDK answer; the engine-level
        // dispatch over `loaded.mods` must reach the same listener and lift its reply again.
        assert!(loaded.modules[0]
            .subscribed
            .iter()
            .flatten()
            .any(|hook| matches!(hook, mod_api::HookId::PlaySound)));
        let mods: mod_api::Mods = loaded.mods.into();
        let mut dispatch_sound = Some(original.clone());
        mod_api::testing::with_mods(mods, || {
            mod_api::dispatch_play_sound(
                &loop_context,
                7777,
                false,
                &original,
                &mut dispatch_sound,
            );
        });
        assert_eq!(
            dispatch_sound,
            Some(expected),
            "dispatch_play_sound must deliver the old reply through the same projection"
        );
    });
}

/// The real 87f37a `play_sound` listener answers `sound = None` for `nclr87:probe/cancel`;
/// the host must report that as `None` (and not as a refused call).
#[test]
fn real_87f37a_listener_play_sound_cancel_reply_lifts_to_none() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let loaded = real_87f37a_listener();
        let loop_context = LegacyLoop;
        let original = mod_api::SoundPlay::ui("nclr87:probe/cancel");
        let mut sound = Some(original.clone());
        let mut event = mod_api::PlaySoundEvent {
            instance: 17,
            starting: false,
            original: &original,
            sound: &mut sound,
        };
        loaded.modules[0].play_sound(&loop_context, &mut event);
        assert_eq!(
            *event.sound,
            None,
            "the old listener's None reply must be applied"
        );
        assert_eq!(event.instance, 17);
        assert!(!event.starting);
        assert_not_refused();
    });
}

// ---------------------------------------------------------------------------------------------
// Import-side held render hooks. An old guest calling `held-EntityRenderLayer::submit` or
// `held-EntityRenderer::submit` sends the pre-2da1c007 seven-field EntityRenderState. The
// generated `serve` arm must decode EntityRenderStateV1 for a layout-mismatch caller and hand the
// native handler the current EntityRenderState with `item: None`; a current-layout caller keeps
// the full state (`item: Some` survives).
// ---------------------------------------------------------------------------------------------

/// A tiny current-layout guest: it only needs to answer CALLS so that WasmMod::instantiate
/// yields a module with `layout_mismatch == false` to point the import-serving Cx at.
fn current_layout_guest() -> Vec<u8> {
    let mut table = Writer::new();
    table.put(&Vec::<(String, u64, bool)>::new());
    let table_stores: String = table
        .bytes()
        .iter()
        .enumerate()
        .map(|(i, byte)| format!("i32.const {} i32.const {byte} i32.store8 ", TABLE_AT + i as u32))
        .collect();
    let table_answer = (u64::from(TABLE_AT) << 32) | table.bytes().len() as u64;
    wat::parse_str(format!(
        r#"(module
          (@custom "dylink.0" "\01\04\00\00\00\00")
          (import "env" "memory" (memory 1))
          (func (export "horizon_layout") (result i64) i64.const {layout})
          (func (export "horizon_in") (param i32) (result i32) i32.const {INPUT_AT})
          (func (export "horizon_hook") (param i32) (result i64)
            local.get 0
            i32.const {calls}
            i32.eq
            if (result i64)
              {table_stores}
              i64.const {table_answer}
            else
              i64.const 0
            end))"#,
        layout = *mod_api::wire::LAYOUT,
        calls = mod_api::wire::CALLS as i32,
    ))
    .expect("current-layout test guest is valid wasm text")
}

fn current_layout_module() -> WasmMod {
    let bytes = current_layout_guest();
    let module = WasmMod::instantiate(
        &engine().unwrap(),
        DEFAULT_GROUP_MEMORY_MIB,
        &[Member {
            name: "current",
            module: &bytes,
        }],
        None,
    )
    .expect("current-layout control guest must load")
    .remove(0);
    assert!(!module.layout_mismatch);
    module
}

type CapturedLayer = Option<(mod_api::EntityRenderState, Option<mod_api::PosedParts>)>;

struct CapturingLayer(std::sync::Mutex<CapturedLayer>);
impl mod_api::EntityRenderLayer for CapturingLayer {
    fn submit(
        &self,
        entity: &mod_api::EntityRenderState,
        parts: Option<&mod_api::PosedParts>,
        _draw: &mut dyn mod_api::BlockEntityDrawContext,
    ) -> Result<(), String> {
        *self.0.lock().unwrap() = Some((entity.clone(), parts.copied()));
        Ok(())
    }
}

struct CapturingRenderer(std::sync::Mutex<Option<mod_api::EntityRenderState>>);
impl mod_api::EntityRenderer for CapturingRenderer {
    fn submit(
        &self,
        entity: &mod_api::EntityRenderState,
        _draw: &mut dyn mod_api::BlockEntityDrawContext,
    ) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(entity.clone());
        Ok(())
    }
}

fn held_import_id(owner: &str, method: &str) -> u32 {
    let name = crate::boundary::import_name(owner, method).unwrap_or_else(|| panic!("{owner}::{method} is not an import"));
    crate::boundary::import_by_name(name)
        .unwrap_or_else(|_| panic!("{owner}::{method} has no import id"))
}

#[test]
fn held_entity_render_layer_submit_decodes_the_old_render_state_for_layout_mismatch() {
    crate::test_stack::on_guest_stack(|| {
        use std::sync::{Arc, Mutex};
        let state = render_state_with_item();
        assert!(state.item.is_some(), "the current state carries the added item field");
        let old = mod_api::EntityRenderStateV1::from(&state);
        let expected: mod_api::EntityRenderState = old.clone().into();
        assert!(expected.item.is_none(), "the lifted old state has no item");
        assert_eq!(
            mod_api::EntityRenderStateV1::from(&expected),
            old,
            "every old EntityRenderState field must survive the old-shape decode unchanged"
        );

        let still = [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let parts = mod_api::PosedParts::new(|_| Some((still, true))).unwrap();
        let module = legacy_guest_module("Hooks::toast_add", OLD87_TOAST_ADD, b"");
        assert!(module.layout_mismatch);
        let serve = held_import_id("held-EntityRenderLayer", "submit");

        // An old guest's call: handler id, old seven-field state, Option<PosedParts>.
        let layer = Arc::new(CapturingLayer(Mutex::new(None)));
        let mut cx = crate::boundary::Cx::default();
        let held: Arc<dyn mod_api::EntityRenderLayer> = layer.clone();
        let held_id: Id = cx
            .held
            .insert_long(Box::new(crate::boundary::OwnerThread::new(held)));
        let mut draw = LegacyDraw;
        let mut frame = crate::boundary::Frame::default();
        frame.set_block_entity_draw_context_mut(&mut draw);
        cx.frames.push(frame);
        cx.module = &module;
        let mut input = Writer::new();
        input.put(&held_id);
        input.put(&old);
        input.put(&Some(parts));
        let mut reply = Writer::new();
        unsafe { crate::boundary::serve(serve, &mut cx, input.bytes(), &mut reply) }
            .expect("the old held layer submit import is served");
        let answer: Result<(), String> =
            mod_api::wire::Reader::decode(reply.bytes()).expect("the handler's Result reply decodes");
        assert_eq!(answer, Ok(()));
        let (seen, seen_parts) = layer.0.lock().unwrap().clone().expect("the held layer ran");
        assert_eq!(seen, expected);
        assert!(seen.item.is_none());
        assert_eq!(seen_parts, Some(parts));

        // The same import from a current-layout guest keeps the full state including `item`.
        let current = current_layout_module();
        let layer2 = Arc::new(CapturingLayer(Mutex::new(None)));
        let mut cx = crate::boundary::Cx::default();
        let held: Arc<dyn mod_api::EntityRenderLayer> = layer2.clone();
        let held_id: Id = cx
            .held
            .insert_long(Box::new(crate::boundary::OwnerThread::new(held)));
        let mut draw = LegacyDraw;
        let mut frame = crate::boundary::Frame::default();
        frame.set_block_entity_draw_context_mut(&mut draw);
        cx.frames.push(frame);
        cx.module = &current;
        let mut input = Writer::new();
        input.put(&held_id);
        input.put(&state);
        input.put(&Some(parts));
        let mut reply = Writer::new();
        unsafe { crate::boundary::serve(serve, &mut cx, input.bytes(), &mut reply) }.unwrap();
        let answer: Result<(), String> = mod_api::wire::Reader::decode(reply.bytes()).unwrap();
        assert_eq!(answer, Ok(()));
        let (seen, seen_parts) = layer2.0.lock().unwrap().clone().expect("the held layer ran");
        assert_eq!(seen, state, "current-layout callers keep item: Some");
        assert!(seen.item.is_some());
        assert_eq!(seen_parts, Some(parts));
        assert_not_refused();
    });
}

#[test]
fn held_entity_renderer_submit_decodes_the_old_render_state_for_layout_mismatch() {
    crate::test_stack::on_guest_stack(|| {
        use std::sync::{Arc, Mutex};
        let state = render_state_with_item();
        assert!(state.item.is_some());
        let old = mod_api::EntityRenderStateV1::from(&state);
        let expected: mod_api::EntityRenderState = old.clone().into();
        assert!(expected.item.is_none());
        assert_eq!(mod_api::EntityRenderStateV1::from(&expected), old);

        let module = legacy_guest_module("Hooks::toast_add", OLD87_TOAST_ADD, b"");
        assert!(module.layout_mismatch);
        let serve = held_import_id("held-EntityRenderer", "submit");

        let renderer = Arc::new(CapturingRenderer(Mutex::new(None)));
        let mut cx = crate::boundary::Cx::default();
        let held: Arc<dyn mod_api::EntityRenderer> = renderer.clone();
        let held_id: Id = cx
            .held
            .insert_long(Box::new(crate::boundary::OwnerThread::new(held)));
        let mut draw = LegacyDraw;
        let mut frame = crate::boundary::Frame::default();
        frame.set_block_entity_draw_context_mut(&mut draw);
        cx.frames.push(frame);
        cx.module = &module;
        let mut input = Writer::new();
        input.put(&held_id);
        input.put(&old);
        let mut reply = Writer::new();
        unsafe { crate::boundary::serve(serve, &mut cx, input.bytes(), &mut reply) }
            .expect("the old held renderer submit import is served");
        let answer: Result<(), String> =
            mod_api::wire::Reader::decode(reply.bytes()).expect("the handler's Result reply decodes");
        assert_eq!(answer, Ok(()));
        let seen = renderer.0.lock().unwrap().clone().expect("the held renderer ran");
        assert_eq!(seen, expected);
        assert!(seen.item.is_none());

        let current = current_layout_module();
        let renderer2 = Arc::new(CapturingRenderer(Mutex::new(None)));
        let mut cx = crate::boundary::Cx::default();
        let held: Arc<dyn mod_api::EntityRenderer> = renderer2.clone();
        let held_id: Id = cx
            .held
            .insert_long(Box::new(crate::boundary::OwnerThread::new(held)));
        let mut draw = LegacyDraw;
        let mut frame = crate::boundary::Frame::default();
        frame.set_block_entity_draw_context_mut(&mut draw);
        cx.frames.push(frame);
        cx.module = &current;
        let mut input = Writer::new();
        input.put(&held_id);
        input.put(&state);
        let mut reply = Writer::new();
        unsafe { crate::boundary::serve(serve, &mut cx, input.bytes(), &mut reply) }.unwrap();
        let answer: Result<(), String> = mod_api::wire::Reader::decode(reply.bytes()).unwrap();
        assert_eq!(answer, Ok(()));
        let seen = renderer2.0.lock().unwrap().clone().expect("the held renderer ran");
        assert_eq!(seen, state, "current-layout callers keep item: Some");
        assert!(seen.item.is_some());
        assert_not_refused();
    });
}

// ---------------------------------------------------------------------------------------------
// The frozen 69ab572 legacy profile (layout 7170628247135325645). A guest with that exact
// fingerprint speaks the old numeric transport: imports through `horizon.host(id, ...)` with
// 69ab profile indices, and hooks by the profile's old numeric export ids. `legacy_abi1`
// translates both directions by name.
// ---------------------------------------------------------------------------------------------

fn legacy_profile_guest(
    layout: u64,
    export_old_id: i32,
    export_key: &str,
    reply: &[u8],
) -> Vec<u8> {
    let (_, hash, export) = mod_api::call_layouts()
        .into_iter()
        .find(|(key, ..)| *key == export_key)
        .unwrap_or_else(|| panic!("{export_key} is not a game call"));
    assert!(export, "{export_key} must be an export");
    let mut table = Writer::new();
    table.put(&vec![(export_key.to_owned(), hash, true)]);
    let stores = |at: u32, bytes: &[u8]| -> String {
        bytes
            .iter()
            .enumerate()
            .map(|(i, byte)| format!("i32.const {} i32.const {byte} i32.store8 ", at + i as u32))
            .collect()
    };
    let table_stores = stores(TABLE_AT, table.bytes());
    let reply_stores = stores(REPLY_AT, reply);
    // Arguments for the old numeric host call: 69ab `Host::is_loaded` (id 51) takes one String.
    let mut host_args = Writer::new();
    host_args.put(&"minecraft:overworld".to_owned());
    let host_arg_stores = stores(8192, host_args.bytes());
    let table_answer = (u64::from(TABLE_AT) << 32) | table.bytes().len() as u64;
    let reply_answer = (u64::from(REPLY_AT) << 32) | reply.len() as u64;
    wat::parse_str(format!(
        r#"(module
          (@custom "dylink.0" "\01\04\00\00\00\00")
          (import "env" "memory" (memory 1))
          (import "horizon" "host" (func $host (param i32 i32 i32 i32 i32) (result i32)))
          (func (export "horizon_layout") (result i64) i64.const {layout})
          (func (export "horizon_in") (param i32) (result i32)
            i32.const {RECORD_AT} local.get 0 i32.store
            i32.const {INPUT_AT})
          (func (export "horizon_hook") (param i32) (result i64)
            local.get 0
            i32.const {calls}
            i32.eq
            if (result i64)
              {table_stores}
              i64.const {table_answer}
            else
              local.get 0
              i32.const {export_old_id}
              i32.eq
              if (result i64)
                ;; Old numeric transport: id 51 in the 69ab profile is Host::is_loaded.
                {host_arg_stores}
                i32.const 51
                i32.const 8192
                i32.const {host_arg_len}
                i32.const 8704
                i32.const 256
                call $host
                i32.eqz
                if
                  unreachable
                end
                {reply_stores}
                i64.const {reply_answer}
              else
                unreachable
              end
            end))"#,
        calls = mod_api::wire::CALLS as i32,
        layout = layout as i64,
        host_arg_len = host_args.bytes().len(),
    ))
    .expect("legacy-profile test guest is valid wasm text")
}

/// The 69ab572 profile must translate the old numeric export id (`Hooks::can_eat` is 68) in
/// the host->guest direction and the old numeric import id (`Host::is_loaded` is 51) in the
/// guest->host direction. This guest is a WAT guest speaking the old generic `horizon.host`
/// transport; it only answers `horizon_hook(68)`, and inside that answers only if its numeric
/// host call succeeded. `can_eat` also exercises the profile-only `legacy_wire()` field
/// projection (no can_always_eat on the wire).
#[test]
fn legacy_69ab_profile_guest_uses_old_numeric_export_and_import_ids() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let host = mod_api::testing::FakeHost::new();
        let mut event = mod_api::CanEatEvent {
            stack: None,
            vanilla_can_eat: true,
            can_always_eat: true,
        };
        let mut reply = Writer::new();
        reply.put(&Some(true));
        reply.put(&false);
        let guest = legacy_profile_guest(7170628247135325645, 68, "Hooks::can_eat", reply.bytes());
        let modules = WasmMod::instantiate(
            &engine().unwrap(),
            DEFAULT_GROUP_MEMORY_MIB,
            &[Member {
                name: "legacy69ab",
                module: &guest,
            }],
            None,
        )
        .expect("the 69ab-profile guest must load");
        let module = modules.into_iter().next().unwrap();
        assert!(module.layout_mismatch);
        assert!(module.legacy_wire(), "the 69ab layout must select the legacy profile path");
        assert_eq!(module.wire_layout, 7170628247135325645);
        // `Host::is_loaded` is a game-phase host read; with no dispatcher backend the vocabulary
        // reports the Packages phase. Install an empty mod list only to get that thread-local
        // backend, then scope the phase as the engine's resident world thread would.
        let answer = mod_api::testing::with_mods(
            Vec::<mod_api::ModEntry>::new().into(),
            || {
                mod_api::__private::mark_game_thread();
                let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
                module.can_eat(&host, &mut event)
            },
        );
        let refusal = take_refusal();
        assert_eq!(
            answer,
            Some(true),
            "the old numeric export id 68 must reach can_eat (refusal: {refusal})"
        );
        assert!(!event.vanilla_can_eat);
        assert!(
            event.can_always_eat,
            "the profile's legacy_wire reply has no can_always_eat; it stays unchanged"
        );
    });
}

/// The numeric `horizon.host` transport stays reserved-only for every guest that is not on the
/// frozen 69ab572 profile. The same numeric call fails loudly instead of reaching a host call.
#[test]
fn non_legacy_layout_cannot_use_numeric_host_ids() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let host = mod_api::testing::FakeHost::new();
        let mut event = mod_api::CanEatEvent {
            stack: None,
            vanilla_can_eat: true,
            can_always_eat: true,
        };
        let mut reply = Writer::new();
        reply.put(&Some(true));
        reply.put(&false);
        let export = crate::boundary::export_id("Hooks", "can_eat")
            .expect("Hooks::can_eat is an export") as i32;
        let guest = legacy_profile_guest(
            SYNTHETIC_OLD_LAYOUT,
            export,
            "Hooks::can_eat",
            reply.bytes(),
        );
        let modules = WasmMod::instantiate(
            &engine().unwrap(),
            DEFAULT_GROUP_MEMORY_MIB,
            &[Member {
                name: "notlegacy",
                module: &guest,
            }],
            None,
        )
        .expect("layout-mismatch guest still loads");
        let module = modules.into_iter().next().unwrap();
        assert!(module.layout_mismatch);
        assert!(!module.legacy_wire());
        assert_eq!(module.can_eat(&host, &mut event), None);
        let refusal = take_refusal();
        assert!(
            refusal.contains("reserved ids only"),
            "the numeric transport must stay reserved-only off the 69ab profile: {refusal}"
        );
    });
}


/// A Registrar that records the handler objects a mod attaches from `Hooks::register`.
/// Only the block-entity part, menu part and command-argument type the legacy listener
/// registers are expected; every other Registrar operation is deliberately unimplemented.
#[allow(unused_variables, dead_code)]
mod capture_registrar {
    use std::sync::Arc;
    use mod_api::*;
    use mod_api::prelude::*;

    pub(super) struct CapturedRegistrations {
        pub(super) block_entity_parts: Vec<Arc<dyn mod_api::BlockEntityPart>>,
        pub(super) menu_parts: Vec<Arc<dyn mod_api::MenuPart>>,
        pub(super) command_arguments: Vec<(String, Arc<dyn mod_api::CommandArgumentType>)>,
    }

    pub(super) struct CaptureRegistrar {
        pub(super) captured: Arc<std::sync::Mutex<CapturedRegistrations>>,
    }

    impl CaptureRegistrar {
        pub(super) fn new() -> Self {
            Self {
                captured: Arc::new(std::sync::Mutex::new(CapturedRegistrations {
                    block_entity_parts: Vec::new(),
                    menu_parts: Vec::new(),
                    command_arguments: Vec::new(),
                })),
            }
        }
    }

    impl mod_api::BlockEntitiesRegistrar for CaptureRegistrar {
        fn set_block_entity_transform(
            &mut self,
            _key: mod_api::BlockEntityTypeKey,
            _step: Arc<dyn mod_api::BlockEntityTransform>,
        ) {
            unimplemented!()
        }
        fn block_entity_type_key(&mut self, _id: &str) -> mod_api::BlockEntityTypeKey {
            unimplemented!()
        }
        fn declare_block_entity_type(
            &mut self,
            _path: &str,
            _blocks: Vec<String>,
        ) -> mod_api::BlockEntityTypeKey {
            mod_api::__private::parts_installation::block_entity_type_key(0)
        }
        fn attach_block_entity_part(
            &mut self,
            _key: &mod_api::BlockEntityTypeKey,
            _kind: &'static str,
            part: Arc<dyn mod_api::BlockEntityPart>,
        ) -> Result<(), mod_api::BlockEntityPartError> {
            self.captured.lock().unwrap().block_entity_parts.push(part);
            Ok(())
        }
        fn attach_block_entity_part_on_block(
            &mut self,
            _block: mod_api::BlockKey,
            _kind: &'static str,
            _part: Arc<dyn mod_api::BlockEntityPart>,
        ) {
            unimplemented!()
        }
        fn declare_block_entity_part_state(
            &mut self,
            _part: &'static str,
            _declaration: mod_api::PartStateDeclaration,
        ) -> Result<(), mod_api::BlockEntityStateError> {
            unimplemented!()
        }
        fn provide_block_entity_capability(
            &mut self,
            _name: &'static str,
            _kind: &mod_api::BlockEntityTypeKey,
            _before_game: bool,
            _provider: mod_api::BlockProviderOf,
        ) {
            unimplemented!()
        }
    }

    impl mod_api::MenusRegistrar for CaptureRegistrar {
        fn menu_recipe_book(
            &mut self,
            _menu: &str,
            _book: &mod_api::RecipeBookTypeKey,
            _recipe_type: &str,
            _layout: mod_api::RecipeBookLayout,
            _screen: mod_api::Screen,
        ) -> Result<(), String> {
            unimplemented!()
        }
        fn attach_menu_part(
            &mut self,
            _menu: &str,
            _kind: &'static str,
            part: Arc<dyn mod_api::MenuPart>,
        ) {
            self.captured.lock().unwrap().menu_parts.push(part);
        }
    }

    impl mod_api::CommandArgumentsRegistrar for CaptureRegistrar {
        fn add_command_argument(
            &mut self,
            name: &str,
            argument: Arc<dyn mod_api::CommandArgumentType>,
        ) {
            self.captured
                .lock()
                .unwrap()
                .command_arguments
                .push((name.to_owned(), argument));
        }
    }

impl mod_api::ArmPosesRegistrar for CaptureRegistrar {
    fn register_arm_pose(
        &mut self,
        name: &str,
        uses_both_arms: bool,
        affects_offhand: bool,
    ) -> mod_api::CustomArmPose { unimplemented!() }
}
impl mod_api::AttributesRegistrar for CaptureRegistrar {
    fn declare_attribute(
        &mut self,
        path: &str,
        default: f64,
        min: f64,
        max: f64,
        syncable: bool,
        sentiment: Sentiment,
        tooltip: AttributeTooltip,
    ) -> Result<(), mod_api::AttributeRegistrationError> { unimplemented!() }
    fn widen_attribute_bounds(
        &mut self,
        id: &str,
        min: f64,
        max: f64,
    ) -> Result<(), mod_api::AttributeRegistrationError> { unimplemented!() }
}
impl mod_api::BiomeModifiersRegistrar for CaptureRegistrar {
    fn declare_biome_modifier(
        &mut self,
        path: &str,
        modifier: mod_api::BiomeModifier,
    ) -> Result<(), mod_api::BiomeModifierError> { unimplemented!() }
}
impl mod_api::BiomeRegionsRegistrar for CaptureRegistrar {
    fn declare_biome_region(
        &mut self,
        path: &str,
        region: mod_api::BiomeRegion,
    ) -> Result<(), mod_api::BiomeRegionError> { unimplemented!() }
}
impl mod_api::BlocksRegistrar for CaptureRegistrar {
    fn block_key(&mut self, id: &str) -> mod_api::BlockKey { unimplemented!() }
    fn attach_block_part(
        &mut self,
        block: mod_api::BlockKey,
        kind: &'static str,
        part: Arc<dyn BlockPart>,
    ) { unimplemented!() }
    fn attach_block_part_tag(&mut self, tag: &str, kind: &'static str, part: Arc<dyn BlockPart>) { unimplemented!() }
    fn provide_block_capability(
        &mut self,
        name: &'static str,
        block: &mod_api::BlockKey,
        before_game: bool,
        provider: BlockProviderOf,
    ) { unimplemented!() }
}
impl mod_api::CapabilityRegistrationRegistrar for CaptureRegistrar {
    fn entity_type_key(&mut self, id: &str) -> mod_api::EntityTypeKey { unimplemented!() }
    fn block_capability_registered(
        &mut self,
        name: &'static str,
        handler: &'static str,
        block: &mod_api::BlockKey,
    ) -> bool { unimplemented!() }
    fn entity_capability_registered(&self, name: &str, kind: &mod_api::EntityTypeKey) -> bool { unimplemented!() }
    fn item_capability_registered(&self, name: &str, item: &mod_api::ItemKey) -> bool { unimplemented!() }
    fn set_block_capability_proxyable(
        &mut self,
        name: &'static str,
        handler: &'static str,
        proxyable: bool,
    ) { unimplemented!() }
    fn block_capability_names(&self) -> Vec<String> { unimplemented!() }
    fn block_capability_proxyable(&self, name: &str) -> bool { unimplemented!() }
}
impl mod_api::RecipeSerializersRegistrar for CaptureRegistrar {
    fn add_recipe_serializer(
        &mut self,
        name: &str,
        recipe_type: &str,
        handler: Option<Arc<dyn CraftingRecipeHandler>>,
    ) { unimplemented!() }
    fn add_recipe_serializer_v2(
        &mut self,
        name: &str,
        handler: Option<Arc<dyn CraftingRecipeHandlerV2>>,
    ) { unimplemented!() }
    fn register_recipe_type(&mut self, name: &str) { unimplemented!() }
}
impl mod_api::CrashSectionsRegistrar for CaptureRegistrar {
    fn crash_section(&mut self, label: &str, section: Arc<dyn CrashSection>) { unimplemented!() }
    fn crash_header(&mut self, header: Arc<dyn CrashSection>) { unimplemented!() }
}
impl mod_api::CustomStatsRegistrar for CaptureRegistrar {
    fn register_custom_stat(&mut self, id: &str) -> Result<(), String> { unimplemented!() }
}
impl mod_api::DatapackRegistriesRegistrar for CaptureRegistrar {
    fn declare_datapack_registry(
        &mut self,
        path: &str,
        sync: DatapackRegistrySync,
        fields: Vec<DatapackField>,
    ) -> Result<(), DatapackRegistrationError> { unimplemented!() }
}
impl mod_api::DefaultCapabilitiesRegistrar for CaptureRegistrar {
    fn block_container(&mut self, block: &mod_api::BlockKey, container: mod_api::ModContainer) { unimplemented!() }
    fn block_fluids(&mut self, block: &mod_api::BlockKey, fluids: mod_api::ModFluidTanks) { unimplemented!() }
    fn block_energy(&mut self, block: &mod_api::BlockKey, energy: mod_api::ModEnergyBuffer) { unimplemented!() }
    fn block_container_keeps_contents(&mut self, block: &mod_api::BlockKey) { unimplemented!() }
    fn register_item_container(
        &mut self,
        item: &mod_api::ItemKey,
        provider: Arc<dyn ItemContainerProvider>,
    ) { unimplemented!() }
}
impl mod_api::DimensionsRegistrar for CaptureRegistrar {
    fn add_dimension(&mut self, name: &str, settings: mod_api::DimensionSettings) { unimplemented!() }
}
impl mod_api::EffectsRegistrar for CaptureRegistrar {
    fn effect_key(&mut self, id: &str) -> mod_api::EffectKey { unimplemented!() }
}
impl mod_api::EntitiesRegistrar for CaptureRegistrar {
    fn attach_entity_part(&mut self, entity: &str, kind: &'static str, part: Arc<dyn EntityPart>) { unimplemented!() }
    fn declare_entity_part_state(
        &mut self,
        entity: &str,
        part: &'static str,
        declaration: mod_api::PartStateDeclaration,
    ) -> Result<(), mod_api::EntityPartStateError> { unimplemented!() }
    fn provide_entity_capability(
        &mut self,
        name: &'static str,
        kind: &str,
        before_game: bool,
        provider: EntityProviderOf,
    ) { unimplemented!() }
}
impl mod_api::EntityAttributesRegistrar for CaptureRegistrar {
    fn declare_entity_attributes(
        &mut self,
        path: &str,
        template: &str,
        attributes: Vec<(String, f64)>,
    ) -> Result<(), mod_api::EntityAttributeError> { unimplemented!() }
    fn modify_entity_attributes(
        &mut self,
        entity: &str,
        attributes: Vec<(String, Option<f64>)>,
    ) -> Result<(), mod_api::EntityAttributeError> { unimplemented!() }
}
impl mod_api::EntitySelectorsRegistrar for CaptureRegistrar {
    fn add_entity_selector(&mut self, name: &str, selector: Arc<dyn mod_api::EntitySelectorType>) { unimplemented!() }
}
impl mod_api::GeneralTypesRegistrar for CaptureRegistrar {
    fn declare_general_entity(
        &mut self,
        path: &str,
        category: GeneralEntityCategory,
        width: f64,
        height: f64,
        save_policy: GeneralSavePolicy,
        summonable: bool,
        tracking_chunks: i32,
        update_interval: i32,
        payload_version: u16,
        required_features: &[&str],
    ) -> Result<(), GeneralEntityRegistrationError> { unimplemented!() }
}
impl mod_api::EquipmentSlotsRegistrar for CaptureRegistrar {
    fn declare_equipment_slots(
        &mut self,
        id: &str,
        spec: EquipmentSlotSpec,
    ) -> Result<(), EquipmentSlotRegistrationError> { unimplemented!() }
}
impl mod_api::FeaturesRegistrar for CaptureRegistrar {}
impl mod_api::FluidsRegistrar for CaptureRegistrar {
    fn fluid_key(&mut self, id: &str) -> mod_api::FluidKey { unimplemented!() }
    fn declare_fluid(&mut self, path: &str) -> mod_api::FluidKey { unimplemented!() }
    fn declare_world_fluid(&mut self, path: &str, fluid: mod_api::WorldFluid) -> mod_api::FluidKey { unimplemented!() }
    fn attach_fluid_part(&mut self, fluid: &str, kind: &'static str, part: Arc<dyn FluidPart>) { unimplemented!() }
}
impl mod_api::GameRulesRegistrar for CaptureRegistrar {
    fn game_rule_category(&mut self, id: &str) -> Result<(), mod_api::GameRuleError> { unimplemented!() }
    fn game_rule_bool(
        &mut self,
        id: &str,
        category: &str,
        default: bool,
    ) -> Result<mod_api::BoolGameRuleKey, mod_api::GameRuleError> { unimplemented!() }
    fn game_rule_int(
        &mut self,
        id: &str,
        category: &str,
        default: i32,
        min: i32,
        max: i32,
    ) -> Result<mod_api::IntGameRuleKey, mod_api::GameRuleError> { unimplemented!() }
}
impl mod_api::HolderSetTypesRegistrar for CaptureRegistrar {
    fn add_holder_set_type(
        &mut self,
        name: &str,
        kind: Arc<dyn mod_api::__private::ErasedHolderSetKind>,
    ) { unimplemented!() }
}
impl mod_api::ItemsRegistrar for CaptureRegistrar {
    fn item_key(&mut self, id: &str) -> mod_api::ItemKey { unimplemented!() }
    fn attach_item_part(
        &mut self,
        item: mod_api::ItemKey,
        kind: &'static str,
        part: Arc<dyn ItemPart>,
    ) { unimplemented!() }
    fn attach_item_part_tag(&mut self, tag: &str, kind: &'static str, part: Arc<dyn ItemPart>) { unimplemented!() }
    fn provide_item_capability(
        &mut self,
        name: &'static str,
        item: &str,
        before_game: bool,
        provider: ItemProviderOf,
    ) { unimplemented!() }
    fn place_provider(&mut self, name: &'static str, provider: Arc<dyn PlaceProvider>) { unimplemented!() }
    fn register_tooltip_appender(
        &mut self,
        component: &str,
        placement: mod_api::TooltipPlacement,
        appender: Arc<dyn mod_api::TooltipAppender>,
    ) { unimplemented!() }
}
impl mod_api::KeyMappingsRegistrar for CaptureRegistrar {
    fn register_key_mapping(&mut self, mapping: mod_api::KeyRegistration) { unimplemented!() }
}
impl mod_api::ParticlesRegistrar for CaptureRegistrar {
    fn particle_key(&mut self, id: &str) -> mod_api::ParticleKey { unimplemented!() }
}
impl mod_api::PayloadsRegistrar for CaptureRegistrar {
    fn add_payload(
        &mut self,
        declaration: PayloadDeclaration,
        server: Option<Arc<dyn IPayloadHandler>>,
        client: Option<Arc<dyn IPayloadHandler>>,
    ) { unimplemented!() }
    fn add_client_payload_handler(
        &mut self,
        id: &PayloadId,
        thread: HandlerThread,
        handler: Arc<dyn IPayloadHandler>,
    ) { unimplemented!() }
    fn add_typed_payload(
        &mut self,
        declaration: PayloadDeclaration,
        schema: u64,
        server: Option<Arc<dyn IPayloadHandler>>,
        client: Option<Arc<dyn IPayloadHandler>>,
    ) -> PayloadToken { unimplemented!() }
    fn add_raw_payload(&mut self, id: PayloadId, server: Option<Arc<dyn IPayloadHandler>>) { unimplemented!() }
}
impl mod_api::RecipeBooksRegistrar for CaptureRegistrar {
    fn recipe_book_type(&mut self, id: &str) -> Result<RecipeBookTypeKey, String> { unimplemented!() }
}
impl mod_api::RegistrationRefusalRegistrar for CaptureRegistrar {
    fn registration_refusal(&mut self, reason: String) { unimplemented!() }
    fn registration_warning(&mut self, warning: LoadingMessage) { unimplemented!() }
}
impl mod_api::SettingsRegistrar for CaptureRegistrar {
    fn register_setting(&mut self, setting: mod_api::SettingSpec) -> Result<(), mod_api::SettingError> { unimplemented!() }
    fn categorize_setting(
        &mut self,
        key: &str,
        category: &str,
    ) -> Result<(), mod_api::CategorizeSettingError> { unimplemented!() }
    fn show_setting_when_choice(
        &mut self,
        key: &str,
        when_key: &str,
        when_value: mod_api::SettingValue,
    ) -> Result<(), mod_api::ShowSettingError> { unimplemented!() }
}
impl mod_api::SpawnPlacementsRegistrar for CaptureRegistrar {
    fn declare_spawn_placement(
        &mut self,
        path: &str,
        rule: mod_api::SpawnPlacementRule,
    ) -> Result<(), mod_api::SpawnPlacementError> { unimplemented!() }
}
impl mod_api::StructuresRegistrar for CaptureRegistrar {
    fn add_structure_type(&mut self, name: &str, ty: Arc<dyn mod_api::StructureType>) { unimplemented!() }
}
impl mod_api::TicketsRegistrar for CaptureRegistrar {
    fn register_ticket_controller(&mut self, name: &str, validates: bool) -> TicketController { unimplemented!() }
}
impl mod_api::TouchButtonsRegistrar for CaptureRegistrar {
    fn register_touch_button(
        &mut self,
        button: mod_api::TouchButtonSpec,
    ) -> Result<(), mod_api::TouchButtonError> { unimplemented!() }
}
impl mod_api::WasmGoalsRegistrar for CaptureRegistrar {
    fn attach_wasm_goal(
        &mut self,
        _entity: &str,
        _kind: u32,
        _priority: i32,
        _target: bool,
        _flags: mod_api::GoalFlags,
        _every_tick: bool,
        _interruptable: bool,
        _name: &str,
    ) {
        unimplemented!()
    }
}

    impl mod_api::Registrar for CaptureRegistrar {}
}

// ---------------------------------------------------------------------------------------------
// The v0.2.0 real 87f37a listener implements/subscribes to all 16 changed exports. These tests
// load that package through the production path and fire the remaining Hooks directly.
// ---------------------------------------------------------------------------------------------

#[test]
fn real_87f37a_listener_v020_direct_hooks_roundtrip() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        use mod_api::__private::game::RegistrationContextNew as _;
        let loaded = real_87f37a_listener_v020();
        let module = &loaded.modules[0];
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::PlaySoundSource)));
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::PlayStreamingSource)));

        let loop_ctx = LegacyLoop;
        let effects = mod_api::SoundEffects {
            gain: 0.5,
            ..mod_api::SoundEffects::NONE
        };

        // Challenge probe: play_sound_source. Only the exact old-shaped request passes; the
        // guest panics (trapping the call) on any mismatch. Non-default effects must be dropped
        // by SoundPlayV1.
        let sound = mod_api::SoundPlay::at(
            "nclr87:probe/source",
            mod_api::SoundSource::Players,
            [12.0, 34.0, 56.0],
        )
        .with_volume(0.25)
        .with_pitch(1.75)
        .looping(20)
        .with_effects(effects);
        let channel: mod_api::ChannelRef =
            mod_api::__private::built::ChannelRef { id: 0x87_0000_0001 }.into();
        let mut event = mod_api::PlaySoundSourceEvent {
            sound: &sound,
            channel: &channel,
        };
        module.play_sound_source(&loop_ctx, &mut event);
        assert_not_refused();

        // Challenge probe: play_streaming_source.
        let sound = mod_api::SoundPlay::at(
            "nclr87:probe/stream",
            mod_api::SoundSource::Records,
            [7.0, 8.0, 9.0],
        )
        .with_volume(0.5)
        .with_pitch(0.75)
        .looping(11)
        .with_effects(effects);
        let channel: mod_api::ChannelRef =
            mod_api::__private::built::ChannelRef { id: 0x87_0000_0002 }.into();
        let mut event = mod_api::PlayStreamingSourceEvent {
            sound: &sound,
            channel: &channel,
        };
        module.play_streaming_source(&loop_ctx, &mut event);
        assert_not_refused();

        // item_attribute_modifier: the old guest reads stack count 3 and two modifiers, then
        // clears and writes one named modifier whose amount is 3 * 10 + 2 = 32 and whose
        // old String-wire group lifts with slots: None.
        let item = mod_api::__private::parts_installation::item_key(0);
        let stack = mod_api::ItemStack::new(item, 3).unwrap();
        let attribute = mod_api::Identifier::parse("minecraft:luck").unwrap();
        let mut modifiers = mod_api::ItemAttributeModifiers::default();
        assert!(modifiers.add_named(
            attribute.clone(),
            mod_api::AttributeModifier::new(
                mod_api::Identifier::parse("example:charm").unwrap(),
                1.5,
                mod_api::AttributeOperation::AddValue,
            ),
            mod_api::NamedSlotGroup::new(
                "curios:ring",
                Some([mod_api::EquipmentSlot::MainHand].into_iter().collect()),
            )
            .unwrap(),
        ));
        assert!(modifiers.add(
            attribute.clone(),
            mod_api::AttributeModifier::new(
                mod_api::Identifier::parse("example:plain").unwrap(),
                2.0,
                mod_api::AttributeOperation::AddMultipliedBase,
            ),
            mod_api::EquipmentSlotGroup::Hand,
        ));
        let mut event = mod_api::ItemAttributeModifierEvent {
            stack: &stack,
            modifiers: &mut modifiers,
        };
        module.item_attribute_modifier(&mut event);
        let mut expected = mod_api::ItemAttributeModifiers::default();
        assert!(expected.add_named(
            attribute.clone(),
            mod_api::AttributeModifier::new(
                mod_api::Identifier::parse("nclr87:echo").unwrap(),
                32.0,
                mod_api::AttributeOperation::AddValue,
            ),
            mod_api::NamedSlotGroup::new("curios:ring", None).unwrap(),
        ));
        assert_eq!(modifiers, expected);
        assert_eq!(modifiers.len(), 1);
        assert_not_refused();

        // run_mod_command: only the old Integer-projected Number(41.0) plus every other field
        // matching makes the guest cancel.
        let source = mod_api::CommandSource::Console {
            permission: mod_api::PermissionLevel::All,
        };
        let command = mod_api::CommandInvocation::new(
            vec!["example".to_owned(), "legacy".to_owned()],
            vec![mod_api::CommandArgument::new(
                "level".to_owned(),
                mod_api::CommandArgumentValue::Long(41),
            )],
            mod_api::DimensionKey::OVERWORLD,
            [1.0, 2.0, 3.0],
        )
        .with_rotation([15.0, 30.0]);
        let mut event = mod_api::RunModCommandEvent {
            source: &source,
            command: &command,
            cancelled: false,
        };
        let mut server = mod_api::testing::FakeHost::new();
        assert_eq!(
            module.run_mod_command(&mut server, &mut event),
            mod_api::Flow::Cancel
        );
        assert!(event.cancelled);
        assert_not_refused();

        // validate_tickets: the old guest sees the u32 slot 0 and its old u32 reply lifts
        // through the controller table to slot 1.
        let controllers = vec![
            mod_api::__private::parts_installation::ControllerInfoInput {
                id: "example:first".into(),
                mod_id: "legacy",
                validates: true,
            },
            mod_api::__private::parts_installation::ControllerInfoInput {
                id: "example:second".into(),
                mod_id: "legacy",
                validates: false,
            },
        ];
        mod_api::testing::with_controller_tables(controllers, Vec::new(), || {
            let first = mod_api::TicketController::from_slot(0).unwrap();
            let second = mod_api::TicketController::from_slot(1).unwrap();
            let mut validation = LegacyValidation;
            let mut event = mod_api::ValidateTicketsEvent {
                dimension: "example:quarry",
                controller: first,
                validation: &mut validation,
            };
            let mut server = mod_api::testing::FakeHost::new();
            module.validate_tickets(&mut server, &mut event);
            let refusal = take_refusal();
            assert_eq!(
                event.controller, second,
                "the old guest's slot-1 reply must lift (refusal: {refusal})"
            );
            assert_eq!(event.controller.slot(), 1);
            assert_eq!(event.controller.id(), "example:second");
            assert_eq!(refusal, "refused", "unexpected refusal: {refusal}");
        });

        // living_model_posed: the old guest sees EntityRenderStateV1 (no item) and writes the
        // head pose derived from the fields it decoded.
        let state = render_state_with_item();
        let initial = mod_api::PartPose::offset(4.0, 5.0, 6.0);
        let current = mod_api::PartPose::offset(1.0, 2.0, 3.0);
        let mut model =
            mod_api::FrameModelPoseEdit::new(vec![("head".to_owned(), current, initial)]);
        let mut event = mod_api::LivingModelPosedEvent {
            entity: &state,
            layer: "minecraft:head",
            model: &mut model,
        };
        module.living_model_posed(&loop_ctx, &mut event);
        assert_eq!(
            model.pose_by_name("head"),
            Some(mod_api::PartPose::offset_and_rotation(
                41.0, 0.25, 12.5, 30.0, -10.0, 14.0
            ))
        );
        assert_not_refused();

        // render_first_person_body: the old guest flips riding/show, copies offsets from the
        // decoded state's partial/age/yaw/pitch, and hides a named part from id+age.
        let host = mod_api::testing::FakeHost::new();
        let mut body = mod_api::FirstPersonBody::default();
        body.show = true;
        body.offset = [0.5, 0.25, -0.5];
        let mut event = mod_api::RenderFirstPersonBodyEvent {
            player: &state,
            riding: false,
            body: &mut body,
        };
        module.render_first_person_body(&host, &mut event);
        assert!(event.riding);
        assert!(!body.show);
        assert_eq!(body.offset, [0.25, 30.0, -10.0]);
        assert!(body.hidden.contains_named("nclr87:41:12.5"));
        assert_not_refused();

        // register_render_pipelines: old RenderPipelineV1 has no vertex/defines; the guest
        // replies with one pipeline named nclr87:reply1 whose fragment is the first input's id.
        let context = mod_api::RegistrationContext::new();
        let id = mod_api::Identifier::parse("example:legacy_glow").unwrap();
        let fragment = mod_api::Identifier::parse("example:legacy_fragment").unwrap();
        let vertex = mod_api::Identifier::parse("example:legacy_vertex").unwrap();
        let pipeline = mod_api::RenderPipeline::new(
            id,
            fragment,
            mod_api::PipelineBlend::Additive,
            mod_api::WorldDepth::ThroughWalls,
        )
        .vertex_shader(vertex)
        .define("LEGACY_DEFINE");
        let mut pipelines = vec![pipeline];
        let mut event = mod_api::RegisterRenderPipelinesEvent {
            pipelines: &mut pipelines,
        };
        module.register_render_pipelines(&context, &mut event);
        let expected = vec![mod_api::RenderPipeline::new(
            mod_api::Identifier::parse("nclr87:reply1").unwrap(),
            mod_api::Identifier::parse("example:legacy_glow").unwrap(),
            mod_api::PipelineBlend::Additive,
            mod_api::WorldDepth::ThroughWalls,
        )];
        assert_eq!(pipelines, expected);
        assert!(pipelines[0].vertex.is_none());
        assert!(pipelines[0].defines.is_empty());
        assert_not_refused();
    });
}

fn real_v020_probe_screen(width: f32) -> mod_api::Screen {
    mod_api::Screen::from(mod_api::ScreenV1 {
        width,
        height: 190.0,
        slots: vec![
            Some(mod_api::ScreenSlot {
                position: [8.0, 9.0],
                no_item_icon: Some("nclr87:icon".to_owned()),
            }),
            None,
        ],
        inventory_y: 84.0,
        inventory_x: 8.0,
        own_labels: true,
        own_background: false,
        recipe_book: None,
        recipe_book_toggle: Some([4.0, 5.0]),
    })
}

/// The v0.2.0 real listener registers a BlockEntityPart (can_place_item + screen), a MenuPart
/// and a CommandArgumentType from its old `Hooks::register` export. Call that export with a
/// capturing Registrar, then invoke the handlers the guest attached. This also runs the
/// guest's registration over the wire, including its old numeric host-call transport.
#[test]
fn real_87f37a_listener_v020_registered_parts_and_argument_kind_roundtrip() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        use mod_api::__private::game::RegistrationContextNew as _;
        use mod_api::BlockEntityPart as _;
        use mod_api::MenuPart as _;
        use mod_api::CommandArgumentType as _;
        let loaded = real_87f37a_listener_v020();
        let module = &loaded.modules[0];
        // Resolve this mod's declared block entity type in the host's key table: the generated
        // boundary validates a BlockEntityTypeKey slot when the guest sends it back.
        let installed = mod_api::__private::part_tests::install_parts_fixture(&loaded.mods);
        assert!(installed.is_ok(), "real listener registration refused: {installed:?}");
        let context = mod_api::RegistrationContext::new();
        let mut registrar = capture_registrar::CaptureRegistrar::new();
        let captured = registrar.captured.clone();
        module.register(&mut registrar, &context);
        assert_not_refused();
        let (block_entity_part, menu_part, argument) = {
            let captured = captured.lock().unwrap();
            assert_eq!(captured.block_entity_parts.len(), 1);
            assert_eq!(captured.menu_parts.len(), 1);
            assert_eq!(captured.command_arguments.len(), 1);
            // The fake registrar records the name as the guest passed it; the real registrar
            // would namespace it to nclr_legacy_listener:probe.
            assert_eq!(
                captured.command_arguments[0].0,
                "probe"
            );
            (
                captured.block_entity_parts[0].clone(),
                captured.menu_parts[0].clone(),
                captured.command_arguments[0].1.clone(),
            )
        };

        // BlockEntityPart::can_place_item: old four-field event; challenge Some(true) +
        // old [i32;3] pos + u32 slot reply, lifted to BlockPos/slot with state kept.
        let state = test_block_state();
        let entity =
            mod_api::ModBlockEntity::new("example:machine".to_owned(), Default::default());
        let item = mod_api::__private::parts_installation::item_key(0);
        let stack = mod_api::ItemStack::new(item, 5).unwrap();
        let mut event = mod_api::CanPlaceItemEvent {
            pos: mod_api::BlockPos::new(3, 4, 5),
            state,
            entity: &entity,
            slot: 2,
            stack: &stack,
        };
        let answer = block_entity_part.can_place_item(&mut event);
        assert_eq!(answer, Some(true));
        assert_eq!(event.pos, mod_api::BlockPos::new(11, -22, 33));
        assert_eq!(event.slot, 7);
        assert_eq!(event.state, state);
        assert_eq!(event.stack, &stack);
        assert_not_refused();

        // BlockEntityPart::screen: old ScreenV1 reply lifts to the current Screen.
        let host = mod_api::testing::FakeHost::new();
        let mut screen_event = mod_api::ScreenEvent {
            block: "example:machine",
        };
        let screen = block_entity_part.screen(&host, &mut screen_event);
        assert_eq!(screen, Some(real_v020_probe_screen(210.0)));
        assert_eq!(screen.as_ref().unwrap().width, 210.0);
        assert_not_refused();

        // MenuPart::menu_screen: width 230 variant.
        let mut menu_event = mod_api::MenuScreenEvent {
            menu: "example:menu",
        };
        let screen = menu_part.menu_screen(&host, &mut menu_event);
        assert_eq!(screen, Some(real_v020_probe_screen(230.0)));
        assert_eq!(screen.as_ref().unwrap().width, 230.0);
        assert_not_refused();

        // CommandArgumentType::kind: the old 87f37a SDK's Word variant still decodes unchanged.
        assert_eq!(argument.kind(), mod_api::CommandArgumentKind::Word);
        assert_eq!(argument.parse("x"), Ok("x".to_owned()));
        assert!(argument.suggest(None, "x").is_empty());
        assert_not_refused();
    });
}

struct RecordingLayers {
    layers: Vec<(mod_api::LayerTarget, std::sync::Arc<dyn mod_api::EntityRenderLayer>)>,
}

impl mod_api::EntityLayers for RecordingLayers {
    fn entity_types(&self) -> Vec<String> {
        Vec::new()
    }
    fn is_living(&self, _: &str) -> bool {
        true
    }
    fn player_models(&self) -> Vec<mod_api::PlayerModel> {
        Vec::new()
    }
    fn has_mod_renderer(&self, _: &str) -> bool {
        false
    }
    fn add(
        &mut self,
        target: mod_api::LayerTarget,
        layer: std::sync::Arc<dyn mod_api::EntityRenderLayer>,
    ) -> Result<(), String> {
        self.layers.push((target, layer));
        Ok(())
    }
}

struct RecordingRenderers {
    renderers: Vec<(String, std::sync::Arc<dyn mod_api::EntityRenderer>)>,
}

impl mod_api::EntityRenderers for RecordingRenderers {
    fn register(
        &mut self,
        entity_type: String,
        renderer: std::sync::Arc<dyn mod_api::EntityRenderer>,
    ) {
        self.renderers.push((entity_type, renderer));
    }
}

/// The v0.2.0 real listener returns its EntityRenderLayer/EntityRenderer handlers through the
/// registration events. Receiving the old seven-field EntityRenderStateV1 is observable in the
/// marker strings the old guest builds from every field it decoded.
#[test]
fn real_87f37a_listener_v020_entity_layer_and_renderer_handlers_roundtrip() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        use mod_api::__private::game::RegistrationContextNew as _;
        let loaded = real_87f37a_listener_v020();
        let module = &loaded.modules[0];
        let context = mod_api::RegistrationContext::new();
        let state = render_state_with_item();
        assert!(state.item.is_some());
        let still = [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let parts = mod_api::PosedParts::new(|_| Some((still, true))).unwrap();
        let mut draw = LegacyDraw;

        let mut layers = RecordingLayers { layers: Vec::new() };
        let mut event = mod_api::RegisterEntityLayersEvent {
            layers: &mut layers,
        };
        module.register_entity_layers(&context, &mut event);
        assert_eq!(layers.layers.len(), 1);
        assert_eq!(
            layers.layers[0].0,
            mod_api::LayerTarget::Entity("minecraft:zombie".to_owned())
        );
        let layer = layers.layers[0].1.clone();
        assert_eq!(
            layer.submit(&state, Some(&parts), &mut draw),
            Err("NCLR87-LAYER|id=41|partial=0.25|age=12.5|yaw=30.0|pitch=-10.0|living=false|parts=Some"
                .to_owned())
        );
        assert_eq!(
            layer.submit(&state, None, &mut draw),
            Err("NCLR87-LAYER|id=41|partial=0.25|age=12.5|yaw=30.0|pitch=-10.0|living=false|parts=None"
                .to_owned())
        );
        assert_not_refused();

        let mut renderers = RecordingRenderers {
            renderers: Vec::new(),
        };
        let mut event = mod_api::RegisterEntityRenderersEvent {
            renderers: &mut renderers,
        };
        module.register_entity_renderers(&context, &mut event);
        assert_eq!(renderers.renderers.len(), 1);
        assert_eq!(renderers.renderers[0].0, "minecraft:zombie");
        let renderer = renderers.renderers[0].1.clone();
        assert_eq!(
            renderer.submit(&state, &mut draw),
            Err("NCLR87-RENDERER|id=41|partial=0.25|age=12.5|yaw=30.0|pitch=-10.0|living=false"
                .to_owned())
        );
        assert_not_refused();
    });
}

#[test]
fn real_69ab_keystrokes_3_0_1_loads_initializes_and_registers_with_the_legacy_std() {
    crate::test_stack::on_guest_stack(|| {
        use mod_api::Hooks as _;
        let hmod = nclr_repo_file("fixtures/legacy-wire/keystrokes-3.0.1.hmod");
        let directory = nclr_repo_file("ios/wasm-std/manifest.json")
            .parent()
            .unwrap()
            .to_path_buf();
        let absent_legacy = directory.parent().unwrap().join("horizon-wasm-std.wasm");
        let package = horizon_mod_package::manifest::Package::read(&hmod).unwrap();
        let module = package.wasm(&hmod).unwrap();
        let manifest = package.manifest;
        let info = mod_api::PackageInfo::new(
            manifest.id.clone(),
            manifest.version.clone(),
            mod_api::PackageKind::Code,
            mod_api::Side::Both,
            vec![manifest.id.clone()],
            Vec::new(),
        );
        // The production loader tries every shipped std candidate. The 1.99.1 member cannot
        // satisfy this frozen guest's old core symbols; the second member is the historical
        // 69ab572 std (no horizon_group_words), accepted only for that frozen legacy layout.
        let mut inventory =
            crate::standard_library::Inventory::read(&directory, &absent_legacy);
        let loaded = inventory.load_packages(vec![crate::WasmPackage { manifest, module }]);
        assert!(
            loaded.refused.is_empty(),
            "{:?}\n{}",
            loaded.refused,
            inventory.diagnostics.join("\n")
        );
        assert_eq!(loaded.mods.len(), 1);
        let module = &loaded.modules[0];
        assert_eq!(module.wire_layout, 7170628247135325645);
        assert!(module.legacy_wire());
        // The four hooks the real 69ab572 Keystrokes subscribes to.
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::MouseButtonPre)));
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::ClientResourcesReloaded)));
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::RenderFramePre)));
        assert!(module
            .subscribed
            .iter()
            .flatten()
            .any(|h| matches!(h, mod_api::HookId::RenderGuiPost)));
        assert_eq!(module.subscribed.iter().flatten().count(), 4);
        assert!(loaded.stopped_modules().is_empty());
        loaded
            .initialize(std::slice::from_ref(&info))
            .unwrap_or_else(|errors| panic!("initializing real Keystrokes: {errors:?}"));
        assert!(loaded.stopped_modules().is_empty());
        let registered = mod_api::__private::part_tests::install_parts_fixture(&loaded.mods);
        assert!(
            registered.is_ok(),
            "real Keystrokes registration refused: {registered:?}"
        );
        assert!(
            loaded.stopped_modules().is_empty(),
            "registration stopped Keystrokes: {:?}",
            loaded.stopped_modules()
        );
        // A subscribed hook that needs no host callback the test FakeHost lacks: the old guest
        // answers without a refusal. (render_frame_pre reaches Host::on, which FakeHost leaves
        // unimplemented; load/initialize/register is the frozen legacy-wire-probe contract.)
        mod_api::testing::with_mods(Vec::<mod_api::ModEntry>::new().into(), || {
            mod_api::__private::mark_game_thread();
            let _phase =
                mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
            let mut host = mod_api::testing::FakeHost::new();
            let mut event = mod_api::ClientResourcesReloadedEvent {};
            module.client_resources_reloaded(&mut host, &mut event);
            assert_not_refused();
        });
        assert!(loaded.stopped_modules().is_empty());
    });
}
