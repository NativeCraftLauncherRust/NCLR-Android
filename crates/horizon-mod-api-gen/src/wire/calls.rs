//! The guest's side of the calls: `Guest`, the host as a mod reaches it, each imported method
//! encoding its arguments, crossing once and decoding the reply. Methods with a `&dyn` frame
//! object, a handler or a borrowed return are listed apart: they need the call frame.
use super::ty::{List, Str, Ty, Types};
use super::{Method, exports};
use std::fmt::Write;

/// `ty` as Rust names it in a trait method's signature.
pub(super) fn rust_ty(types: &Types<'_>, ty: &Ty, ret: bool) -> String {
    match ty {
        Ty::Unit => "()".into(),
        Ty::Prim(rust) | Ty::Wide(rust) => (*rust).into(),
        Ty::Duration => "std::time::Duration".into(),
        Ty::Handler(name, false) => format!("std::sync::Arc<dyn {}>", trait_path(name)),
        Ty::Handler(name, true) => format!("Box<dyn {}>", trait_path(name)),
        Ty::Str(Str::Owned) => "String".into(),
        Ty::Str(Str::Borrowed) => "&str".into(),
        Ty::Str(Str::Static) => "&'static str".into(),
        Ty::Str(Str::Boxed) => "Box<str>".into(),
        Ty::Str(Str::Shared) => "std::sync::Arc<str>".into(),
        Ty::Str(Str::Cow) => "std::borrow::Cow<'static, str>".into(),
        Ty::List(item, List::Set(set)) => format!("{set}<{}>", rust_ty(types, item, ret)),
        Ty::List(item, List::Vec) => format!("Vec<{}>", rust_ty(types, item, ret)),
        Ty::List(item, List::Slice) => format!("&[{}]", rust_ty(types, item, ret)),
        Ty::List(item, List::Boxed) => format!("Box<[{}]>", rust_ty(types, item, ret)),
        Ty::List(item, List::Shared) => format!("std::sync::Arc<[{}]>", rust_ty(types, item, ret)),
        Ty::List(item, List::Map(map)) => match &**item {
            Ty::Tuple(pair) => format!(
                "{map}<{}, {}>",
                rust_ty(types, &pair[0], ret),
                rust_ty(types, &pair[1], ret)
            ),
            _ => unreachable!("a map's items are pairs"),
        },
        Ty::Array(item, n) => format!("[{}; {n}]", rust_ty(types, item, ret)),
        Ty::Option(item) => format!("Option<{}>", rust_ty(types, item, ret)),
        Ty::Result(a, b) => format!(
            "Result<{}, {}>",
            rust_ty(types, a, ret),
            rust_ty(types, b, ret)
        ),
        Ty::Tuple(items) => format!(
            "({},)",
            items
                .iter()
                .map(|i| rust_ty(types, i, ret))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Ty::Ref(inner, true) => format!("&mut {}", rust_ty(types, inner, ret)),
        Ty::Ref(inner, false) => format!("&{}", rust_ty(types, inner, ret)),
        Ty::Boxed(inner) => format!("Box<{}>", rust_ty(types, inner, ret)),
        Ty::Shared(inner) => format!("std::sync::Arc<{}>", rust_ty(types, inner, ret)),
        Ty::Named(def) => types.defs[*def].rust.clone(),
        Ty::Dyn(name, mutable) => {
            // A returned shared one is the guest's unit, for any borrow; a mutable one, being
            // invariant, keeps the borrow's own lifetime.
            let lifetime = if ret && !mutable { "'static " } else { "" };
            let m = if *mutable { "mut " } else { "" };
            format!("&{lifetime}{m}dyn {}", trait_path(name))
        }
        Ty::StrPairVisitor => "&mut dyn FnMut(&str, &str)".into(),
    }
}

pub(super) fn trait_path(owner: &str) -> String {
    if owner == super::ERASED {
        return "std::any::Any + Send + Sync".into();
    }
    // Every name in it is `mod_api`'s, but the prelude's (`ResourceHandler<ItemResource>`,
    // `EntityCapabilityProvider<dyn EnergyHandler, Option<Direction>>`).
    struct Qualify;
    impl syn::visit_mut::VisitMut for Qualify {
        fn visit_path_mut(&mut self, path: &mut syn::Path) {
            syn::visit_mut::visit_path_mut(self, path);
            let outside = ["Option", "Vec", "Box", "String", "Result", "crate", "std"];
            if path.leading_colon.is_none()
                && !outside.contains(&path.segments[0].ident.to_string().as_str())
            {
                path.segments.insert(0, syn::parse_quote!(crate));
            }
            if path.segments.len() == 4
                && path.segments[0].ident == "crate"
                && path.segments[1].ident == "host"
            {
                let name = path.segments.last().unwrap().clone();
                *path = syn::parse_quote!(crate::prelude::#name);
            } else if path.segments.len() == 3
                && path.segments[0].ident == "crate"
                && path.segments[1].ident == "parts"
            {
                let name = path.segments.last().unwrap().clone();
                *path = syn::parse_quote!(crate::#name);
            }
        }
    }
    let owner = super::imports()
        .iter()
        .copied()
        .find(|candidate| candidate.rsplit("::").next() == Some(owner))
        .unwrap_or(owner);
    let mut path: syn::Path = syn::parse_str(owner).expect("an owner is a path");
    syn::visit_mut::VisitMut::visit_path_mut(&mut Qualify, &mut path);
    super::ty::written(&path)
}

/// A method's Rust signature, its arguments named `p0…`.
pub(super) fn rust_sig(types: &Types<'_>, method: &Method) -> String {
    let mut params = Vec::new();
    match method.receiver {
        Some(true) => params.push("&mut self".to_string()),
        Some(false) => params.push("&self".to_string()),
        None => {}
    }
    for (i, (_, ty)) in method.params.iter().enumerate() {
        params.push(format!("p{i}: {}", rust_ty(types, ty, false)));
    }
    let ret = match &method.ret {
        Ty::Unit => String::new(),
        ty => format!(" -> {}", rust_ty(types, ty, true)),
    };
    format!("fn {}({}){ret}", method.name, params.join(", "))
}

/// The ids of every imported method, in the order they are generated: the table both sides
/// share, so an id is never sent as a name.
pub(super) fn imports(methods: &[Method]) -> Vec<&Method> {
    methods
        .iter()
        .filter(|m| !exports().contains(&m.owner))
        .collect()
}

pub(super) fn held_methods(methods: &[Method]) -> Vec<&Method> {
    methods.iter().filter(|m| super::held(m.owner)).collect()
}

// Append media after BOTH original host calls and held-object calls. New host
// calls outside that set are appended after media, and later additions after
// those, so their ids do not move any existing entry. The guest proxies and
// host dispatch must enumerate this exact same list.
/// The imported host calls of the frozen NCLR wire contract (87f37a port), in their
/// original numeric order. Upstream 2da1c007 added new host calls in between these;
/// keeping the frozen calls first preserves every existing numeric import id. Calls
/// added upstream after the freeze are appended after these, in their own order.
const FROZEN_IMPORTS: &[(&str, &str)] = &[
    ("Host", "block_entity"),
    ("Host", "block_entity_identity"),
    ("Host", "lit_block_name"),
    ("Host", "fluid_key"),
    ("Host", "block_state_id"),
    ("Host", "block_state_string"),
    ("Host", "block_state_default"),
    ("Host", "block_state_from_id"),
    ("Host", "item_crafting_remainder"),
    ("Host", "block_item"),
    ("Host", "item_block"),
    ("Host", "block_collision"),
    ("Host", "dist"),
    ("Host", "game_version"),
    ("Host", "server_data_version"),
    ("Host", "horizon_version"),
    ("Host", "on"),
    ("Host", "setting"),
    ("Host", "set_setting"),
    ("Host", "config_files"),
    ("Host", "data_files"),
    ("Host", "dimension"),
    ("Host", "server_has_time"),
    ("Host", "entity"),
    ("Host", "entity_residency"),
    ("Host", "level"),
    ("Host", "cauldron_content_for_block"),
    ("Host", "cauldron_content_for_fluid"),
    ("Host", "cauldron_level"),
    ("Host", "http_start"),
    ("Host", "http_poll"),
    ("Host", "http_cancel"),
    ("Host", "item_entity"),
    ("Host", "max_stack_size"),
    ("Host", "max_damage"),
    ("Host", "item_key"),
    ("Host", "item_default_component"),
    ("Host", "item_burn_time"),
    ("Host", "item_compost_chance"),
    ("Host", "enchantments_compatible"),
    ("Host", "entity_type_in_tag"),
    ("Host", "item_from_snbt"),
    ("Host", "biome_key"),
    ("Host", "game_event_key"),
    ("Host", "block_key"),
    ("Host", "effect_key"),
    ("Host", "registry_entry"),
    ("Host", "registry_entries"),
    ("Host", "registry_entry_in_tag"),
    ("Host", "block_keys"),
    ("Host", "item_keys"),
    ("Host", "entity_type_keys"),
    ("Host", "menu_keys"),
    ("Host", "enchantment_keys"),
    ("Host", "registry_protocol_id"),
    ("Host", "is_loaded"),
    ("Host", "chunk"),
    ("Host", "living"),
    ("Host", "math_profile"),
    ("Host", "merchant"),
    ("Host", "mob"),
    ("Host", "attachment_query"),
    ("Host", "attachments"),
    ("Host", "check_payload_token"),
    ("Host", "item_cooldown_group"),
    ("Host", "player"),
    ("Host", "mod_recipe_property_contains"),
    ("Host", "recipes_of_type"),
    ("Host", "recipe_ingredient"),
    ("Host", "recipe_result"),
    ("Host", "known_recipes"),
    ("Host", "recipe_book_category"),
    ("Host", "crafting_recipe_kinds"),
    ("Host", "recipe_serializers"),
    ("Host", "resource"),
    ("Host", "unresolved_fluid_id"),
    ("Host", "block_in_tag"),
    ("Host", "state_outline"),
    ("Host", "state_fluid_state"),
    ("Host", "fluid_in_tag"),
    ("Host", "fluid_is_same"),
    ("Host", "fluid_bucket"),
    ("Host", "fluid_pickup_sound"),
    ("Host", "fluid_empty_sound"),
    ("Host", "text_from_json"),
    ("Host", "text_from_legacy"),
    ("ServerHost", "advancement"),
    ("ServerHost", "grant_advancement_criterion"),
    ("ServerHost", "block_entity_sync"),
    ("ServerHost", "set_block_property"),
    ("ServerHost", "set_block_property_with"),
    ("ServerHost", "boss_bar"),
    ("ServerHost", "boss_bars"),
    ("ServerHost", "create_boss_bar"),
    ("ServerHost", "game_tests_enabled"),
    ("ServerHost", "tick_stats"),
    ("ServerHost", "tick_times"),
    ("ServerHost", "server_view_distance"),
    ("ServerHost", "server_simulation_distance"),
    ("ServerHost", "server_set_view_distance"),
    ("ServerHost", "server_set_simulation_distance"),
    ("ServerHost", "set_tick_rate"),
    ("ServerHost", "world_data_files"),
    ("ServerHost", "game_rules"),
    ("ServerHost", "game_rule"),
    ("ServerHost", "reload_resources"),
    ("ServerHost", "display"),
    ("ServerHost", "entity_by_uuid"),
    ("ServerHost", "summon"),
    ("ServerHost", "set_experience_orb"),
    ("ServerHost", "experience_orbs"),
    ("ServerHost", "spawn_falling_block"),
    ("ServerHost", "dispense_default"),
    ("ServerHost", "scratch_stack"),
    ("ServerHost", "scratch_take"),
    ("ServerHost", "scratch_slots"),
    ("ServerHost", "scratch_take_slots"),
    ("ServerHost", "dispense_with_remainder"),
    ("ServerHost", "open_menu"),
    ("ServerHost", "menu"),
    ("ServerHost", "close_menu"),
    ("ServerHost", "menu_set_items"),
    ("ServerHost", "minecart"),
    ("ServerHost", "kill_mob"),
    ("ServerHost", "dragon"),
    ("ServerHost", "attachment_validate_write"),
    ("ServerHost", "transaction_open"),
    ("ServerHost", "transaction_close"),
    ("ServerHost", "transaction_lifecycle"),
    ("ServerHost", "transaction_current"),
    ("ServerHost", "transaction_depth"),
    ("ServerHost", "schedule_task"),
    ("ServerHost", "cancel_task"),
    ("ServerHost", "open_menu_type"),
    ("ServerHost", "fake_player"),
    ("ServerHost", "server_max_players"),
    ("ServerHost", "server_set_max_players"),
    ("ServerHost", "player_equipment_slot"),
    ("ServerHost", "player_set_equipment_slot"),
    ("ServerHost", "spawn_projectile_from_rotation"),
    ("ServerHost", "projectile"),
    ("ServerHost", "fishing_hook"),
    ("ServerHost", "edit_blocks"),
    ("ServerHost", "upgrade_block_entity_nbt"),
    ("ServerHost", "upgrade_entity_nbt"),
    ("ServerHost", "surface_heights"),
    ("ServerHost", "read_columns"),
    ("ServerHost", "terrain_surface"),
    ("ServerHost", "structure_template"),
    ("ClientHost", "claim_items"),
    ("ClientHost", "poll"),
    ("ClientHost", "cursor"),
    ("ClientHost", "mod_key"),
    ("ClientHost", "is_down"),
    ("ClientHost", "consume_click"),
    ("ClientHost", "playing"),
    ("ClientHost", "mapping"),
    ("ClientHost", "set_mapping_down"),
    ("ClientHost", "click_mapping"),
    ("ClientHost", "millis"),
    ("ClientHost", "modifiers"),
    ("ClientHost", "clipboard_text"),
    ("ClientHost", "set_clipboard_text"),
    ("ClientHost", "narrate"),
    ("ClientHost", "input_options"),
    ("ClientHost", "graphics_options"),
    ("ClientHost", "gui_options"),
    ("ClientHost", "gui_scale"),
    ("ClientHost", "chat_options"),
    ("ClientHost", "audio_options"),
    ("ClientHost", "instance_group_write"),
    ("ClientHost", "instance_group_set_len"),
    ("ClientHost", "instance_group_set_transform"),
    ("ClientHost", "instance_group_destroy"),
    ("ClientHost", "refresh_render_visibility"),
    ("ClientHost", "refresh_biome_colors"),
    ("ClientHost", "mod_image"),
    ("ClientHost", "mod_image_patch"),
    ("ClientHost", "block_tint_color"),
    ("ClientHost", "block_sprites"),
    ("ClientHost", "texture_sprites"),
    ("ClientHost", "block_models"),
    ("ClientHost", "gui_sprite"),
    ("ClientHost", "block_sprites_version"),
    ("ClientHost", "text_string"),
    ("ClientHost", "text_visual_order"),
    ("ClientHost", "text_width"),
    ("ClientHost", "text_split"),
    ("ClientHost", "hud_mode"),
    ("ClientHost", "set_hud_mode"),
    ("ClientHost", "camera_type"),
    ("ClientHost", "set_camera_type"),
    ("ClientHost", "is_paused"),
    ("ClientHost", "clock"),
    ("ClientHost", "raycast"),
    ("ClientHost", "view_hit"),
    ("ClientHost", "camera"),
    ("ClientHost", "project"),
    ("ClientHost", "local_item_use"),
    ("ClientHost", "set_local_rotation"),
    ("ClientHost", "camera_entity"),
    ("ClientHost", "client_surface_heights"),
    ("ClientHost", "client_column_map_colors"),
    ("ClientHost", "client_block_states"),
    ("ClientHost", "client_read_columns"),
    ("ClientHost", "hook_budget_remaining"),
    ("ClientHost", "client_player_skin"),
    ("ClientHost", "client_set_player_skin"),
    ("ClientHost", "client_clear_player_skin"),
    ("ClientHost", "client_set_player_cape"),
    ("ClientHost", "client_clear_player_cape"),
    ("ClientHost", "block_entity_openness"),
    ("ClientHost", "set_camera_entity"),
    ("ClientHost", "crosshair_target"),
    ("ClientHost", "targeting"),
    ("ClientHost", "set_targeting"),
    ("ClientHost", "translate"),
    ("ClientHost", "setting_bool"),
    ("ClientHost", "setting_choice"),
    ("ClientHost", "setting_f64"),
    ("ClientHost", "setting_color"),
    ("ClientHost", "fluid_name"),
    ("ClientHost", "bake_layer"),
    ("ClientHost", "muffle_sounds"),
    ("ClientHost", "flame_particle"),
    ("ClientHost", "play_local_sound"),
    ("ClientHost", "particle_count"),
    ("ClientHost", "clear_particles"),
    ("ClientHost", "add_particle"),
    ("ClientHost", "create_fireworks"),
    ("ClientHost", "sound_events"),
    ("ClientHost", "audio_devices"),
    ("ClientHost", "audio_device"),
    ("ClientHost", "item_particle_options"),
    ("ClientHost", "give"),
    ("ClientHost", "hover_name"),
    ("ClientHost", "enchantments"),
    ("ClientHost", "enchantment_min_cost"),
    ("ClientHost", "enchantment_supports"),
    ("ClientHost", "local_player"),
    ("ClientHost", "open_chat"),
    ("ClientHost", "chat_line"),
    ("ClientHost", "send_chat"),
    ("ClientHost", "send_packet"),
    ("ClientHost", "disconnect"),
    ("ClientHost", "send_payload_to_server"),
    ("ClientHost", "push_player"),
    ("ClientHost", "select_hotbar_slot"),
    ("ClientHost", "set_collision_exclusions"),
    ("ClientHost", "cross_passage"),
    ("ClientHost", "last_passage_refusal"),
    ("ClientHost", "client_equipment_slot"),
    ("ClientHost", "panel_items"),
    ("ClientHost", "panel_style"),
    ("ClientHost", "place_recipe"),
    ("ClientHost", "transfer_recipe"),
    ("ClientHost", "transfer_recipe_id"),
    ("ClientHost", "transfer_recipe_check"),
    ("ClientHost", "recipe_book_ids"),
    ("ClientHost", "preset_editor"),
    ("ClientHost", "preset_editor_dimensions"),
    ("ClientHost", "set_preset_editor_dimensions"),
    ("ClientHost", "screen_pos"),
    ("ClientHost", "screen_extra_data"),
    ("ClientHost", "screen_exclusion"),
    ("ClientHost", "screen_hovered_item"),
    ("ClientHost", "apply_screen_blur"),
    ("ClientHost", "menu_blur_radius"),
    ("ClientHost", "mod_screen_open"),
    ("ClientHost", "mod_screen_close"),
    ("ClientHost", "close_screen"),
    ("ClientHost", "open_inventory"),
    ("ClientHost", "sign_editor"),
    ("ClientHost", "mod_screen"),
    ("ClientHost", "screen_title"),
    ("ClientHost", "window_focused"),
    ("ClientHost", "observed_screen_id"),
    ("ClientHost", "is_key_down"),
    ("Backend", "block_entity_kind"),
    ("Backend", "block_entity_position"),
    ("Backend", "block_entity_level"),
    ("Backend", "block_entity_data"),
    ("Backend", "block_entity_lock"),
    ("Backend", "block_entity_name"),
    ("Backend", "block_entity_viewers"),
    ("Backend", "block_entity_data_slots"),
    ("Backend", "block_entity_item_slot"),
    ("Backend", "block_metadata_name"),
    ("Backend", "block_metadata_property"),
    ("Backend", "block_metadata_with"),
    ("Backend", "block_metadata_of"),
    ("Backend", "block_state_replaceable"),
    ("Backend", "block_state_destroy_speed"),
    ("Backend", "block_state_explosion_resistance"),
    ("Backend", "block_state_sound"),
    ("Backend", "block_state_has_block_entity"),
    ("Backend", "block_state_map_color"),
    ("Backend", "block_states_of"),
    ("Backend", "block_state_definition"),
    ("Backend", "block_state_matches"),
    ("Backend", "fluid_state_definition"),
    ("Backend", "fluid_type_properties"),
    ("Backend", "fluid_legacy_block"),
    ("Backend", "fluid_state_validate"),
    ("Backend", "boss_bar_id"),
    ("Backend", "boss_bar_name"),
    ("Backend", "boss_bar_color"),
    ("Backend", "boss_bar_overlay"),
    ("Backend", "boss_bar_darken_screen"),
    ("Backend", "boss_bar_play_boss_music"),
    ("Backend", "boss_bar_create_world_fog"),
    ("Backend", "boss_bar_value"),
    ("Backend", "boss_bar_max"),
    ("Backend", "boss_bar_visible"),
    ("Backend", "boss_bar_players"),
    ("Backend", "data_map_value"),
    ("Backend", "data_map_entries"),
    ("Backend", "display_kind"),
    ("Backend", "display_transformation"),
    ("Backend", "display_billboard"),
    ("Backend", "display_brightness"),
    ("Backend", "display_view_range"),
    ("Backend", "display_shadow_radius"),
    ("Backend", "display_shadow_strength"),
    ("Backend", "display_width"),
    ("Backend", "display_height"),
    ("Backend", "display_glow_color_override"),
    ("Backend", "display_interpolation_duration"),
    ("Backend", "display_start_interpolation"),
    ("Backend", "display_teleport_duration"),
    ("Backend", "display_text"),
    ("Backend", "display_line_width"),
    ("Backend", "display_background"),
    ("Backend", "display_text_opacity"),
    ("Backend", "display_text_shadow"),
    ("Backend", "display_see_through"),
    ("Backend", "display_default_background"),
    ("Backend", "display_alignment"),
    ("Backend", "display_block_state"),
    ("Backend", "display_item"),
    ("Backend", "display_item_context"),
    ("Backend", "sound_state"),
    ("Backend", "sound_stop"),
    ("Backend", "sound_fade"),
    ("Backend", "entity_tags"),
    ("Backend", "entity_name"),
    ("Backend", "entity_custom_name_visible"),
    ("Backend", "entity_classification"),
    ("Backend", "entity_added_to_level"),
    ("Backend", "entity_position"),
    ("Backend", "entity_block_position"),
    ("Backend", "entity_rotation"),
    ("Backend", "entity_kind"),
    ("Backend", "entity_level"),
    ("Backend", "entity_permanently_invulnerable"),
    ("Backend", "entity_invulnerable_time"),
    ("Backend", "entity_damage_cooldown_time"),
    ("Backend", "entity_invulnerable_to_damage"),
    ("Backend", "entity_entities_team_damage_allowed"),
    ("Backend", "entity_invulnerable_to_piercing_weapon"),
    ("Backend", "entity_velocity"),
    ("Backend", "entity_on_ground"),
    ("Backend", "entity_bounding_box"),
    ("Backend", "entity_eye_height"),
    ("Backend", "entity_eye_position"),
    ("Backend", "entity_view_vector"),
    ("Backend", "entity_up_vector"),
    ("Backend", "entity_on_block"),
    ("Backend", "entity_pick"),
    ("Backend", "entity_is_multipart"),
    ("Backend", "entity_parts"),
    ("Backend", "entity_distance_to_sqr"),
    ("Backend", "entity_head_yaw"),
    ("Backend", "entity_direction"),
    ("Backend", "entity_dimensions"),
    ("Backend", "entity_no_physics"),
    ("Backend", "entity_vehicle"),
    ("Backend", "entity_is_passenger"),
    ("Backend", "entity_root_vehicle"),
    ("Backend", "entity_passengers"),
    ("Backend", "entity_is_vehicle"),
    ("Backend", "entity_indirect_passengers"),
    ("Backend", "entity_controlling_passenger"),
    ("Backend", "entity_is_passenger_of_same_vehicle"),
    ("Backend", "entity_dismount_location"),
    ("Backend", "entity_leash_holder"),
    ("Backend", "entity_sound_source"),
    ("Backend", "entity_spectator"),
    ("Backend", "entity_is_shift_key_down"),
    ("Backend", "entity_is_crouching"),
    ("Backend", "entity_is_sprinting"),
    ("Backend", "entity_fluid_heights"),
    ("Backend", "entity_eye_fluid"),
    ("Backend", "entity_is_in_water"),
    ("Backend", "entity_is_in_lava"),
    ("Backend", "entity_fire_immune"),
    ("Backend", "entity_fire_ticks"),
    ("Backend", "entity_portal_cooldown"),
    ("Backend", "entity_air_supply"),
    ("Backend", "entity_max_air_supply"),
    ("Backend", "entity_is_silent"),
    ("Backend", "entity_glowing"),
    ("Backend", "entity_no_gravity"),
    ("Backend", "entity_ticks_frozen"),
    ("Backend", "entity_tick_count"),
    ("Backend", "entity_is_invisible"),
    ("Backend", "entity_pose"),
    ("Backend", "entity_frame_item"),
    ("Backend", "energy_amount"),
    ("Backend", "energy_capacity"),
    ("Backend", "fluid_tank_count"),
    ("Backend", "fluid_tank"),
    ("Backend", "fluid_tank_capacity"),
    ("Backend", "item_entity_stack"),
    ("Backend", "item_entity_pickup_delay"),
    ("Backend", "item_entity_age"),
    ("Backend", "item_entity_target"),
    ("Backend", "item_entity_owner"),
    ("Backend", "item_resource_damageable"),
    ("Backend", "item_resource_foil"),
    ("Backend", "item_resource_repairable"),
    ("Backend", "item_resource_use_duration"),
    ("Backend", "item_resource_creator_mod_id"),
    ("Backend", "item_resource_bar"),
    ("Backend", "item_resource_entity_attack_range"),
    ("Backend", "item_resource_damage_source"),
    ("Backend", "item_resource_can_be_hurt_by"),
    ("Backend", "item_resource_attack_damage_bonus"),
    ("Backend", "item_resource_tooltip"),
    ("Backend", "container_size"),
    ("Backend", "container_stack"),
    ("Backend", "container_capacity"),
    ("Backend", "container_kind_amount"),
    ("Backend", "container_kind_space"),
    ("Backend", "container_listing"),
    ("Backend", "item_has_enchantment_effect"),
    ("Backend", "item_equippable_slot"),
    ("Backend", "item_container_slots"),
    ("Backend", "item_container_insert"),
    ("Backend", "item_container_extract"),
    ("Backend", "item_container_insert_slot"),
    ("Backend", "item_container_capacity"),
    ("Backend", "item_bundle_slots"),
    ("Backend", "item_bundle_capacity"),
    ("Backend", "item_bundle_insert_slot"),
    ("Backend", "item_bundle_extract"),
    ("Backend", "entity_container_size"),
    ("Backend", "entity_automation_size"),
    ("Backend", "entity_equipment_size"),
    ("Backend", "biome_key_id"),
    ("Backend", "game_event_key_id"),
    ("Backend", "block_key_id"),
    ("Backend", "item_key_id"),
    ("Backend", "effect_key_id"),
    ("Backend", "effect_category"),
    ("Backend", "fluid_key_id"),
    ("Backend", "block_entity_type_key_id"),
    ("Backend", "entity_type_key_id"),
    ("Backend", "menu_key_id"),
    ("Backend", "enchantment_key_id"),
    ("Backend", "level_has_water_ticket"),
    ("Backend", "level_find_closest_biome"),
    ("Backend", "level_find_nearest_structure"),
    ("Backend", "level_loaded_structure_starts"),
    ("Backend", "level_get_sky_darken"),
    ("Backend", "level_block_floor_height"),
    ("Backend", "level_biome_at"),
    ("Backend", "level_datapack_entries"),
    ("Backend", "level_datapack_handle"),
    ("Backend", "level_datapack_read"),
    ("Backend", "level_block_break_speed"),
    ("Backend", "level_client_biome"),
    ("Backend", "level_biome_spawners"),
    ("Backend", "level_biome_effects"),
    ("Backend", "level_biome_in_tag"),
    ("Backend", "level_biome_properties"),
    ("Backend", "level_logical_height"),
    ("Backend", "level_world_border"),
    ("Backend", "dimension_key_id"),
    ("Backend", "level_chunk_ref"),
    ("Backend", "chunk_forced"),
    ("Backend", "level_forced_chunks"),
    ("Backend", "level_mod_forced_chunks"),
    ("Backend", "chunk_loaded"),
    ("Backend", "chunk_status"),
    ("Backend", "chunk_is_slime_chunk"),
    ("Backend", "chunk_watchers"),
    ("Backend", "level_recipe_for"),
    ("Backend", "level_all_entities"),
    ("Backend", "level_entities_in"),
    ("Backend", "level_online_players"),
    ("Backend", "level_block_state"),
    ("Backend", "level_block_transform"),
    ("Backend", "level_block"),
    ("Backend", "level_block_property"),
    ("Backend", "level_in_place"),
    ("Backend", "level_is_loaded"),
    ("Backend", "level_brightness"),
    ("Backend", "level_height"),
    ("Backend", "level_in_world_bounds"),
    ("Backend", "level_in_spawnable_bounds"),
    ("Backend", "level_entity_ticking"),
    ("Backend", "level_should_tick_blocks_at"),
    ("Backend", "level_game_time"),
    ("Backend", "level_day_time"),
    ("Backend", "level_clock_time"),
    ("Backend", "level_clock_marker_time"),
    ("Backend", "level_fluid_flow"),
    ("Backend", "level_block_shape"),
    ("Backend", "level_clip"),
    ("Backend", "level_block_face_sturdy"),
    ("Backend", "level_signal"),
    ("Backend", "level_direct_signal"),
    ("Backend", "level_direct_signal_to"),
    ("Backend", "level_best_neighbor_signal"),
    ("Backend", "level_has_neighbor_signal"),
    ("Backend", "level_dimension_shape"),
    ("Backend", "level_dimension_type"),
    ("Backend", "level_sea_level"),
    ("Backend", "level_seed"),
    ("Backend", "level_difficulty"),
    ("Backend", "level_local_difficulty"),
    ("Backend", "level_game_rule_bool"),
    ("Backend", "level_game_rule_int"),
    ("Backend", "level_game_rule"),
    ("Backend", "level_game_rules"),
    ("Backend", "level_weather"),
    ("Backend", "level_is_raining"),
    ("Backend", "level_is_raining_at"),
    ("Backend", "level_enabled_features"),
    ("Backend", "level_is_thundering"),
    ("Backend", "level_random"),
    ("Backend", "level_raid"),
    ("Backend", "level_raid_at"),
    ("Backend", "level_raids"),
    ("Backend", "level_fluid_state"),
    ("Backend", "level_loaded_chunks"),
    ("Backend", "level_collision_boxes"),
    ("Backend", "level_respawn_data"),
    ("Backend", "level_map_data"),
    ("Backend", "level_can_see_sky"),
    ("Backend", "level_line_of_sight"),
    ("Backend", "level_has_collisions"),
    ("Backend", "level_fluid_shape"),
    ("Backend", "level_fluid_tick_delay"),
    ("Backend", "level_fluid_height"),
    ("Backend", "level_fluid_height_for_camera"),
    ("Backend", "level_fluid_can_be_replaced_with"),
    ("Backend", "level_ray_trace_entities"),
    ("Backend", "level_spawn_limits"),
    ("Backend", "level_spawn_flags"),
    ("Backend", "level_can_spawn_entities_in_chunk"),
    ("Backend", "level_capability_generation"),
    ("Backend", "living_effect"),
    ("Backend", "living_effects"),
    ("Backend", "living_potion_affected"),
    ("Backend", "living_gliding_ticks"),
    ("Backend", "living_is_gliding"),
    ("Backend", "living_is_sleeping"),
    ("Backend", "living_sleeping_pos"),
    ("Backend", "living_is_jumping"),
    ("Backend", "living_is_climbing"),
    ("Backend", "living_baby"),
    ("Backend", "living_health"),
    ("Backend", "living_absorption"),
    ("Backend", "living_max_health"),
    ("Backend", "living_alive"),
    ("Backend", "living_kill_credit"),
    ("Backend", "living_last_attacker"),
    ("Backend", "living_has_line_of_sight"),
    ("Backend", "living_attribute_value"),
    ("Backend", "living_attribute_base"),
    ("Backend", "living_attributes"),
    ("Backend", "living_attribute_modifiers"),
    ("Backend", "living_equipment"),
    ("Backend", "living_hand_item"),
    ("Backend", "living_weapon_item"),
    ("Backend", "living_is_tamed"),
    ("Backend", "living_owner"),
    ("Backend", "living_item_use_remaining"),
    ("Backend", "living_used_item_hand"),
    ("Backend", "living_is_blocking"),
    ("Backend", "living_dimensions_for_pose"),
    ("Backend", "living_can_use_portal"),
    ("Backend", "living_in_melee_range"),
    ("Backend", "living_can_freeze"),
    ("Backend", "living_can_breathe_underwater"),
    ("Backend", "living_bed_orientation"),
    ("Backend", "living_effect_blend_factor"),
    ("Backend", "menu_container_id"),
    ("Backend", "menu_kind"),
    ("Backend", "menu_slot_count"),
    ("Backend", "menu_slot"),
    ("Backend", "menu_carried"),
    ("Backend", "menu_slot_backing"),
    ("Backend", "menu_slot_holds"),
    ("Backend", "menu_slot_gives"),
    ("Backend", "menu_slot_boxes"),
    ("Backend", "menu_slot_kinds"),
    ("Backend", "merchant_offers"),
    ("Backend", "merchant_trading_player"),
    ("Backend", "merchant_profession"),
    ("Backend", "merchant_level"),
    ("Backend", "merchant_villager_type"),
    ("Backend", "merchant_xp"),
    ("Backend", "minecart_push"),
    ("Backend", "minecart_kind"),
    ("Backend", "minecart_max_speed"),
    ("Backend", "minecart_is_on_rails"),
    ("Backend", "minecart_flipped"),
    ("Backend", "minecart_damage"),
    ("Backend", "minecart_hurt_time"),
    ("Backend", "minecart_custom_display_block"),
    ("Backend", "minecart_display_offset"),
    ("Backend", "minecart_fuel"),
    ("Backend", "minecart_fuse"),
    ("Backend", "minecart_hopper_enabled"),
    ("Backend", "minecart_command"),
    ("Backend", "dragon_phase"),
    ("Backend", "dragon_alive_crystals"),
    ("Backend", "dragon_previously_killed"),
    ("Backend", "mob_goals"),
    ("Backend", "mob_target_goals"),
    ("Backend", "mob_is_done"),
    ("Backend", "mob_navigation_speed"),
    ("Backend", "mob_can_open_doors"),
    ("Backend", "mob_can_pass_doors"),
    ("Backend", "mob_can_float"),
    ("Backend", "mob_wanted_position"),
    ("Backend", "mob_speed_modifier"),
    ("Backend", "mob_pathfinding_malus"),
    ("Backend", "mob_can_use_portal"),
    ("Backend", "mob_target"),
    ("Backend", "mob_is_aggressive"),
    ("Backend", "mob_persistence_required"),
    ("Backend", "mob_requires_custom_persistence"),
    ("Backend", "mob_no_ai"),
    ("Backend", "mob_ai_paused"),
    ("Backend", "mob_restrict_center"),
    ("Backend", "mob_restrict_radius"),
    ("Backend", "mob_has_restriction"),
    ("Backend", "mob_is_within_restriction"),
    ("Backend", "mob_left_handed"),
    ("Backend", "mob_can_pick_up_loot"),
    ("Backend", "mob_no_action_time"),
    ("Backend", "mob_raid"),
    ("Backend", "unspawned_mob_kind"),
    ("Backend", "unspawned_mob_position"),
    ("Backend", "unspawned_mob_equipment"),
    ("Backend", "unspawned_mob_attribute_base"),
    ("Backend", "unspawned_mob_attribute_value"),
    ("Backend", "unspawned_mob_tags"),
    ("Backend", "unspawned_mob_custom_name"),
    ("Backend", "original_player_uuid"),
    ("Backend", "original_player_position"),
    ("Backend", "original_player_dimension"),
    ("Backend", "original_player_level"),
    ("Backend", "original_player_inventory_slot"),
    ("Backend", "original_player_health"),
    ("Backend", "original_player_experience"),
    ("Backend", "original_player_effects"),
    ("Backend", "player_recipe_book_settings"),
    ("Backend", "player_address"),
    ("Backend", "player_name"),
    ("Backend", "player_profile"),
    ("Backend", "player_level"),
    ("Backend", "player_dimension"),
    ("Backend", "player_selected_slot"),
    ("Backend", "player_container_menu"),
    ("Backend", "player_item_cooldowns"),
    ("Backend", "player_has_item_cooldown"),
    ("Backend", "player_item_cooldown_percent"),
    ("Backend", "player_attack_strength_scale"),
    ("Backend", "player_exp_cooldown"),
    ("Backend", "player_last_death_location"),
    ("Backend", "player_needs_food"),
    ("Backend", "player_has_enough_food"),
    ("Backend", "player_can_eat"),
    ("Backend", "player_experience"),
    ("Backend", "player_xp_needed_for_next_level"),
    ("Backend", "player_permission_level"),
    ("Backend", "player_has_infinite_materials"),
    ("Backend", "player_can_use_game_master_blocks"),
    ("Backend", "player_previous_game_mode"),
    ("Backend", "player_is_secondary_use_active"),
    ("Backend", "player_is_fake"),
    ("Backend", "player_may_use_item_at"),
    ("Backend", "player_can_harm"),
    ("Backend", "player_respawn_config"),
    ("Backend", "player_text_filtering"),
    ("Backend", "player_sleep_ignored"),
    ("Backend", "player_counts_for_sleep"),
    ("Backend", "player_sleep_timer"),
    ("Backend", "player_inventory"),
    ("Backend", "player_inventory_slots"),
    ("Backend", "player_ender_chest"),
    ("Backend", "player_persistent_data"),
    ("Backend", "player_game_mode"),
    ("Backend", "player_is_creative"),
    ("Backend", "player_is_spectator"),
    ("Backend", "player_may_build"),
    ("Backend", "player_food"),
    ("Backend", "player_abilities"),
    ("Backend", "player_may_fly"),
    ("Backend", "player_within_entity_reach"),
    ("Backend", "player_stat"),
    ("Backend", "player_has_discovered_recipe"),
    ("Backend", "player_discovered_recipes"),
    ("Backend", "player_client_brand"),
    ("Backend", "player_announced_channels"),
    ("Backend", "player_sees"),
    ("Backend", "player_synced_recipe_book_settings"),
    ("Backend", "player_block_breaking"),
    ("Backend", "player_ambient_mood"),
    ("Backend", "projectile_owner"),
    ("Backend", "projectile_pickup"),
    ("Backend", "projectile_pierce_level"),
    ("Backend", "projectile_base_damage"),
    ("Backend", "projectile_critical"),
    ("Backend", "fishing_hook_player_owner"),
    ("Backend", "fishing_hook_hooked_in"),
    ("Backend", "fishing_hook_open_water"),
    ("Backend", "raid_center"),
    ("Backend", "raid_omen_level"),
    ("Backend", "raid_groups_spawned"),
    ("Backend", "raid_num_groups"),
    ("Backend", "raid_has_bonus_wave"),
    ("Backend", "raid_is_started"),
    ("Backend", "raid_is_active"),
    ("Backend", "raid_status"),
    ("Backend", "raid_total_health"),
    ("Backend", "raid_living_health"),
    ("Backend", "raid_bar_progress"),
    ("Backend", "raid_raiders"),
    ("Backend", "raid_wave_raiders"),
    ("Backend", "raid_heroes"),
    ("Backend", "recipe_ingredient_item_keys"),
    ("Backend", "recipe_ingredient_test"),
    ("BackendMut", "block_entity_set_lock"),
    ("BackendMut", "block_entity_merge_data"),
    ("BackendMut", "block_entity_replace_data"),
    ("BackendMut", "block_entity_set_changed"),
    ("BackendMut", "block_entity_set_name"),
    ("BackendMut", "block_entity_set_data_slot"),
    ("BackendMut", "block_entity_set_data_slots"),
    ("BackendMut", "block_entity_set_item_slot"),
    ("BackendMut", "boss_bar_set_name"),
    ("BackendMut", "boss_bar_set_color"),
    ("BackendMut", "boss_bar_set_overlay"),
    ("BackendMut", "boss_bar_set_darken_screen"),
    ("BackendMut", "boss_bar_set_play_boss_music"),
    ("BackendMut", "boss_bar_set_create_world_fog"),
    ("BackendMut", "boss_bar_set_value"),
    ("BackendMut", "boss_bar_set_max"),
    ("BackendMut", "boss_bar_set_visible"),
    ("BackendMut", "boss_bar_add_player"),
    ("BackendMut", "boss_bar_remove_player"),
    ("BackendMut", "boss_bar_remove"),
    ("BackendMut", "display_set_transformation"),
    ("BackendMut", "display_set_billboard"),
    ("BackendMut", "display_set_brightness"),
    ("BackendMut", "display_set_view_range"),
    ("BackendMut", "display_set_shadow_radius"),
    ("BackendMut", "display_set_shadow_strength"),
    ("BackendMut", "display_set_width"),
    ("BackendMut", "display_set_height"),
    ("BackendMut", "display_set_glow_color_override"),
    ("BackendMut", "display_set_interpolation_duration"),
    ("BackendMut", "display_set_start_interpolation"),
    ("BackendMut", "display_set_teleport_duration"),
    ("BackendMut", "display_set_text"),
    ("BackendMut", "display_set_line_width"),
    ("BackendMut", "display_set_background"),
    ("BackendMut", "display_set_text_opacity"),
    ("BackendMut", "display_set_text_shadow"),
    ("BackendMut", "display_set_see_through"),
    ("BackendMut", "display_set_default_background"),
    ("BackendMut", "display_set_alignment"),
    ("BackendMut", "display_set_block_state"),
    ("BackendMut", "display_set_item"),
    ("BackendMut", "display_set_item_context"),
    ("BackendMut", "entity_nbt"),
    ("BackendMut", "entity_merge_nbt"),
    ("BackendMut", "entity_add_tag"),
    ("BackendMut", "entity_remove_tag"),
    ("BackendMut", "entity_set_custom_name"),
    ("BackendMut", "entity_set_custom_name_visible"),
    ("BackendMut", "entity_reset_fall_distance"),
    ("BackendMut", "entity_uuid"),
    ("BackendMut", "entity_set_invulnerable"),
    ("BackendMut", "entity_set_damage_cooldown_time"),
    ("BackendMut", "entity_set_invulnerable_time"),
    ("BackendMut", "entity_hurt"),
    ("BackendMut", "entity_set_velocity"),
    ("BackendMut", "entity_teleport_to"),
    ("BackendMut", "entity_teleport_to_level"),
    ("BackendMut", "entity_run_command"),
    ("BackendMut", "entity_run_command_with_output"),
    ("BackendMut", "entity_set_rotation"),
    ("BackendMut", "entity_set_head_yaw"),
    ("BackendMut", "entity_push"),
    ("BackendMut", "entity_set_collision_exclusions"),
    ("BackendMut", "entity_discard"),
    ("BackendMut", "entity_remove"),
    ("BackendMut", "entity_spawn_at_location"),
    ("BackendMut", "entity_start_riding"),
    ("BackendMut", "entity_stop_riding"),
    ("BackendMut", "entity_eject_passengers"),
    ("BackendMut", "entity_leash_to"),
    ("BackendMut", "entity_leash_to_knot"),
    ("BackendMut", "entity_detach_leash"),
    ("BackendMut", "entity_play_sound"),
    ("BackendMut", "entity_game_event"),
    ("BackendMut", "entity_broadcast_event"),
    ("BackendMut", "entity_set_remaining_fire_ticks"),
    ("BackendMut", "entity_clear_fire"),
    ("BackendMut", "entity_extinguish_fire"),
    ("BackendMut", "entity_set_air_supply"),
    ("BackendMut", "entity_set_silent"),
    ("BackendMut", "entity_set_glowing"),
    ("BackendMut", "entity_set_hanging_direction"),
    ("BackendMut", "entity_set_item_frame_rotation"),
    ("BackendMut", "entity_set_no_gravity"),
    ("BackendMut", "entity_set_no_physics"),
    ("BackendMut", "entity_set_ticks_frozen"),
    ("BackendMut", "entity_set_portal_cooldown"),
    ("BackendMut", "entity_set_invisible"),
    ("BackendMut", "entity_play_bound_sound"),
    ("BackendMut", "energy_insert"),
    ("BackendMut", "energy_extract"),
    ("BackendMut", "fluid_tank_insert"),
    ("BackendMut", "fluid_tank_extract"),
    ("BackendMut", "level_pickup_fluid"),
    ("BackendMut", "level_place_fluid"),
    ("BackendMut", "level_play_fluid_effects"),
    ("BackendMut", "item_entity_set_stack"),
    ("BackendMut", "item_entity_set_pickup_delay"),
    ("BackendMut", "item_entity_set_default_pickup_delay"),
    ("BackendMut", "item_entity_set_no_pickup_delay"),
    ("BackendMut", "item_entity_set_never_pickup"),
    ("BackendMut", "item_entity_set_target"),
    ("BackendMut", "container_set_stack_limit"),
    ("BackendMut", "item_resource_enchant_randomly"),
    ("BackendMut", "container_insert"),
    ("BackendMut", "container_extract"),
    ("BackendMut", "container_insert_kind"),
    ("BackendMut", "container_extract_kind"),
    ("BackendMut", "game_stack"),
    ("BackendMut", "game_insert"),
    ("BackendMut", "game_extract"),
    ("BackendMut", "drop_at"),
    ("BackendMut", "level_add_water_ticket"),
    ("BackendMut", "water_ticket_remove"),
    ("BackendMut", "level_spawn_mob"),
    ("BackendMut", "level_set_spawn_limits"),
    ("BackendMut", "level_set_spawn_flags"),
    ("BackendMut", "level_register_passage"),
    ("BackendMut", "level_remove_passage"),
    ("BackendMut", "chunk_set_forced"),
    ("BackendMut", "chunk_set_mod_forced"),
    ("BackendMut", "level_set_block"),
    ("BackendMut", "level_remove_block"),
    ("BackendMut", "level_check_light"),
    ("BackendMut", "level_invalidate_capabilities"),
    ("BackendMut", "level_destroy_block"),
    ("BackendMut", "level_set_respawn_data"),
    ("BackendMut", "level_set_clock_time"),
    ("BackendMut", "level_set_game_rule"),
    ("BackendMut", "level_set_map_data"),
    ("BackendMut", "level_block_tick"),
    ("BackendMut", "level_request_save"),
    ("BackendMut", "level_set_world_border_center"),
    ("BackendMut", "level_set_world_border_size"),
    ("BackendMut", "level_set_world_border_damage"),
    ("BackendMut", "level_set_world_border_warning"),
    ("BackendMut", "level_set_weather"),
    ("BackendMut", "level_set_weather_levels"),
    ("BackendMut", "level_block_random_tick"),
    ("BackendMut", "level_fluid_tick"),
    ("BackendMut", "level_lightning_target"),
    ("BackendMut", "level_block_drops"),
    ("BackendMut", "level_roll_loot"),
    ("BackendMut", "level_set_break_progress"),
    ("BackendMut", "level_send_block_updated"),
    ("BackendMut", "level_relight_chunks"),
    ("BackendMut", "chunk_resend"),
    ("BackendMut", "level_play_sound"),
    ("BackendMut", "level_send_particles"),
    ("BackendMut", "level_level_event"),
    ("BackendMut", "level_global_level_event"),
    ("BackendMut", "level_game_event"),
    ("BackendMut", "level_block_event"),
    ("BackendMut", "level_explode"),
    ("BackendMut", "level_explosion_resistance"),
    ("BackendMut", "level_explosion_resistances"),
    ("BackendMut", "level_explosion_destroy_blocks"),
    ("BackendMut", "level_strike_lightning"),
    ("BackendMut", "level_pop_resource"),
    ("BackendMut", "level_spawn_item"),
    ("BackendMut", "level_spawn_item_with_motion"),
    ("BackendMut", "level_award_experience"),
    ("BackendMut", "level_update_neighbors"),
    ("BackendMut", "level_neighbor_changed"),
    ("BackendMut", "level_set_random"),
    ("BackendMut", "level_bone_meal"),
    ("BackendMut", "level_set_biome"),
    ("BackendMut", "living_apply_consume_effect"),
    ("BackendMut", "living_add_effect"),
    ("BackendMut", "living_remove_effect"),
    ("BackendMut", "living_remove_all_effects"),
    ("BackendMut", "living_stop_gliding"),
    ("BackendMut", "living_start_sleeping"),
    ("BackendMut", "living_stop_sleeping"),
    ("BackendMut", "living_set_sleeping_pos"),
    ("BackendMut", "living_clear_sleeping_pos"),
    ("BackendMut", "living_set_is_jumping"),
    ("BackendMut", "living_set_health"),
    ("BackendMut", "living_set_absorption"),
    ("BackendMut", "living_heal"),
    ("BackendMut", "living_random_teleport"),
    ("BackendMut", "living_add_attribute_modifier"),
    ("BackendMut", "living_replace_attribute_modifier"),
    ("BackendMut", "living_remove_attribute_modifier"),
    ("BackendMut", "living_set_attribute_base"),
    ("BackendMut", "living_set_equipment"),
    ("BackendMut", "living_set_hand_item"),
    ("BackendMut", "living_hurt_and_break"),
    ("BackendMut", "living_drop"),
    ("BackendMut", "living_swing"),
    ("BackendMut", "living_arrow_count"),
    ("BackendMut", "living_set_arrow_count"),
    ("BackendMut", "living_stinger_count"),
    ("BackendMut", "living_set_stinger_count"),
    ("BackendMut", "living_set_arrow_removal_ticks"),
    ("BackendMut", "living_set_stinger_removal_ticks"),
    ("BackendMut", "living_set_item_use_remaining"),
    ("BackendMut", "living_start_using_item"),
    ("BackendMut", "living_release_using_item"),
    ("BackendMut", "living_set_waypoint_style"),
    ("BackendMut", "living_set_waypoint_color"),
    ("BackendMut", "living_set_riptiding"),
    ("BackendMut", "menu_close_container"),
    ("BackendMut", "merchant_set_offer"),
    ("BackendMut", "merchant_add_offer"),
    ("BackendMut", "merchant_remove_offer"),
    ("BackendMut", "merchant_set_profession"),
    ("BackendMut", "merchant_set_level"),
    ("BackendMut", "merchant_set_villager_type"),
    ("BackendMut", "merchant_set_xp"),
    ("BackendMut", "minecart_set_push"),
    ("BackendMut", "minecart_set_flipped"),
    ("BackendMut", "minecart_set_damage"),
    ("BackendMut", "minecart_set_hurt_time"),
    ("BackendMut", "minecart_set_custom_display_block"),
    ("BackendMut", "minecart_set_display_offset"),
    ("BackendMut", "minecart_set_fuel"),
    ("BackendMut", "minecart_prime_fuse"),
    ("BackendMut", "minecart_set_hopper_enabled"),
    ("BackendMut", "minecart_set_command"),
    ("BackendMut", "dragon_set_phase"),
    ("BackendMut", "mob_add_goal"),
    ("BackendMut", "mob_add_target_goal"),
    ("BackendMut", "mob_remove_goal"),
    ("BackendMut", "mob_remove_target_goal"),
    ("BackendMut", "mob_move_to"),
    ("BackendMut", "mob_move_to_path"),
    ("BackendMut", "mob_stop"),
    ("BackendMut", "mob_set_navigation_speed"),
    ("BackendMut", "mob_set_can_open_doors"),
    ("BackendMut", "mob_set_can_pass_doors"),
    ("BackendMut", "mob_set_can_float"),
    ("BackendMut", "mob_set_pathfinding_malus"),
    ("BackendMut", "mob_set_target"),
    ("BackendMut", "mob_set_aggressive"),
    ("BackendMut", "mob_set_persistence_required"),
    ("BackendMut", "mob_set_no_ai"),
    ("BackendMut", "mob_set_ai_paused"),
    ("BackendMut", "mob_set_baby"),
    ("BackendMut", "mob_look_at"),
    ("BackendMut", "mob_set_wanted_position"),
    ("BackendMut", "mob_jump"),
    ("BackendMut", "mob_restrict_to"),
    ("BackendMut", "mob_clear_restriction"),
    ("BackendMut", "mob_set_left_handed"),
    ("BackendMut", "mob_set_can_pick_up_loot"),
    ("BackendMut", "mob_set_no_action_time"),
    ("BackendMut", "mob_set_brain_target"),
    ("BackendMut", "player_send_payload"),
    ("BackendMut", "player_set_recipe_book_settings"),
    ("BackendMut", "player_tell"),
    ("BackendMut", "player_action_bar"),
    ("BackendMut", "player_tab_list"),
    ("BackendMut", "player_disconnect"),
    ("BackendMut", "player_set_sleep_ignored"),
    ("BackendMut", "player_set_respawn_config"),
    ("BackendMut", "player_set_sleep_timer"),
    ("BackendMut", "player_set_nickname"),
    ("BackendMut", "player_hide"),
    ("BackendMut", "player_open_menu"),
    ("BackendMut", "player_open_mod_menu"),
    ("BackendMut", "player_back_mod_menu_slots"),
    ("BackendMut", "player_send_map"),
    ("BackendMut", "player_set_abilities"),
    ("BackendMut", "player_perform_action"),
    ("BackendMut", "player_perform_action_scoped"),
    ("BackendMut", "player_set_item_cooldown"),
    ("BackendMut", "player_remove_item_cooldown"),
    ("BackendMut", "player_set_exp_cooldown"),
    ("BackendMut", "player_set_warden_warning_cooldown"),
    ("BackendMut", "player_trigger_criterion"),
    ("BackendMut", "player_trigger_block_use"),
    ("BackendMut", "player_trigger_item_used_on_block"),
    ("BackendMut", "player_set_last_death_location"),
    ("BackendMut", "player_feed"),
    ("BackendMut", "player_add_exhaustion"),
    ("BackendMut", "player_set_food_level"),
    ("BackendMut", "player_set_saturation"),
    ("BackendMut", "player_set_exhaustion"),
    ("BackendMut", "player_set_experience_points"),
    ("BackendMut", "player_set_experience_levels"),
    ("BackendMut", "player_set_game_mode"),
    ("BackendMut", "player_set_selected_slot"),
    ("BackendMut", "player_drop_stack"),
    ("BackendMut", "player_remove_fake"),
    ("BackendMut", "player_award_stat"),
    ("BackendMut", "player_reset_stat"),
    ("BackendMut", "player_award_recipes"),
    ("BackendMut", "player_reset_recipes"),
    ("BackendMut", "player_give_experience_points"),
    ("BackendMut", "player_give_levels"),
    ("BackendMut", "player_stop_sound"),
    ("BackendMut", "player_play_sound"),
    ("BackendMut", "player_set_chunk_areas"),
    ("BackendMut", "player_destroy_block"),
    ("BackendMut", "player_simulate_move"),
    ("BackendMut", "player_respawn"),
    ("BackendMut", "player_ack_block_changes"),
    ("BackendMut", "player_show_block"),
    ("BackendMut", "player_place_block"),
    ("BackendMut", "player_set_inventory_slot"),
    ("BackendMut", "player_set_ender_chest_slot"),
    ("BackendMut", "player_give_stack"),
    ("BackendMut", "player_set_persistent_data"),
    ("BackendMut", "projectile_set_owner"),
    ("BackendMut", "projectile_deflect"),
    ("BackendMut", "projectile_set_pickup"),
    ("BackendMut", "projectile_set_pierce_level"),
    ("BackendMut", "projectile_set_base_damage"),
    ("BackendMut", "projectile_set_critical"),
    ("BackendMut", "raid_set_omen_level"),
    ("BackendMut", "raid_stop"),
    ("ClientBackendMut", "entity_sprint_particles"),
    ("ClientBackendMut", "level_set_client_break_progress"),
    ("ClientBackendMut", "menu_click"),
    ("ClientBackendMut", "menu_close"),
    ("ClientBackendMut", "menu_click_button"),
    ("ClientBackendMut", "player_request_recipe_book_settings"),
    ("DrawContext", "size"),
    ("DrawContext", "item_model"),
    ("DrawContext", "quad"),
    ("DrawContext", "fill"),
    ("DrawContext", "fill_gradient"),
    ("DrawContext", "sprite"),
    ("DrawContext", "item"),
    ("DrawContext", "text"),
    ("DrawContext", "item_stack"),
    ("DrawContext", "gui_paint"),
    ("DrawContext", "gui_nine_slice"),
    ("DrawContext", "gui_tooltip"),
    ("DrawContext", "text_width"),
    ("DrawContext", "fluid"),
    ("DrawContext", "draw_scene"),
    ("DrawContext", "push_clip"),
    ("DrawContext", "pop_clip"),
    ("DrawContext", "entity"),
    ("DrawContext", "draw_menu_background"),
    ("DrawContext", "tiled_sprite"),
    ("DrawContext", "gui_draw_item_with"),
    ("DrawContext", "widget_button"),
    ("DrawContext", "widget_text_field"),
    ("BlockEntityDrawContext", "push"),
    ("BlockEntityDrawContext", "pop"),
    ("BlockEntityDrawContext", "translate"),
    ("BlockEntityDrawContext", "rotate_about"),
    ("BlockEntityDrawContext", "scale"),
    ("BlockEntityDrawContext", "keep"),
    ("BlockEntityDrawContext", "partial"),
    ("BlockEntityDrawContext", "game_time"),
    ("BlockEntityDrawContext", "animation_time"),
    ("BlockEntityDrawContext", "light"),
    ("BlockEntityDrawContext", "set_light"),
    ("BlockEntityDrawContext", "quad"),
    ("BlockEntityDrawContext", "cube"),
    ("BlockEntityDrawContext", "block"),
    ("BlockEntityDrawContext", "item"),
    ("BlockEntityDrawContext", "item_with_context"),
    ("BlockEntityDrawContext", "spin"),
    ("BlockEntityDrawContext", "still"),
    ("BlockEntityDrawContext", "model"),
    ("BlockEntityDrawContext", "terrain_model"),
    ("BlockEntityDrawContext", "text"),
    ("BlockEntityDrawContext", "text_width"),
    ("BlockEntityDrawContext", "model_part"),
    ("BlockEntityDrawContext", "fluid_box"),
    ("WorldDrawContext", "draw_instance_group"),
    ("WorldDrawContext", "lines"),
    ("WorldDrawContext", "quads"),
    ("WorldDrawContext", "pipeline_quads"),
    ("WorldDrawContext", "usage"),
    ("WorldDrawContext", "draw_model_instances"),
    ("CameraDrawContext", "quad"),
    ("CameraDrawContext", "sprite"),
    ("LevelHost", "block_entity_data"),
    ("LevelHost", "block_state"),
    ("LevelHost", "state_block"),
    ("LevelHost", "block_state_id"),
    ("LevelHost", "block_state_default"),
    ("LevelHost", "state_string"),
    ("LevelHost", "min_y"),
    ("LevelHost", "height"),
    ("LevelHost", "block_in_tag"),
    ("LevelHost", "fluid_state"),
    ("LevelHost", "state_fluid_state"),
    ("LevelHost", "fluid_in_tag"),
    ("LevelHost", "state_with_property"),
    ("LevelHost", "brightness"),
    ("LevelHost", "raw_brightness"),
    ("LevelHost", "is_loaded"),
    ("LevelHost", "is_raining_at"),
    ("LevelHost", "enabled_features"),
    ("LevelRandomHost", "attachments"),
    ("LevelRandomHost", "random"),
    ("LevelRandomHost", "set_random"),
    ("LevelTicksHost", "schedule_block_tick"),
    ("LevelTicksHost", "schedule_fluid_tick"),
    ("LevelTicksHost", "signal"),
    ("LevelTicksHost", "direct_signal"),
    ("LevelTicksHost", "direct_signal_to"),
    ("LevelTicksHost", "best_neighbor_signal"),
    ("LevelTicksHost", "has_neighbor_signal"),
    ("LevelWriteHost", "set_block"),
    ("LevelWriteHost", "remove_block"),
    ("LevelWriteHost", "set_block_property"),
    ("LevelWriteHost", "play_sound"),
    ("LevelWriteHost", "send_particles"),
    ("LevelWriteHost", "level_event"),
    ("ConfigFiles", "read"),
    ("ConfigFiles", "write"),
    ("ConfigFiles", "list"),
    ("ConfigFiles", "stat"),
    ("Commands", "refresh_commands"),
    ("Commands", "feedback"),
    ("Commands", "run_command"),
    ("Commands", "run_command_with_output"),
    ("Levels", "list_levels"),
    ("Messages", "text_allowed"),
    ("Messages", "broadcast"),
    ("Players", "server_players"),
    ("Players", "player_by_name"),
    ("Players", "acting_player"),
    ("RuntimeLevels", "open"),
    ("RuntimeLevels", "unload"),
    ("RuntimeLevels", "delete"),
    ("RuntimeLevels", "is_open"),
    ("ClientSession", "client_server"),
    ("ClientSession", "client_language"),
    ("ClientSession", "client_latency"),
    ("ClientSession", "client_tab_list"),
    ("ClientSession", "client_frame_stats"),
    ("RenderAssets", "model"),
    ("RenderAssets", "render_pipeline"),
    ("RenderAssets", "animation"),
    ("InstanceGroups", "create_group"),
    ("Tags", "key"),
    ("Tags", "is_in_tag"),
    ("Tags", "items"),
    ("Tags", "fluids"),
    ("Tags", "blocks"),
    ("item::menu::SlotView", "item"),
    ("item::menu::SlotView", "may_place"),
    ("item::menu::SlotView", "may_pickup"),
    ("item::menu::SlotView", "allow_modification"),
    ("item::menu::SlotView", "safe_insert"),
    ("item::menu::SlotView", "safe_take"),
    ("Registrar", "register_arm_pose"),
    ("Registrar", "declare_attribute"),
    ("Registrar", "widen_attribute_bounds"),
    ("Registrar", "declare_biome_modifier"),
    ("Registrar", "declare_biome_region"),
    ("Registrar", "set_block_entity_transform"),
    ("Registrar", "block_entity_type_key"),
    ("Registrar", "declare_block_entity_type"),
    ("Registrar", "attach_block_entity_part"),
    ("Registrar", "declare_block_entity_part_state"),
    ("Registrar", "provide_block_entity_capability"),
    ("Registrar", "block_key"),
    ("Registrar", "attach_block_part"),
    ("Registrar", "attach_block_part_tag"),
    ("Registrar", "provide_block_capability"),
    ("Registrar", "entity_type_key"),
    ("Registrar", "block_capability_registered"),
    ("Registrar", "entity_capability_registered"),
    ("Registrar", "item_capability_registered"),
    ("Registrar", "set_block_capability_proxyable"),
    ("Registrar", "block_capability_names"),
    ("Registrar", "block_capability_proxyable"),
    ("Registrar", "add_command_argument"),
    ("Registrar", "add_recipe_serializer"),
    ("Registrar", "register_recipe_type"),
    ("Registrar", "crash_section"),
    ("Registrar", "crash_header"),
    ("Registrar", "register_custom_stat"),
    ("Registrar", "declare_datapack_registry"),
    ("Registrar", "block_container"),
    ("Registrar", "block_fluids"),
    ("Registrar", "block_energy"),
    ("Registrar", "register_item_container"),
    ("Registrar", "add_dimension"),
    ("Registrar", "effect_key"),
    ("Registrar", "provide_entity_capability"),
    ("Registrar", "declare_entity_attributes"),
    ("Registrar", "modify_entity_attributes"),
    ("Registrar", "add_entity_selector"),
    ("Registrar", "declare_general_entity"),
    ("Registrar", "declare_equipment_slots"),
    ("Registrar", "fluid_key"),
    ("Registrar", "declare_fluid"),
    ("Registrar", "declare_world_fluid"),
    ("Registrar", "attach_fluid_part"),
    ("Registrar", "game_rule_category"),
    ("Registrar", "game_rule_bool"),
    ("Registrar", "game_rule_int"),
    ("Registrar", "item_key"),
    ("Registrar", "attach_item_part"),
    ("Registrar", "attach_item_part_tag"),
    ("Registrar", "provide_item_capability"),
    ("Registrar", "place_provider"),
    ("Registrar", "register_tooltip_appender"),
    ("Registrar", "register_key_mapping"),
    ("Registrar", "menu_recipe_book"),
    ("Registrar", "attach_menu_part"),
    ("Registrar", "particle_key"),
    ("Registrar", "add_payload"),
    ("Registrar", "add_client_payload_handler"),
    ("Registrar", "add_typed_payload"),
    ("Registrar", "add_raw_payload"),
    ("Registrar", "recipe_book_type"),
    ("Registrar", "registration_refusal"),
    ("Registrar", "registration_warning"),
    ("Registrar", "register_setting"),
    ("Registrar", "declare_spawn_placement"),
    ("Registrar", "add_structure_type"),
    ("Registrar", "register_ticket_controller"),
    ("CapabilityProviders", "block_provider"),
    ("CapabilityProviders", "provided"),
    ("CapabilityProviders", "block_capability_names"),
    ("CapabilityProviders", "block_capability_proxyable"),
    ("CapabilityProviders", "block_capability_proxyable_names"),
    ("CapabilityProviders", "mods_switched"),
    ("CapabilityProviders", "block_container"),
    ("CapabilityProviders", "block_fluids"),
    ("CapabilityProviders", "block_energy"),
    ("CapabilityProviders", "item_container_provider"),
    ("CapabilityProviders", "entity_provider"),
    ("CapabilityProviders", "item_provider"),
    ("CapabilityProviders", "place_provider"),
    ("TicketValidation", "block_tickets"),
    ("TicketValidation", "entity_tickets"),
    ("TicketValidation", "remove_block_tickets"),
    ("TicketValidation", "remove_entity_tickets"),
    ("TicketValidation", "remove_block_ticket"),
    ("TicketValidation", "remove_entity_ticket"),
    ("DataLoadContext", "origin"),
    ("DataLoadContext", "registry"),
    ("DataLoadContext", "fluid_key"),
    ("DataLoadContext", "fluid_tags"),
    ("DataLoadContext", "setting"),
    ("DataLoadContext", "mods"),
    ("LoopContext", "mod_recipe_property_contains"),
    ("LoopContext", "side"),
    ("LoopContext", "registry"),
    ("LoopContext", "setting"),
    ("LoopContext", "mods"),
    ("WorldgenHost", "registry"),
    ("WorldgenHost", "setting"),
    ("WorldgenHost", "mods"),
    ("WorldgenHost", "state_with_property"),
    ("GenerationContext", "metadata"),
    ("GenerationContext", "chunk"),
    ("GenerationContext", "seed"),
    ("GenerationContext", "sea_level"),
    ("GenerationContext", "min_y"),
    ("GenerationContext", "max_y"),
    ("GenerationContext", "random"),
    ("GenerationContext", "base_height"),
    ("GenerationContext", "base_columns"),
    ("GenerationContext", "noise_column"),
    ("GenerationContext", "noise_biome"),
    ("GenerationContext", "column_has_valid_biome"),
    ("GenerationContext", "config"),
    ("PieceContext", "metadata"),
    ("PieceContext", "chunk"),
    ("PieceContext", "chunk_box"),
    ("PieceContext", "random"),
    ("PieceContext", "state"),
    ("PieceContext", "state_with"),
    ("PieceContext", "is_air"),
    ("PieceContext", "block"),
    ("PieceContext", "set_block"),
    ("PieceContext", "height"),
    ("PieceContext", "solid_render"),
    ("PieceContext", "entity"),
    ("PieceContext", "block_entity"),
    ("StructureRandom", "next_int_bound"),
    ("StructureRandom", "next_long"),
    ("StructureRandom", "next_float"),
    ("StructureRandom", "next_double"),
    ("StructureRandom", "next_boolean"),
    ("AttachmentStore", "holds"),
    ("AttachmentStore", "decoded"),
    ("AttachmentStore", "saved"),
    ("AttachmentStore", "store"),
    ("AttachmentStore", "discard"),
    ("AttachmentStore", "queue_sync"),
    ("ServerReloadListeners", "add_listener"),
    ("ServerReloadListeners", "add_retained"),
    ("ServerReloadListeners", "add_dependency"),
    ("ServerReloadListeners", "get_registry"),
    ("ServerReloadListeners", "get_graph"),
    ("ServerReloadListeners", "get_last_vanilla_listener"),
    ("GameTests", "register_test"),
    ("GameTests", "register"),
    ("ClientReloadListeners", "add_listener"),
    ("ClientReloadListeners", "add_dependency"),
    ("ClientReloadListeners", "get_registry"),
    ("ClientReloadListeners", "get_graph"),
    ("ClientReloadListeners", "get_last_vanilla_listener"),
    ("PackFinders", "pack_type"),
    ("PackFinders", "add_pack_finders"),
    ("ColorResolvers", "register"),
    ("BlockTintSources", "register"),
    ("CauldronInteractions", "register"),
    ("CauldronInteractions", "register_to_all"),
    ("CauldronInteractions", "register_tag"),
    ("CauldronInteractions", "register_tag_to_all"),
    ("SectionGeometryRenderers", "register"),
    ("SectionGeometryContext", "level"),
    ("SectionGeometryContext", "add"),
    ("SectionGeometryContext", "remaining"),
    ("ParticleProviders", "register"),
    ("EnchantmentDamageEffects", "register"),
    ("PoiTypeExtensions", "metadata"),
    ("PoiTypeExtensions", "extend"),
    ("VillagerProfessions", "register"),
    ("LoadConditions", "register_handler"),
    ("CauldronFluidContents", "register"),
    ("BlockAndTintGetter", "block_state"),
    ("BlockAndTintGetter", "fluid_state"),
    ("BlockAndTintGetter", "brightness"),
    ("BlockAndTintGetter", "raw_brightness"),
    ("BlockAndTintGetter", "can_see_sky"),
    ("BlockAndTintGetter", "shade"),
    ("BlockAndTintGetter", "block_tint"),
    ("BlockAndTintGetter", "min_y"),
    ("BlockAndTintGetter", "height"),
    ("GroundLevel", "block_state"),
    ("GroundLevel", "decorator_state"),
    ("GroundLevel", "random"),
    ("BlockMetadata", "name"),
    ("BlockMetadata", "property"),
    ("BlockMetadata", "with"),
    ("BlockMetadata", "of"),
    ("ServerReloadResources", "retained"),
    ("CriterionContext", "conditions_json"),
    ("CriterionContext", "item"),
    ("UnspawnedMobEdits", "set_equipment"),
    ("UnspawnedMobEdits", "set_attribute_base"),
    ("UnspawnedMobEdits", "add_attribute_modifier"),
    ("UnspawnedMobEdits", "remove_attribute_modifier"),
    ("UnspawnedMobEdits", "add_tag"),
    ("UnspawnedMobEdits", "remove_tag"),
    ("UnspawnedMobEdits", "set_custom_name"),
    ("EntityLayers", "entity_types"),
    ("EntityLayers", "is_living"),
    ("EntityLayers", "player_models"),
    ("EntityLayers", "has_mod_renderer"),
    ("EntityLayers", "add"),
    ("EntityRenderers", "register"),
    ("IPayloadContext", "player"),
    ("IPayloadContext", "flow"),
    ("IPayloadContext", "protocol"),
    ("IPayloadContext", "server_host"),
    ("IPayloadContext", "client_host"),
    ("IPayloadContext", "reply"),
    ("IPayloadContext", "check_payload_token"),
    ("IPayloadContext", "disconnect"),
    ("IPayloadContext", "enqueue_work"),
    ("SpecialModelRenderers", "register"),
    ("PlaceProvider", "stack"),
    ("PlaceProvider", "insert"),
    ("PlaceProvider", "extract"),
    ("CraftingRecipeHandler", "decode"),
    ("CraftingRecipeHandler", "write"),
    ("CraftingRecipeHandler", "matches"),
    ("CraftingRecipeHandler", "assemble"),
    ("CraftingRecipeHandler", "remaining_items"),
    ("CrashSection", "value"),
    ("EntityRenderLayer", "submit"),
    ("EntityRenderer", "submit"),
    ("IPayloadHandler", "handle"),
    ("ItemContainerProvider", "slots"),
    ("PayloadWork", "run"),
    ("SpecialModelRenderer", "extract"),
    ("StartupScreen", "open"),
    ("StartupScreen", "step"),
    ("StartupScreen", "set"),
    ("StartupScreen", "label"),
    ("StartupScreen", "close"),
    ("StartupScreen", "message"),
    ("ResourceHandler<ItemResource>", "set_max_stack_size"),
    ("ResourceHandler<ItemResource>", "size"),
    ("ResourceHandler<ItemResource>", "resource"),
    ("ResourceHandler<ItemResource>", "amount"),
    ("ResourceHandler<ItemResource>", "capacity"),
    ("ResourceHandler<ItemResource>", "is_valid"),
    ("ResourceHandler<ItemResource>", "insert"),
    ("ResourceHandler<ItemResource>", "extract"),
    ("ResourceHandler<ItemResource>", "insert_any"),
    ("ResourceHandler<ItemResource>", "extract_any"),
    ("BlockCapabilityProvider<dyn ResourceHandler<ItemResource>>", "provide"),
    ("EnergyHandler", "amount"),
    ("EnergyHandler", "capacity"),
    ("EnergyHandler", "insert"),
    ("EnergyHandler", "extract"),
    ("BlockCapabilityProvider<dyn EnergyHandler>", "provide"),
    ("ItemCapabilityProvider<dyn EnergyHandler>", "provide"),
    ("EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, Option<Direction>>", "provide"),
    ("EntityCapabilityProvider<dyn EnergyHandler, Option<Direction>>", "provide"),
    ("ResourceHandler<FluidResource>", "set_max_stack_size"),
    ("ResourceHandler<FluidResource>", "size"),
    ("ResourceHandler<FluidResource>", "resource"),
    ("ResourceHandler<FluidResource>", "amount"),
    ("ResourceHandler<FluidResource>", "capacity"),
    ("ResourceHandler<FluidResource>", "is_valid"),
    ("ResourceHandler<FluidResource>", "insert"),
    ("ResourceHandler<FluidResource>", "extract"),
    ("ResourceHandler<FluidResource>", "insert_any"),
    ("ResourceHandler<FluidResource>", "extract_any"),
    ("EntityCapabilityProvider<dyn ResourceHandler<FluidResource>, Option<Direction>>", "provide"),
    ("EntityCapabilityProvider<dyn ResourceHandler<ItemResource>, ()>", "provide"),
    ("BlockCapabilityProvider<dyn ResourceHandler<FluidResource>>", "provide"),
    ("ItemCapabilityProvider<dyn ResourceHandler<FluidResource>>", "provide"),
    ("ItemCapabilityProvider<dyn ResourceHandler<ItemResource>>", "provide"),
    ("ItemStorage", "amount"),
    ("ItemStorage", "space_for"),
    ("ItemStorage", "insert"),
    ("ItemStorage", "extract"),
    ("ItemStorage", "page"),
    ("BlockCapabilityProvider<dyn ItemStorage>", "provide"),
    ("ClientHost", "audio_open"),
    ("ClientHost", "audio_poll"),
    ("ClientHost", "audio_seek"),
    ("ClientHost", "audio_analyze"),
    ("ClientHost", "audio_pause"),
    ("ClientHost", "audio_volume"),
    ("ClientHost", "audio_stop"),
    ("ClientHost", "media_nonce"),
    ("ClientHost", "media_local_minutes"),
    ("ServerHost", "fake_player_shown"),
    ("Backend", "player_food_rules"),
    ("BackendMut", "player_set_food_rules"),
    ("ClientHost", "client_entities_in_range"),
];

/// Host calls added after upstream 2da1c007's import table was frozen, in the
/// order their IDs were published. Keep this list append-only: a new NCLR
/// host call goes at the end, after all calls already in the contract.
pub(super) const APPENDED_IMPORTS: &[(&str, &str)] = &[
    ("TradeCycling", "can_cycle_trades"),
    ("TradeCycling", "cycle_trades"),
    ("BlockEntityDrawContext", "draw_local_player_arm"),
    ("BackendMut", "level_set_infested"),
    ("Backend", "mob_bat_target"),
    ("BackendMut", "mob_set_bat_target"),
    ("Registrar", "attach_wasm_goal"),
    ("WorldDrawContext", "pipeline_quad_instances"),
    ("ClientHost", "pick_data_files"),
    ("ClientHost", "data_file_import"),
    ("Backend", "mob_navigation_mode"),
    ("BackendMut", "mob_set_navigation_mode"),
    ("Backend", "mob_hit_part"),
    ("Backend", "mob_flight_input"),
    ("BackendMut", "mob_set_hit_part"),
    ("BackendMut", "mob_set_seat_offset"),
    ("BackendMut", "mob_set_flight_rider"),
    ("BackendMut", "mob_set_flight_intent"),
    ("ClientHost", "preview_placement"),
    ("BackendMut", "entity_set_riding_offset"),
    ("BackendMut", "mob_break_block"),
    ("BackendMut", "mob_stop_breaking_block"),
    ("ClientHost", "preview_placement_at"),
    ("ClientHost", "panel_search_rect"),
    ("ClientHost", "recipe_catalysts"),
    ("ClientHost", "recipe_fluids"),
    ("Backend", "level_loaded_structure_bounds"),
    ("Backend", "level_spawn_chunk_range"),
    ("ClientHost", "native_glass_frame"),
    ("ClientHost", "present_mod_panel"),
    ("ClientHost", "local_offhand"),
    ("ClientHost", "emit_mod_event"),
    ("ClientHost", "local_food_env"),
    ("ClientHost", "global_model_files"),
    ("ClientHost", "read_global_model_file"),
];

// Upstream appends new host calls into the method list; NCLR's numeric wire contract
// is append-only: the calls frozen in `abi/nclr-wire-contract.json` keep their IDs and
// every import added by the newer upstream follows them (stable order). Calls in
// APPENDED_IMPORTS come after all of those, in their published order.
pub(super) fn numbered_imports(methods: &[Method]) -> Vec<(&Method, bool)> {
    let mut calls: Vec<_> = imports(methods).into_iter().map(|m| (m, false))
        .chain(held_methods(methods).into_iter().map(|m| (m, true))).collect();
    calls.sort_by_key(|(m, _)| {
        if let Some(i) = APPENDED_IMPORTS
            .iter()
            .position(|&(owner, name)| owner == m.owner && name == m.name)
        {
            (2, i)
        } else if let Some(i) = FROZEN_IMPORTS
            .iter()
            .position(|&(owner, name)| owner == m.owner && name == m.name)
        {
            (0, i)
        } else {
            (1, 0)
        }
    });
    calls
}


pub(super) fn has_frame(ty: &Ty) -> bool {
    match ty {
        Ty::Dyn(..) => true,
        Ty::List(t, _)
        | Ty::Option(t)
        | Ty::Array(t, _)
        | Ty::Ref(t, _)
        | Ty::Boxed(t)
        | Ty::Shared(t) => has_frame(t),
        Ty::Result(a, b) => has_frame(a) || has_frame(b),
        Ty::Tuple(v) => v.iter().any(has_frame),
        _ => false,
    }
}

fn borrowed_ret(ty: &Ty) -> bool {
    match ty {
        Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice) => true,
        Ty::Option(t) | Ty::Boxed(t) | Ty::Shared(t) | Ty::Array(t, _) | Ty::List(t, _) => {
            borrowed_ret(t)
        }
        Ty::Result(a, b) => borrowed_ret(a) || borrowed_ret(b),
        Ty::Tuple(v) => v.iter().any(borrowed_ret),
        _ => false,
    }
}

/// Whether `ty` holds a `&'static str`, which the guest takes from the game's interned names.
fn has_static(ty: &Ty) -> bool {
    match ty {
        Ty::Str(Str::Static) => true,
        Ty::Option(t) | Ty::Boxed(t) | Ty::Shared(t) | Ty::Array(t, _) | Ty::List(t, _) => {
            has_static(t)
        }
        Ty::Result(a, b) => has_static(a) || has_static(b),
        Ty::Tuple(v) => v.iter().any(has_static),
        _ => false,
    }
}

/// `e`, the owned value an import answered with, as the borrowed form its method returns: kept
/// until the call in progress returns, as a borrow of the game's data is for the same time.
fn lend_ret(ty: &Ty, e: &str) -> Option<String> {
    let kept = "unsafe { crate::wire::guest::kept";
    let needs = |t: &Ty| borrowed_ret(t) || has_static(t);
    Some(match ty {
        Ty::Str(Str::Static) => format!(
            "crate::wire::intern(&{e}).expect(\"the host named a string longer than the boundary allows\")"
        ),
        Ty::Str(Str::Borrowed) => format!("{kept}({e}) }}.as_str()"),
        Ty::List(_, List::Slice) => format!("{kept}({e}) }}.as_slice()"),
        Ty::Ref(..) => format!("{kept}({e}) }}"),
        Ty::Option(t) if needs(t) => format!("{e}.map(|x| {})", lend_ret(t, "x")?),
        Ty::Tuple(items) if needs(ty) => format!(
            "({},)",
            items
                .iter()
                .enumerate()
                .map(|(i, t)| lend_ret(t, &format!("({e}).{i}")))
                .collect::<Option<Vec<_>>>()?
                .join(",")
        ),
        Ty::Array(t, _) if needs(t) => format!("{e}.map(|x| {})", lend_ret(t, "x")?),
        Ty::Result(a, b) if needs(a) || needs(b) => {
            format!(
                "{e}.map(|x| {}).map_err(|x| {})",
                lend_ret(a, "x")?,
                lend_ret(b, "x")?
            )
        }
        ty if !needs(ty) => e.to_string(),
        _ => return None,
    })
}

/// `Guest` and its impls for every plain import, and the table of ids.
pub(super) fn guest(
    types: &Types<'_>,
    methods: &[Method],
    dropped: &[Method],
    excused: &[(&'static str, String)],
    parts: &[(&'static str, String)],
) -> String {
    let mut out = String::from(
        "// @generated by horizon-mod-api-gen; do not edit.\n// no wire: guest transport service, not a boundary value.\npub struct Guest;\n// no wire: bounded selector for a borrowed file capability.\nstruct FileGuest(u8);\n",
    );
    let all = numbered_imports(methods);
    // Every imported trait, a method or not (one with none still holds up its subtraits), and
    // each area trait that is a part of one.
    let mut owners: Vec<&str> = super::imports().to_vec();
    owners.extend(parts.iter().map(|(_, via)| via.as_str()));
    for owner in owners {
        let proxy = if owner == "ConfigFiles" {
            "FileGuest"
        } else {
            "Guest"
        };
        writeln!(out, "impl {} for {proxy} {{", trait_path(owner)).unwrap();
        out.push_str(match owner {
            "Host" => "fn backend(&self) -> Option<crate::BackendRef<'_>> { Some(crate::BackendRef::of(self)) }\nfn capability_providers(&self) -> &'static dyn crate::CapabilityProviders { &Guest }\n",
            "ServerHost" => "fn backend_mut(&mut self) -> Option<crate::BackendMutRef<'_>> { Some(crate::BackendMutRef::of(self)) }\n",
            "ClientHost" => "fn client_backend_mut(&mut self) -> Option<crate::ClientBackendMutRef<'_>> { Some(crate::ClientBackendMutRef::of(self)) }\n",
            _ => "",
        });
        for (id, (m, _)) in all
            .iter().copied()
            .enumerate()
            .filter(|(_, (_, held))| !held)
            .filter(|(_, (m, _))| m.via.as_deref().unwrap_or(m.owner) == owner)
        {
            let prefix = if owner == "ConfigFiles" {
                "w.put(&self.0);"
            } else {
                ""
            };
            // A denied call is gated out of the trait on wasm: only a native guest build has it.
            if super::WASM_DENIED
                .iter()
                .any(|(o, n, _)| *o == m.owner && *n == m.name)
            {
                out.push_str("#[cfg(not(target_arch = \"wasm32\"))]\n");
            }
            let name = super::names::import_name(types, m, false);
            writeln!(out, "{}", import_body(types, m, id, &name, prefix)).unwrap();
        }
        for m in dropped.iter().filter(|m| {
            !exports().contains(&m.owner) && m.via.as_deref().unwrap_or(m.owner) == owner
        }) {
            // Frame accessors are local proxies, not absent capabilities. Their service
            // methods cross the wire and the engine owns the phase check there.
            if super::frame_accessor(m) {
                writeln!(out, "{}", import_body(types, m, 0, "", "")).unwrap();
                continue;
            }
            // What the API keeps off wasm exists only on a native build of the guest.
            if excused.iter().any(|(o, n)| *o == m.owner && *n == m.name) {
                out.push_str("#[cfg(not(target_arch = \"wasm32\"))]\n");
            }
            writeln!(
                out,
                "{} {{ crate::wire::guest::unsupported(\"{}::{}\") }}",
                rust_sig(types, m),
                m.owner,
                m.name
            )
            .unwrap();
        }
        out.push_str("}\n");
    }
    for owner in super::exports().iter().filter(|owner| super::held(owner)) {
        writeln!(
            out,
            "impl {} for crate::wire::guest::Held {{",
            trait_path(owner)
        )
        .unwrap();
        for (id, (m, _)) in all.iter().copied().enumerate()
            .filter(|(_, (m, held))| *held && m.owner == *owner)
        {
            let name = super::names::import_name(types, m, true);
            out.push_str(&import_body(
                types,
                m,
                id,
                &name,
                "w.put(&self.0);",
            ));
        }
        out.push_str("}\n");
    }
    out.push_str(&resource_codec(types));
    out
}

fn resource_codec(types: &Types<'_>) -> String {
    let mut store = String::from(
        r#"if value.is::<std::sync::Arc<dyn std::any::Any + Send + Sync>>() {
        let value=*value.downcast::<std::sync::Arc<dyn std::any::Any + Send + Sync>>().map_err(|_|crate::wire::WireError::Invalid("wrong erased handler"))?;
        if value.is::<crate::wire::Unsupported>() {return Ok(crate::wire::Unsupported::ID)}
        return Ok(crate::wire::guest::add_handler(vec![crate::wire::guest::view::<dyn std::any::Any + Send + Sync>(value)]));
    }"#,
    );
    let mut load = String::from(
        r#"if view==std::any::TypeId::of::<std::sync::Arc<dyn std::any::Any + Send + Sync>>() {
        let value=if id==crate::wire::Unsupported::ID {crate::wire::Unsupported::shared()} else {crate::wire::guest::handler::<dyn std::any::Any + Send + Sync>(id)?};
        return Ok(Box::new(value));
    }"#,
    );
    for (owner, views) in &types.views {
        let path = trait_path(owner);
        let views = views
            .iter()
            .map(|v| {
                format!(
                    "crate::wire::guest::view::<dyn {}>(value.clone())",
                    trait_path(v)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        writeln!(store,"if value.is::<std::sync::Arc<dyn {path}>>() {{ let value=*value.downcast::<std::sync::Arc<dyn {path}>>().map_err(|_|crate::wire::WireError::Invalid(\"wrong handler\"))?; return Ok(crate::wire::guest::add_handler(vec![{views}])); }}").unwrap();
        if super::held(owner) {
            for container in ["Box", "std::sync::Arc"] {
                writeln!(load,"if view == std::any::TypeId::of::<{container}<dyn {path}>>() {{ return Ok(Box::new({container}::new(crate::wire::guest::Held(id)) as {container}<dyn {path}>)); }}").unwrap();
            }
        }
    }
    format!(
        "struct GuestCodec; impl crate::wire::ResourceCodec for GuestCodec {{ fn store(&self,value:Box<dyn std::any::Any>)->Result<crate::wire::Id,crate::wire::WireError> {{ {store} Err(crate::wire::WireError::Invalid(\"unknown handler type\")) }} fn load(&self,id:crate::wire::Id,view:std::any::TypeId)->Result<Box<dyn std::any::Any>,crate::wire::WireError> {{ {load} Err(crate::wire::WireError::Invalid(\"unknown held view\")) }} }} thread_local! {{ static CODEC:std::rc::Rc<dyn crate::wire::ResourceCodec> = std::rc::Rc::new(GuestCodec); }} pub fn resource_scope()->crate::wire::ResourceScope {{ CODEC.with(|codec| crate::wire::ResourceScope::new(codec.clone())) }}\n"
    )
}

/// Whether `ty` names a type that borrows (`CubeFace<'_>`), which has no owned wire form.
pub(super) fn lifetime_def(types: &Types<'_>, ty: &Ty) -> bool {
    match ty {
        Ty::Named(d) => types.defs[*d].lifetimes != 0,
        Ty::Ref(t, _)
        | Ty::Option(t)
        | Ty::Array(t, _)
        | Ty::Boxed(t)
        | Ty::Shared(t)
        | Ty::List(t, _) => lifetime_def(types, t),
        Ty::Result(a, b) => lifetime_def(types, a) || lifetime_def(types, b),
        Ty::Tuple(v) => v.iter().any(|t| lifetime_def(types, t)),
        _ => false,
    }
}

/// A borrow inside a list, tuple or `Option` the generated code can't write as one value
/// (`&[(&str, &str)]`).
pub(super) fn has_ref_in_data(ty: &Ty) -> bool {
    fn inner(ty: &Ty) -> bool {
        match ty {
            Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice) => true,
            Ty::List(t, _) | Ty::Option(t) | Ty::Array(t, _) | Ty::Boxed(t) | Ty::Shared(t) => {
                inner(t)
            }
            Ty::Tuple(v) => v.iter().any(inner),
            Ty::Result(a, b) => inner(a) || inner(b),
            _ => false,
        }
    }
    match ty {
        Ty::Ref(t, _) => inner(t),
        Ty::List(t, List::Slice) => !matches!(**t, Ty::Str(Str::Borrowed)) && inner(t),
        Ty::Option(t)
            if matches!(
                **t,
                Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice)
            ) =>
        {
            has_ref_in_data(t)
        }
        Ty::Str(Str::Borrowed) => false,
        ty => inner(ty),
    }
}

/// Mutable scalar inputs cross by value and return in the checked reply writebacks.
pub(super) fn mutable_scalar(ty: &Ty) -> bool {
    matches!(ty,Ty::Ref(t,true) if matches!(**t,Ty::Prim(..)|Ty::Wide(..)|Ty::Unit|Ty::Duration))
}

/// The mod's body of import `id`: its arguments encoded, one crossing, the answer decoded. A
/// frame object it returns is a local proxy; file capabilities retain their root selector.
/// A handler it passes is kept under every trait it answers as and crosses as its id.
fn import_body(types: &Types<'_>, m: &Method, id: usize, name: &str, prefix: &str) -> String {
    let normal = uncached_import_body(types, m, id, name, prefix);
    let cache = match m.name.as_str() {
        "entity_kind" => Some("cached_equip_kind(p0)"),
        "entity_position" => Some("cached_equip_position(p0)"),
        "living_health" => Some("cached_equip_health(p0)"),
        "living_max_health" => Some("cached_equip_max_health(p0)"),
        "living_alive" => Some("cached_equip_alive(p0)"),
        "living" => Some("cached_equip_living(p0)"),
        "living_equipment" => Some("cached_equip_equipment(p0,p1)"),
        "living_hand_item" => Some("cached_equip_hand_item(p0,p1)"),
        _ => None,
    };
    if let Some(cache) = cache {
        normal.replacen(
            " {",
            &format!(" {{ if let Some(value)=crate::__private::{cache} {{ crate::__private::check_access({:?}, crate::__private::LoadAccess::WorldOnly); return value; }}", m.name),
            1,
        )
    } else {
        normal
    }
}
/// On wasm the call goes through its own import, `name`; a native build of the guest (the
/// tests' transport) sends the game's id instead.
fn uncached_import_body(
    types: &Types<'_>,
    m: &Method,
    id: usize,
    name: &str,
    prefix: &str,
) -> String {
    let sig = rust_sig(types, m);
    let guest = "crate::wire::guest";
    if let Some((root, _, _)) = super::FILE_ROOTS
        .iter()
        .find(|(_, owner, name)| *owner == m.owner && *name == m.name)
    {
        return format!("{sig} {{ &FileGuest({root}) }}");
    }
    if let Ty::Dyn(_, mutable) = &m.ret {
        let body = if *mutable {
            "::std::boxed::Box::leak(::std::boxed::Box::new(Guest))"
        } else {
            "&Guest"
        };
        return format!("{sig} {{ {body} }}");
    }
    if let Some((target, mutable, error)) = super::fallible_frame_accessor(m) {
        let error = rust_ty(types, error, false);
        let value = if mutable {
            format!(
                "::std::boxed::Box::leak(::std::boxed::Box::new(Guest)) as &mut dyn {}",
                trait_path(target)
            )
        } else {
            format!("&Guest as &dyn {}", trait_path(target))
        };
        return format!(
            "{sig} {{ let w = {guest}::begin(); let r = host_import!({name:?}, {id}u32, w); let answer: Result<(), {error}> = r.take().expect(\"the host answered with an invalid frame-access result\"); answer.map(|()| {value}) }}"
        );
    }
    let mut put = String::new();
    let mut back = Vec::new();
    let mut visitor_param = None;
    for (i, (_, ty)) in m.params.iter().enumerate() {
        if mutable_scalar(ty) {
            back.push((i, held(types, ty).unwrap()));
        }
        match ty {
            Ty::Dyn(..) => {}
            Ty::StrPairVisitor => {
                if visitor_param.is_some()
                    || !matches!(&m.ret, Ty::Result(ok, _) if **ok == Ty::Unit)
                {
                    return format!(
                        "{sig} {{ {guest}::unsupported(\"{}::{}\") }}",
                        m.owner, m.name
                    );
                }
                visitor_param = Some(i);
            }
            Ty::Handler(..) => put.push_str(&format!("w.put_owned(p{i});")),
            ty if has_frame(ty) || (matches!(ty, Ty::Ref(_, true)) && !mutable_scalar(ty)) => {
                return format!(
                    "{sig} {{ {guest}::unsupported(\"{}::{}\") }}",
                    m.owner, m.name
                );
            }
            ty if (has_ref_in_data(ty) && lend(types, ty, "p").is_none())
                || (lifetime_def(types, ty) && snapshot(types, ty, "p").is_none()) =>
            {
                return format!(
                    "{sig} {{ {guest}::unsupported(\"{}::{}\") }}",
                    m.owner, m.name
                );
            }
            ty if lifetime_def(types, ty) => {
                put.push_str(&snapshot(types, ty, &format!("p{i}")).unwrap());
            }
            Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice) => {
                put.push_str(&format!("w.put(p{i});"))
            }
            Ty::Option(inner)
                if matches!(
                    **inner,
                    Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice)
                ) =>
            {
                put.push_str(&format!("w.put_opt(p{i});"))
            }
            _ => put.push_str(&format!("w.put_owned(p{i});")),
        }
    }
    let lent =
        held_in(types, &m.ret, true).and_then(|owned| Some((owned, lend_ret(&m.ret, "answer")?)));
    let (Some((owned, lent)), false) = (lent, has_frame(&m.ret)) else {
        return format!(
            "{sig} {{ {guest}::unsupported(\"{}::{}\") }}",
            m.owner, m.name
        );
    };
    let static_string = m.ret == Ty::Str(Str::Static);
    let (owned, lent, take_method) = if static_string {
        (
            "&'static str".to_string(),
            "answer".to_string(),
            "take_static",
        )
    } else {
        (owned, lent, "take")
    };
    let prefix = if static_string {
        format!("{prefix} w.put(&{guest}::static_ack());")
    } else {
        prefix.to_string()
    };
    let take = if let Some(vi) = visitor_param {
        let Ty::Result(_, err) = &m.ret else {
            unreachable!("visitor_param requires Result<(), E>");
        };
        let err_ty = held_in(types, err, true).unwrap();
        format!(
            "let answer: Result<Vec<(String, String)>, {err_ty}> = r.take().expect(\"the host answered with a value of the wrong type\"); answer.map(|pairs| {{ for (k, v) in &pairs {{ p{vi}(k, v); }} }})"
        )
    } else if !back.is_empty() {
        let shape = back
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let apply = back
            .iter()
            .enumerate()
            .map(|(n, (i, _))| format!("*p{i}=back.{n};"))
            .collect::<String>();
        format!(
            "let (answer,back):({owned},({shape},))=r.{take_method}().expect(\"the host answered with a value of the wrong type\"); let answer={lent}; {apply} answer"
        )
    } else if static_string {
        "let (answer,()):(&'static str,())=r.take_static().expect(\"the host answered with an invalid static string\"); answer".to_string()
    } else if m.ret == Ty::Unit {
        String::new()
    } else {
        format!(
            "let answer: {owned} = r.take().expect(\"the host answered with a value of the wrong type\"); {lent}"
        )
    };
    format!(
        "{sig} {{ let mut w = {guest}::begin(); {prefix} {put} let r = host_import!({name:?}, {id}u32, w); {take} }}"
    )
}

/// The type a decoded argument is held as: the owned form of a borrowed one.
fn held_in(types: &Types<'_>, ty: &Ty, statics: bool) -> Option<String> {
    Some(match ty {
        Ty::Str(Str::Borrowed) => "String".into(),
        Ty::List(item, List::Slice) => format!("Vec<{}>", held_in(types, item, statics)?),
        Ty::Ref(inner, _) => held_in(types, inner, statics)?,
        Ty::Str(Str::Static) if statics => "String".into(),
        Ty::Named(def) if types.defs[*def].lifetimes != 0 => {
            let fields = types.defs[*def].borrowed.fields()?;
            format!(
                "({},)",
                fields
                    .iter()
                    .map(|f| held_in(types, &f.ty, statics))
                    .collect::<Option<Vec<_>>>()?
                    .join(",")
            )
        }
        Ty::Dyn(..) | Ty::StrPairVisitor => return None,
        Ty::Handler(..) => rust_ty(types, ty, false),
        Ty::Tuple(items) => format!(
            "({},)",
            items
                .iter()
                .map(|t| held_in(types, t, statics))
                .collect::<Option<Vec<_>>>()?
                .join(", ")
        ),
        Ty::Array(item, n) => format!("[{}; {n}]", held_in(types, item, statics)?),
        Ty::Option(inner) => format!("Option<{}>", held_in(types, inner, statics)?),
        Ty::Result(ok, err) => format!(
            "Result<{}, {}>",
            held_in(types, ok, statics)?,
            held_in(types, err, statics)?
        ),
        Ty::List(item, List::Vec) => format!("Vec<{}>", held_in(types, item, statics)?),
        other => rust_ty(types, other, false),
    })
}

pub(super) fn frame_cases<'t>(types: &'t Types<'_>, def: usize) -> Option<&'t [super::ty::Case]> {
    let super::ty::BorrowedShape::Variant(cases) = &types.defs[def].borrowed else {
        return None;
    };
    Some(cases.as_slice())
}
pub(super) fn held(types: &Types<'_>, ty: &Ty) -> Option<String> {
    held_in(types, ty, false)
}

/// How a field of a borrowed record is read into one: the expression building it from `local`,
/// the local's owned type, and whether the mod may change it (so it is sent back).
pub(super) struct Lent {
    pub(super) owned: String,
    pub(super) expr: String,
    pub(super) mutable: bool,
}

fn reborrow(types: &Types<'_>, ty: &Ty, place: &str) -> Option<String> {
    Some(match ty {
        Ty::Prim(..) | Ty::Wide(..) | Ty::Unit | Ty::Str(Str::Static) => place.to_owned(),
        Ty::Str(Str::Borrowed) => format!("({place}).as_str()"),
        Ty::Str(Str::Owned) => format!("({place}).clone()"),
        Ty::Named(d) if types.defs[*d].lifetimes != 0 => {
            let fields = types.defs[*d].borrowed.fields()?;
            format!(
                "mod_api::__wire_record_{d}({})",
                fields
                    .iter()
                    .enumerate()
                    .map(|(i, f)| reborrow(types, &f.ty, &format!("({place}).{i}")))
                    .collect::<Option<Vec<_>>>()?
                    .join(",")
            )
        }
        Ty::Ref(_, false) if !lifetime_def(types, ty) => format!("&({place})"),
        Ty::Array(t, _) => format!(
            "std::array::from_fn(|i| {})",
            reborrow(types, t, &format!("({place})[i]"))?
        ),
        Ty::List(_, List::Slice) => format!("({place}).as_slice()"),
        Ty::Option(t) => format!("({place}).as_ref().map(|x|{})", reborrow(types, t, "*x")?),
        Ty::Tuple(v) => format!(
            "({},)",
            v.iter()
                .enumerate()
                .map(|(i, t)| reborrow(types, t, &format!("({place}).{i}")))
                .collect::<Option<Vec<_>>>()?
                .join(",")
        ),
        _ if !lifetime_def(types, ty) => format!("({place}).clone()"),
        _ => return None,
    })
}
/// Writes a borrowed record tree directly in ordinary Wire order, without cloning its data.
pub(super) fn snapshot(types: &Types<'_>, ty: &Ty, place: &str) -> Option<String> {
    Some(match ty {
        Ty::Named(d) if types.defs[*d].lifetimes != 0 => {
            let fields = types.defs[*d].borrowed.fields()?;
            fields
                .iter()
                .map(|f| snapshot(types, &f.ty, &format!("({place}).{}", f.rust)))
                .collect::<Option<Vec<_>>>()?
                .join("")
                .to_string()
        }
        Ty::Ref(t, _) => snapshot(types, t, &format!("*({place})"))?,
        Ty::Option(t) => format!(
            "match &({place}) {{ Some(x) => {{ w.put(&crate::wire::OPTION_SOME); {} }}, None => w.put(&crate::wire::OPTION_NONE) }}",
            snapshot(types, t, "*x")?
        ),
        Ty::Array(t, _) => format!("for x in &({place}) {{ {} }}", snapshot(types, t, "*x")?),
        Ty::Str(Str::Borrowed) => format!("w.put({place});"),
        _ if !lifetime_def(types, ty) => format!("w.put(&({place}));"),
        _ => return None,
    })
}
pub(super) fn lend(types: &Types<'_>, ty: &Ty, local: &str) -> Option<Lent> {
    let (owned, expr, mutable) = match ty {
        ty if lifetime_def(types, ty) => (held(types, ty)?, reborrow(types, ty, local)?, false),
        Ty::Ref(inner, m) if !matches!(**inner, Ty::Dyn(..)) => (
            held(types, inner)?,
            format!("&{}{local}", if *m { "mut " } else { "" }),
            *m,
        ),
        Ty::Str(Str::Borrowed) => ("String".into(), format!("&{local}"), false),
        Ty::List(item, List::Slice) if has_ref_in_data(ty) => (
            held(types, ty)?,
            format!(
                "&{local}.iter().map(|x|{}).collect::<Vec<_>>()",
                reborrow(types, item, "*x")?
            ),
            false,
        ),
        Ty::List(_, List::Slice) => (held(types, ty)?, format!("&{local}"), false),
        Ty::Option(inner) => match &**inner {
            Ty::Ref(t, m) => (
                format!("Option<{}>", held(types, t)?),
                format!("{local}.as_{}ref()", if *m { "m" } else { "" })
                    .replace("as_mref", "as_mut"),
                *m,
            ),
            Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice) => {
                (held(types, ty)?, format!("{local}.as_deref()"), false)
            }
            _ if has_ref_in_data(ty) => (held(types, ty)?, reborrow(types, ty, local)?, false),
            _ => (held(types, ty)?, local.to_string(), true),
        },
        _ if has_ref_in_data(ty) => (held(types, ty)?, reborrow(types, ty, local)?, false),
        _ => (held(types, ty)?, local.to_string(), true),
    };
    Some(Lent {
        owned,
        expr,
        mutable,
    })
}

pub(super) struct Writeback {
    pub(super) local: String,
    pub(super) path: String,
    pub(super) owned: String,
    pub(super) reference: bool,
    pub(super) optional: bool,
    pub(super) view: bool,
    pub(super) append: bool,
}
/// Writable leaves in wire order, shared by the guest's reply and host's atomic apply.
pub(super) fn writeback_fields(
    types: &Types<'_>,
    def: usize,
    name: &str,
    mutable: bool,
) -> Option<Vec<Writeback>> {
    if frame_cases(types, def).is_some() || types.defs[def].projection.is_some() {
        return Some(Vec::new());
    }
    let fields = types.defs[def].borrow_fields()?;
    let mut own = Vec::new();
    let mut refs = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        let local = format!("{name}_{i}");
        if matches!(f.ty, Ty::Dyn(..)) {
            continue;
        }
        let (inner, m) = match &f.ty {
            Ty::Ref(t, m) => (&**t, *m),
            ty => (ty, true),
        };
        if let Ty::Named(d) = inner
            && frame_cases(types, *d).is_some()
        {
            continue;
        }
        if let Ty::Named(d) = inner
            && let Some(view) = &types.defs[*d].view
        {
            if mutable && view.mutable {
                own.push(Writeback {
                    local,
                    path: format!("{name}.{}", f.rust),
                    owned: rust_ty(types, &view.snapshot, false),
                    reference: false,
                    optional: false,
                    view: true,
                    append: false,
                });
            }
            continue;
        }
        if let Ty::Named(d) = inner
            && types.defs[*d].lifetimes != 0
        {
            for mut leaf in writeback_fields(types, *d, &local, mutable && m)? {
                leaf.path = leaf.path.replacen(&local, &format!("{name}.{}", f.rust), 1);
                own.push(leaf);
            }
            continue;
        }
        if matches!(&f.ty, Ty::Option(t) if matches!(&**t, Ty::Ref(inner, false) if lifetime_def(types, inner)))
        {
            continue;
        }
        let lent = lend(types, &f.ty, &local)?;
        if mutable && lent.mutable {
            let by_ref = matches!(f.ty, Ty::Ref(..) | Ty::Option(..)) && lent.expr != local;
            let leaf = Writeback {
                local,
                path: format!("{name}.{}", f.rust),
                owned: lent.owned,
                reference: matches!(f.ty, Ty::Ref(_, true)),
                optional: matches!(&f.ty,Ty::Option(t) if matches!(**t,Ty::Ref(_,true))),
                view: false,
                append: types.defs[def]
                    .append
                    .as_ref()
                    .is_some_and(|a| a.field == i),
            };
            if by_ref {
                refs.push(leaf);
            } else {
                own.push(leaf);
            }
        }
    }
    own.extend(refs);
    if types.defs[def].rust.ends_with("BlockEntityTickEvent") {
        own.sort_by_key(|leaf| !leaf.path.ends_with(".reply"));
    }
    Some(own)
}

fn borrowed(
    types: &Types<'_>,
    def: usize,
    name: &str,
    mutable: bool,
) -> Option<(String, String, String)> {
    borrowed_prepared(types, def, name, mutable, None)
}
fn borrowed_prepared(
    types: &Types<'_>,
    def: usize,
    name: &str,
    mutable: bool,
    prepared: Option<(&str, &str)>,
) -> Option<(String, String, String)> {
    let d = &types.defs[def];
    if let Some(cases) = frame_cases(types, def) {
        let mut arms = String::new();
        for (i, case) in cases.iter().enumerate() {
            let v = &case.payload;
            let Ty::Dyn(_, m) = &v[0] else { unreachable!() };
            write!(
                arms,
                "{i} => {}::{}(&{}{name}_frame),",
                d.rust,
                case.rust,
                if *m { "mut " } else { "" }
            )
            .unwrap();
        }
        let read = format!(
            "let mut {name}_frame=Guest; let {name}=match input.take::<u32>()? {{ {arms} tag=>return Err(crate::wire::WireError::Tag(tag)) }};"
        );
        return Some((read, name.into(), String::new()));
    }
    if let Some(view) = &d.view {
        let pointee = rust_ty(types, &view.pointee, false);
        let read = format!(
            "let mut {name}_held: {pointee} = input.take()?; let mut {name} = {}::new(&{}{name}_held);",
            d.rust,
            if view.mutable { "mut " } else { "" }
        );
        return Some((
            read,
            name.into(),
            format!("{name}.__wire_put_snapshot(out);"),
        ));
    }
    let fields = d.borrow_fields()?;
    let (mut read, mut build, mut back) = (String::new(), Vec::new(), String::new());
    for (i, f) in fields.iter().enumerate() {
        let local = format!("{name}_{i}");
        if let Some((hook, field)) = prepared
            && f.rust == field
        {
            writeln!(read, "let {local}_slot:u32=input.take()?; let {local}_generation:u32=input.take()?; let {local}=PREPARED_{}.with(|slots| slots.borrow().borrow({local}_slot,{local}_generation))?;", hook.to_uppercase()).unwrap();
            build.push(format!("{}: &{local}.0", f.rust));
            continue;
        }
        if prepared.is_some() && f.rust == "slot" {
            let slots = super::prepared::SLOTS;
            writeln!(read,"let {local}_id:u32=input.take()?; let {local}= {slots:?}.get({local}_id as usize).copied().ok_or(crate::wire::WireError::Invalid(\"unknown equipment slot\"))?;").unwrap();
            build.push(format!("{}: {local}", f.rust));
            continue;
        }
        if let Some((_, field)) = prepared
            && f.rust == "kind"
        {
            let at = fields.iter().position(|f| f.rust == field)?;
            writeln!(read,"let {local}_id:u32=input.take()?; let {local}={name}_{at}.1.get({local}_id as usize).ok_or(crate::wire::WireError::Invalid(\"unknown prepared entity kind\"))?;").unwrap();
            build.push(format!("{}: {local}.as_str()", f.rust));
            continue;
        }
        // A frame object the event carries is the guest's own, never sent.
        if let Ty::Dyn(_, m) = &f.ty {
            writeln!(read, "let mut {local} = Guest;").unwrap();
            build.push(format!(
                "{}: &{}{local}",
                f.rust,
                if *m { "mut " } else { "" }
            ));
            continue;
        }
        // An event inside the event is read the same way, down to its own fields.
        let nested = match &f.ty {
            Ty::Ref(t, m) => Some((&**t, *m, true)),
            ty => Some((ty, mutable, false)),
        };
        if let Some((Ty::Named(d), m, by_ref)) = nested
            && types.defs[*d].lifetimes != 0
        {
            let (inner, expr, send) = borrowed(types, *d, &local, m)?;
            read.push_str(&inner);
            let m = if m { "mut " } else { "" };
            build.push(format!(
                "{}: {}{expr}",
                f.rust,
                if by_ref {
                    format!("&{m}")
                } else {
                    String::new()
                }
            ));
            let _ = send;
            continue;
        }
        // Optional references to borrowed records need a local record before borrowing it.
        if let Ty::Option(t) = &f.ty
            && let Ty::Ref(inner, false) = &**t
            && lifetime_def(types, inner)
        {
            let owned = held(types, &f.ty)?;
            let rebuilt = reborrow(types, inner, "*x")?;
            write!(read, "let {local}_held: {owned} = input.take()?; let {local} = {local}_held.as_ref().map(|x| {rebuilt});").unwrap();
            build.push(format!("{}: {local}.as_ref()", f.rust));
            continue;
        }
        let lent = lend(types, &f.ty, &local)?;
        let m = if matches!(f.ty, Ty::Ref(_, true))
            || matches!(&f.ty, Ty::Option(t) if matches!(**t, Ty::Ref(_, true)))
        {
            "mut "
        } else {
            ""
        };
        writeln!(read, "let {m}{local}: {} = input.take()?;", lent.owned).unwrap();
        build.push(format!("{}: {}", f.rust, lent.expr));
    }
    for leaf in writeback_fields(types, def, name, mutable)? {
        if leaf.append {
            write!(back, "out.put({name}.__wire_changes());").unwrap();
        } else if leaf.optional {
            write!(back, "out.put_opt({}.as_deref());", leaf.path).unwrap();
        } else if leaf.view {
            if d.rust.ends_with("BlockEntityTickEvent") {
                write!(back, "if *{name}.reply == crate::BlockEntityTickReply::Changed {{ {}.__wire_put_snapshot(out); }}", leaf.path).unwrap();
            } else {
                write!(back, "{}.__wire_put_snapshot(out);", leaf.path).unwrap();
            }
        } else {
            write!(
                back,
                "out.put(&{});",
                if leaf.reference {
                    format!("*{}", leaf.path)
                } else {
                    leaf.path
                }
            )
            .unwrap();
        }
    }
    let m = if mutable { "mut " } else { "" };
    if d.projection.is_some() {
        let args = build
            .iter()
            .map(|f| f.split_once(": ").unwrap().1)
            .collect::<Vec<_>>()
            .join(",");
        read.push_str(&format!(
            "let {m}{name} = {}::__wire_from_fields({args});",
            d.rust
        ));
    } else if matches!(d.borrowed, super::ty::BorrowedShape::TupleRecord(_)) {
        read.push_str(&format!(
            "let {m}{name} = {} {{ {} }};",
            d.rust,
            build.join(", ")
        ));
    } else {
        let args = build
            .iter()
            .map(|field| field.split_once(": ").unwrap().1)
            .collect::<Vec<_>>()
            .join(", ");
        read.push_str(&format!(
            "let {m}{name} = crate::__wire_record_{def}({args});"
        ));
    }
    Some((read, name.to_string(), back))
}

/// The export a mod answers with the hooks it listens to: they cross as names, which stay
/// the same across builds, and the game maps them to its own ids.
fn is_subscription(m: &Method) -> bool {
    super::SUBSCRIBED
        .iter()
        .any(|(owner, name)| *owner == m.owner && *name == m.name)
}

/// `hook_name`: a hook's name by its id, as a mod sends its subscriptions.
pub(super) fn hook_names(hooks: &[(String, String)]) -> String {
    let arms: String = hooks
        .iter()
        .map(|(variant, name)| format!("crate::HookId::{variant} => \"{name}\","))
        .collect();
    format!("pub fn hook_name(id: crate::HookId) -> &'static str {{ match id {{ {arms} }} }}\n")
}

/// Whether an export has what its dispatch arm needs: every argument decodes to an owned value
/// or is the frame's host, and the answer is owned.
pub(super) fn dispatchable(types: &Types<'_>, m: &Method) -> bool {
    is_subscription(m)
        || !has_frame(&m.ret)
            && !borrowed_ret(&m.ret)
            && m.params.iter().all(|(_, ty)| match ty {
                Ty::Dyn(..) => true,
                Ty::Ref(inner, m) => match &**inner {
                    Ty::Named(d) if types.defs[*d].lifetimes != 0 => {
                        borrowed(types, *d, "e", *m).is_some()
                    }
                    _ => held(types, ty).is_some(),
                },
                Ty::Named(d) if types.defs[*d].lifetimes != 0 => {
                    borrowed(types, *d, "e", false).is_some()
                }
                _ => held(types, ty).is_some(),
            })
}

/// The guest's `hook`: one arm for every export a mod can be called through, reading the
/// arguments from the buffer, calling the mod, and writing the answer then each `&mut`
/// argument back whole (the host takes from it the fields a mod may change). The arms'
/// ids are the exports' name hashes (`names::export_id`); the exports that need more than
/// that are returned by name.
pub(super) fn dispatch(
    types: &Types<'_>,
    methods: &[Method],
    prepared: &[(String, String)],
) -> (String, Vec<String>) {
    let all: Vec<&Method> = methods
        .iter()
        .filter(|m| exports().contains(&m.owner))
        .collect();
    let mut arms = String::new();
    let mut preparation = String::new();
    let mut apart = Vec::new();
    for m in &all {
        let id = super::names::export_id(m.owner, &m.name);
        if !dispatchable(types, m) {
            apart.push(format!("{}::{}", m.owner, m.name));
            continue;
        }
        let receiver = match super::mod_receiver(m.owner) {
            Some(receiver) => receiver.to_string(),
            None => format!(
                "crate::wire::guest::handler::<dyn {}>(input.take()?)?",
                trait_path(m.owner)
            ),
        };
        let prepared_parameter = prepared
            .iter()
            .find(|(hook, _)| hook == &m.name)
            .map(|(hook, field)| (hook.as_str(), field.as_str()));
        if let Some((hook, _)) = prepared_parameter {
            let upper = hook.to_uppercase();
            let prepare = super::prepared::PREPARE;
            let release = super::prepared::RELEASE;
            writeln!(preparation, "thread_local! {{ static PREPARED_{upper}: std::cell::RefCell<crate::wire::guest::PreparedSlots<(crate::ItemStack,Vec<String>,std::rc::Rc<crate::__private::EquipReadSet>)>> = std::cell::RefCell::default(); }}").unwrap();
            writeln!(preparation, "#[cfg(target_arch=\"wasm32\")] #[unsafe(export_name=\"prepare_{hook}\")] pub extern \"C\" fn entry_prepare_{hook}()->u64 {{ let (p,n)=crate::wire::guest::run({prepare}); (p as usize as u64)<<32 | u64::from(n) }}").unwrap();
            writeln!(preparation, "#[cfg(target_arch=\"wasm32\")] #[unsafe(export_name=\"ask_{hook}\")] pub extern \"C\" fn entry_ask_{hook}()->u64 {{ let (p,n)=crate::wire::guest::run({id}); (p as usize as u64)<<32 | u64::from(n) }}").unwrap();
            writeln!(preparation, "#[cfg(target_arch=\"wasm32\")] #[unsafe(export_name=\"release_{hook}\")] pub extern \"C\" fn entry_release_{hook}()->u64 {{ let (p,n)=crate::wire::guest::run({release}); (p as usize as u64)<<32 | u64::from(n) }}").unwrap();
            writeln!(arms, "{prepare} => {{ let slot:u32=input.take()?; let generation:u32=input.take()?; let stack:crate::ItemStack=input.take()?; let kinds:Vec<String>=input.take()?; let reads:Vec<crate::EquipReadRow>=input.take()?; if !input.rest().is_empty() {{ return Err(crate::wire::WireError::Trailing); }} PREPARED_{upper}.with(|slots| slots.borrow_mut().prepare(slot,generation,(stack,kinds,std::rc::Rc::new(crate::__private::EquipReadSet::new(reads)))))?; out.put(&(slot,generation)); }}, {release} => {{ let slot:u32=input.take()?; let generation:u32=input.take()?; if !input.rest().is_empty() {{ return Err(crate::wire::WireError::Trailing); }} PREPARED_{upper}.with(|slots| slots.borrow_mut().release(slot,generation))?; }}").unwrap();
        }
        let mut body = String::new();
        let mut args = Vec::new();
        let mut back = String::new();
        for (i, (_, ty)) in m.params.iter().enumerate() {
            match ty {
                Ty::Dyn(_, true) => args.push("&mut host".to_string()),
                Ty::Dyn(..) => args.push("&host".to_string()),
                Ty::Named(d) if types.defs[*d].lifetimes != 0 => {
                    let (read, name, _) = borrowed(types, *d, &format!("p{i}"), false).unwrap();
                    body.push_str(&read);
                    args.push(name);
                }
                Ty::Ref(inner, m) if matches!(&**inner, Ty::Named(d) if types.defs[*d].lifetimes != 0) =>
                {
                    let Ty::Named(d) = &**inner else {
                        unreachable!()
                    };
                    let (read, name, send) =
                        borrowed_prepared(types, *d, &format!("p{i}"), *m, prepared_parameter)
                            .unwrap();
                    writeln!(body, "{read}").unwrap();
                    args.push(format!("&{}{name}", if *m { "mut " } else { "" }));
                    back.push_str(&send);
                }
                Ty::Ref(_, true) => {
                    writeln!(
                        body,
                        "let mut p{i}: {} = input.take()?;",
                        held(types, ty).unwrap()
                    )
                    .unwrap();
                    args.push(format!("&mut p{i}"));
                    write!(back, "out.put(&p{i});").unwrap();
                }
                Ty::Ref(..) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice) => {
                    writeln!(
                        body,
                        "let p{i}: {} = input.take()?;",
                        held(types, ty).unwrap()
                    )
                    .unwrap();
                    args.push(format!("&p{i}"));
                }
                // An optional borrow (`Option<&PosedParts>`) arrives owned and is lent again.
                Ty::Option(inner)
                    if matches!(
                        **inner,
                        Ty::Ref(_, false) | Ty::Str(Str::Borrowed) | Ty::List(_, List::Slice)
                    ) =>
                {
                    writeln!(
                        body,
                        "let p{i}: {} = input.take()?;",
                        held(types, ty).unwrap()
                    )
                    .unwrap();
                    let lend = if matches!(**inner, Ty::Ref(..)) {
                        "as_ref"
                    } else {
                        "as_deref"
                    };
                    args.push(format!("p{i}.{lend}()"));
                }
                _ => {
                    writeln!(
                        body,
                        "let p{i}: {} = input.take()?;",
                        held(types, ty).unwrap()
                    )
                    .unwrap();
                    args.push(format!("p{i}"));
                }
            }
        }
        if prepared_parameter.is_some() {
            body.push_str("let _reads=crate::__private::enter_equip_reads(std::rc::Rc::clone(&p1_0.2),p1.entity.entity());");
        }
        let call = format!("receiver.{}({})", m.name, args.join(", "));
        let answer = if m.owner == "Hooks" && m.name == "subscribed" {
            format!(
                "{call}.iter().flatten().map(|id| {{ let listener = receiver.listeners().iter().find(|l| l.hook.is_some_and(|h| h as usize == *id as usize)); (hook_name(*id).to_string(), listener.map_or(0, |l| l.priority), listener.is_some_and(|l| l.receive_cancelled)) }}).collect::<crate::wire::SubscribedAnswer>()"
            )
        } else if is_subscription(m) {
            format!(
                "{call}.iter().flatten().map(|id| hook_name(*id).to_string()).collect::<crate::wire::SubscriptionAnswer>()"
            )
        } else {
            call
        };
        if m.owner == "Hooks" && m.name == "register" {
            back.push_str("for warning in crate::__private::take_registration_warnings(&p1) { crate::RegistrationRefusalRegistrar::registration_warning(&mut host, warning); } if let Some(reason) = crate::__private::take_registration_refusal(&p1) { crate::RegistrationRefusalRegistrar::registration_refusal(&mut host, reason); }");
        }
        writeln!(
            arms,
            "{id} => {{ let receiver = {receiver}; {body} let answer = {answer}; out.put_owned(answer); {back} }}"
        )
        .unwrap();
    }
    let code = format!(
        "// @generated by horizon-mod-api-gen; do not edit.\n{preparation}\npub fn hook(id: u32, input: &mut crate::wire::Reader<'_>, out: &mut crate::wire::Writer) -> Result<(), crate::wire::WireError> {{\nlet mut host = Guest;\nmatch id {{\n{arms}_ => return Err(crate::wire::WireError::Tag(id)) }}\nOk(())\n}}\n"
    );
    (code, apart)
}

#[test]
#[ignore = "daily"]
fn a_reborrowed_array_has_no_redundant_parentheses() {
    // `-D warnings` lint jobs refuse `unused_parens` in the generated host.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let generated = crate::sources(&root, crate::FillMode::Require).unwrap();
    let included = [
        ("mod_api_generated.rs", generated.hooks.as_str()),
        ("mod_api_generated_host.rs", generated.host.as_str()),
        ("mod_api_host_areas.rs", generated.areas.as_str()),
    ];
    let types = Types::new(crate::index::Index::new(&root, &included)).unwrap();
    let cube = Ty::Option(Box::new(Ty::Array(Box::new(Ty::Prim("f32")), 4)));
    assert_eq!(
        reborrow(&types, &cube, "p1").unwrap(),
        "(p1).as_ref().map(|x|std::array::from_fn(|i| (*x)[i]))"
    );
    assert_eq!(
        reborrow(&types, &Ty::Prim("u32"), "(p1).3").unwrap(),
        "(p1).3"
    );
}
