//! Host method declarations; access defaults and game forwarders are generated.
#![allow(unused_variables)]
use crate::*;
/// The host's methods both sides share of the `client_view` area, implemented by the game and reached through [`Host`].
#[horizon_mod_api_macros::host_area]
pub trait ClientViewHost {
    /// Side: both.
    /// Collision boxes in block-local coordinates with an empty collision context.
    #[access(WorldOnly)]
    fn block_collision(&self, pos: [i32; 3]) -> Vec<[f64; 6]>;
}
/// The client host's methods of the `client_view` area, implemented by the game and reached through [`crate::ClientHost`].
#[horizon_mod_api_macros::host_area]
pub trait ClientViewClientHost {
    /// Side: client.
    /// Read effective HUD visibility independently of first-person hands.
    #[access(ClientSetup)]
    fn hud_mode(&self) -> HudMode;
    /// Side: client.
    /// Whether F3's debug screen leaves `corner` free this frame for a box `render_gui_post`
    /// places: false for a corner it takes (`DebugScreenOverlay`), both top corners while it
    /// is open (its left and right columns) and a bottom corner while one of its charts is
    /// drawn there. Only F3: read [`Self::hud_mode`] for whether the HUD is drawn at all (F1).
    #[access(ClientSetup)]
    fn native_corner_shown(&self, corner: Corner) -> bool;
    /// Side: client.
    /// Whether the debug overlay will draw this frame (`DebugScreenOverlay.showDebugScreen`):
    /// true when any debug entry is enabled (including always-on entries while F3 is off) and
    /// either the HUD is not hidden or a screen is open.
    #[access(ClientSetup)]
    fn debug_overlay_visible(&self) -> bool;
    /// Side: client.
    /// Select HUD and hand visibility, including after vanilla F1 input handling.
    /// Other first-person hand restrictions and render cancellation still apply.
    #[access(ClientSetup)]
    fn set_hud_mode(&mut self, mode: HudMode);
    /// Side: client.
    /// Which contextual bar the HUD shows above the hotbar now
    /// (`Hud.nextContextualInfoState`): the jump bar while a controlled
    /// jumpable mount is charging or recharging (or whenever one is ridden
    /// and no waypoints are tracked), else the experience bar while
    /// experience changed in the last 100 ticks or an experience-bar pin is
    /// in force, else the locator bar while the server tracks waypoints,
    /// else the experience bar in survival and adventure, else `Empty`.
    /// `Empty` outside a client world. This is the choice the
    /// `minecraft:contextual_info_bar` layer body branches on, pin included,
    /// so a mod painting in `gui_layer_post` can gate on it instead of
    /// re-deriving the choice from the waypoint, mount and experience reads.
    /// It reports the choice, not whether the HUD is drawn: F1 and the other
    /// visibility gates still apply to the drawing.
    #[access(ClientSetup)]
    fn current_contextual_bar(&self) -> ContextualBar;
    /// Side: client.
    /// Pins the experience bar as the contextual bar for as long as the
    /// calling mod keeps the pin, or releases the calling mod's pin with
    /// `false`. While any enabled mod pins it, the experience bar wins over
    /// the locator bar even when no experience changed recently, as if
    /// `Hud.willPrioritizeExperienceInfo` were always true; the level number
    /// draws as it does for the recent-change bar. The pin never beats the
    /// jump bar: while the player controls a jumpable mount the pin is
    /// suppressed and the vanilla choice stands, and it takes effect again
    /// on dismount. It also does nothing where there is no experience bar to
    /// show (creative and spectator keep the locator bar or `Empty`). The
    /// pin changes only which bar wins: experience gain, the 100-tick
    /// recent-change window and the locator bar's own tracking are
    /// untouched, and releasing the last pin returns to the vanilla choice
    /// at once. Each mod holds its own pin, so one mod releasing does not
    /// unpin another's; a disabled mod's pin does not count. Call it from a
    /// tick or setup when the setting changes, not from a draw hook.
    /// Returns `false`, recording nothing, when the call is not a mod's or
    /// not on the client window; `true` means the calling mod's pin state
    /// was recorded, not that the experience bar is the one showing now.
    #[access(ClientSetup)]
    fn set_experience_bar_pinned(&mut self, pinned: bool) -> bool;
    /// Side: client.
    /// Show styled `line` in this client's action bar, replacing the previous overlay
    /// message and restarting its normal 60-tick lifetime. Available while playing,
    /// including from local key callbacks on a remote server; sends nothing to the server.
    /// An invalid component returns [`TextFormError`] without changing the overlay.
    #[access(WorldOnly)]
    fn show_action_bar(&mut self, line: Text) -> Result<(), TextFormError>;
    /// Side: client.
    /// The window's camera type (`Options.getCameraType`), including its latest pending request.
    #[access(ClientSetup)]
    fn camera_type(&self) -> CameraType;
    /// Side: client.
    /// Request the window's camera type without cycling, also from shared-host callbacks.
    /// The last request wins and [`Self::camera_type`] reports it immediately. Requests before
    /// or during `camera_pose` apply to that frame's camera, FOV and spectator post effects;
    /// later requests apply at the next frame's camera extraction. Explicit pose overrides
    /// remain unchanged when vanilla placement is refreshed. No cycle hook is emitted.
    #[access(WorldOnly)]
    fn set_camera_type(&self, camera_type: CameraType);
    /// Side: client.
    /// The applied client pause state, not whether a pause screen is open.
    #[access(ClientSetup)]
    fn is_paused(&self) -> bool;
    /// Side: client.
    /// The clock of the world this window shows, for client mods: its game
    /// time and time of day as the server last sent them
    /// (`ClientboundSetTimePacket`), advanced each tick between packets; none
    /// on the title screen.
    #[access(ClientSetup)]
    fn clock(&self) -> Option<Clock>;
    /// Side: client.
    /// The client's tick rate state as the server last synchronised it
    /// (`ClientLevel.tickRateManager`: `tickrate`, `isFrozen`, `frozenTicksToRun`).
    /// Readable once a client level exists (from login on, before the player is placed),
    /// and `None` outside a client world: on the title screen, before login, or while
    /// reconfiguring.
    #[access(ClientSetup)]
    fn tick_rate(&self) -> Option<ClientTickRate>;
    /// Side: client.
    /// The first block along the view within `distance` (at most 1024), past the loaded chunks over the distant terrain.
    #[access(ClientSetup)]
    fn raycast(&self, distance: f32) -> Option<Hit>;
    /// Side: client.
    /// The first block along the view within `RAYCAST_MAX`, and its distance.
    #[access(ClientSetup)]
    fn view_hit(&self) -> Option<(f32, Hit)>;
    /// Side: client.
    /// The most recently extracted world frame's camera, if one exists.
    /// During GUI rendering this is the current frame, including bob/spin and FOV.
    #[access(ClientSetup)]
    fn camera(&self) -> Option<Camera>;
    /// Side: client.
    /// World point `at` projected on this frame's screen (`GameRenderer.projectPointToScreen`):
    /// normalised device x and y, -1 to 1 across the screen (x to the right, y up), and depth z
    /// (reversed: nearer is larger). The view is the camera's rotation without bob or spin, as
    /// vanilla's. Unlike vanilla, None for a point behind the camera or a non-finite `at`; also None
    /// outside a world, before extraction, and between render frames. Supported during GUI,
    /// screen and world drawing after camera extraction. In GUI pixels of a [`DrawContext`] of size
    /// `[w, h]`: `((x + 1) / 2 * w, (1 - y) / 2 * h)`.
    #[access(ClientSetup)]
    fn project(&self, at: [f64; 3]) -> Option<[f32; 3]>;
    /// Side: client.
    /// The local player's item use as the client sees it: the hand, ticks used and ticks left
    /// (`isUsingItem`, `getUsedItemHand`, `getTicksUsingItem`, `getUseItemRemainingTicks`).
    /// None when the player uses no item or no client world is open. Sends nothing.
    #[access(ClientSetup)]
    fn local_item_use(&self) -> Option<ItemUse>;
    /// Side: client.
    /// Local attack charge (`Player.getAttackStrengthScale(partial)`), clamped to 0 through 1.
    /// None without a logged-in local player or when `partial` is not finite.
    #[access(ClientSetup)]
    fn local_attack_strength_scale(&self, partial: f32) -> Option<f32>;
    /// Side: client.
    /// Ticks to fully recharge the local player's melee attack at the current main-hand
    /// attack speed (`Player.getCurrentItemAttackStrengthDelay`). None without a logged-in
    /// local player.
    #[access(ClientSetup)]
    fn local_attack_strength_delay(&self) -> Option<f32>;
    /// Side: client.
    /// How far the local player has charged its mount's jump (`LocalPlayer.getJumpRidingScale`),
    /// in `0.0..=1.0`, matching the built-in jump bar. Returns `0.0` when not controlling a
    /// jumpable mount or outside a client world.
    #[access(ClientSetup)]
    fn jump_riding_scale(&self) -> f32;
    /// Side: client.
    /// The local player's sleep timer (`Player.getSleepTimer`): 0 when awake, up to 100
    /// while sleeping, and 100 through 109 during the wake fade. None without a logged-in
    /// local player.
    #[access(ClientSetup)]
    fn local_sleep_timer(&self) -> Option<u32>;
    /// Side: client.
    /// Owned snapshot of the local player's stack in `hand`, including its component patch.
    /// Use [`ItemResource::value`] with the client host to read effective components.
    /// None for an empty hand or without a logged-in local player.
    #[access(ClientSetup)]
    fn local_held_stack(&self, hand: Hand) -> Option<ItemStack>;
    /// Side: client.
    /// Fraction of the held stack's cooldown remaining (`ItemCooldowns.getCooldownPercent`
    /// at partial tick 0), respecting the stack's cooldown group. Returns 0 for an empty
    /// hand or inactive cooldown, and None without a logged-in local player.
    #[access(ClientSetup)]
    fn local_held_cooldown_percent(&self, hand: Hand) -> Option<f32>;
    /// Side: client.
    /// The held item's untranslated description key (`Item.getDescriptionId`), not the
    /// stack's display name. None for an empty hand or without a logged-in local player.
    #[access(ClientSetup)]
    fn local_held_item_translation_key(&self, hand: Hand) -> Option<String>;
    /// Side: client.
    /// Owned snapshot of the local player's stack in the slot recorded for the current use,
    /// with its component patch. None when no stack is in use or without a logged-in local
    /// player. Use [`Self::local_item_use`] for the use timing and hand.
    #[access(ClientSetup)]
    fn local_item_in_use(&self) -> Option<ItemStack>;
    /// Side: client.
    /// Turns the local player's view to `yaw` and `pitch` (degrees), as `setYRot` and `setXRot`
    /// store them: yaw as given (not wrapped; the server wraps it), pitch `% 360` then clamped to
    /// -90..90. The previous-frame angles move by the same amount, as `Entity.turn` does for the
    /// mouse, so the view doesn't jump for a frame. Sends no packet: the game's own player sync of
    /// this client tick sends the look in its one move packet, only while the camera is the player
    /// (the rotation-only packet when riding); a call after that step goes out the next tick.
    /// `NotFinite`, changing nothing, for a NaN or infinite value; `NoWorld` outside a client world.
    #[access(WorldOnly)]
    fn set_local_rotation(&mut self, yaw: f32, pitch: f32) -> Result<(), LocalRotationError>;
    /// Side: client.
    /// The entity the view follows (`Minecraft.getCameraEntity`): the entity a server attached
    /// the camera to, else the local player. None outside a client world.
    #[access(ClientSetup)]
    fn camera_entity(&self) -> Option<EntityRef>;
    /// Side: client.
    /// Each column's height by `heightmap` in the world this window shows
    /// (`LevelReader.getHeight(type, x, z)` on a client level): one above the highest block that
    /// counts on that map, from the blocks the server has sent, none for a column whose chunk this
    /// client does not hold. `Err`, reading nothing, for no client world (the title screen) or more
    /// than 65,536 columns (`MAX_COLUMNS`).
    #[access(WorldOnly)]
    fn client_surface_heights(
        &self,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
    ) -> Result<Vec<Option<i32>>, String>;
    /// Side: client.
    /// The surface of each requested `(x, z)` column, in input order (including repeats).
    /// Uses the same first free Y as `client_surface_heights`; block, biome and light are
    /// read from the client level's retained data at the surface, not from generation.
    /// None for a column whose chunk this client does not hold; never loads a chunk.
    /// `Err` without reading any column if there is no client world or more than 65,536
    /// columns (`MAX_COLUMNS`) were requested.
    #[access(WorldOnly)]
    fn client_surface_columns(
        &self,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
    ) -> Result<Vec<Option<SurfaceColumn>>, String>;
    /// Side: client.
    /// Chunk arrivals, changes and removals in the current client level (including
    /// singleplayer). Each touched key occurs once with its current residency.
    /// Pass None for a full snapshot; a cursor from another level or map, or outside
    /// the retained history, also returns a full snapshot. A stale or unavailable
    /// level handle returns None. Loads nothing.
    #[access(WorldOnly)]
    fn level_chunk_deltas(
        &self,
        level: LevelRef,
        since: Option<ChunkDeltaCursor>,
    ) -> Option<ChunkDeltas>;
    /// Side: client.
    /// For a client mod drawing a map past the loaded chunks: each column's surface as this window's far
    /// terrain (the LOD Distance setting) holds it, whether or not the chunk is loaded. It is the finest
    /// far tile sampled there, so a far column is the reduced surface of a cell up to many blocks wide, and
    /// it comes from wherever the far terrain does (this world's generator, the server's offer, the chunks
    /// kept from earlier visits). None for a column no tile covers yet, and for every
    /// column while far terrain is off or not started; the tiles follow the camera, so a column far from it
    /// can go back to None. Inside the loaded chunks read them instead (`client_surface_heights`): a tile can
    /// lag an edit. `Err`, reading nothing, for no client world (the title screen) or more than 65,536
    /// columns (`MAX_COLUMNS`).
    #[access(WorldOnly)]
    fn client_far_surface(
        &self,
        columns: &[(i32, i32)],
    ) -> Result<Vec<Option<TerrainColumn>>, String>;
    /// Side: client.
    /// Read the CPU footprints of exact far-terrain tiles by `(tile_x, tile_z, level)`.
    /// A tile's world origin is `(tile_x, tile_z) * (16 << level)`; each response
    /// corresponds to one input. `None` means that exact tile is unavailable
    /// or far terrain is off, not that its cells are empty. A ready tile still
    /// covers the terrain the renderer keeps, which can lag live chunk edits.
    /// It does not generate, request, or load anything and never substitutes
    /// another level. Returns `Err` before reading if there is no client
    /// world or more than 256 tiles (65,536 cells) were requested.
    #[access(WorldOnly)]
    fn client_lod_columns(
        &self,
        tiles: &[(i32, i32, u8)],
    ) -> Result<Vec<Option<LodTileFootprint>>, String>;
    /// Side: client.
    /// Each column's first block with a vanilla map colour, read from the blocks this
    /// client holds: from the top block of `heightmap` (one below the height
    /// [`client_surface_heights`](Self::client_surface_heights) answers), then up to
    /// `probe` blocks down; with `band`, from that y down instead (the nether's cave
    /// band, whose roof is bedrock). Answers `(y, 0xRRGGBB)` per column, the colour of
    /// `MapColor.col` for the block found, and `None` for a column whose chunk this
    /// client does not hold or whose probed blocks are all uncoloured. One call for
    /// many columns saves the per-block boundary crossing a map mod would otherwise
    /// pay. `Err`, reading nothing, for no client world (the title screen), more than
    /// 65,536 columns (`MAX_COLUMNS`), or a `probe` of 0; at most 64 blocks are probed
    /// per column.
    #[access(WorldOnly)]
    fn client_column_map_colors(
        &self,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
        probe: u8,
        band: Option<i32>,
    ) -> Result<Vec<Option<(i32, u32)>>, String>;
    /// Side: client.
    /// The block state id at each of `positions` in the world this window shows, from the
    /// chunks the server has sent: one id each, `None` for a position whose chunk this
    /// client does not hold. Turn ids into a `BlockState` with
    /// [`block_state_from_id`](crate::ClientHost::block_state_from_id) (ids repeat across a
    /// projection, so convert each once). A batch read for projection and map mods, one
    /// boundary crossing instead of one per position. `None` for all of them, reading
    /// nothing, for no client world (the title screen) or more than 65,536 positions
    /// (`MAX_COLUMNS`).
    #[access(WorldOnly)]
    fn client_block_states(&self, positions: &[[i32; 3]]) -> Option<Vec<Option<u32>>>;
    /// Side: client.
    /// For a client mod that draws a map: each column's height by `heightmap` in the world this
    /// window shows (none where its chunk is not loaded) and its blocks from `below` under that
    /// height to `above - 1` over it, bottom first (air outside the column and where it is not
    /// loaded), as indices into the states seen, with the biome's grass, foliage and water tints
    /// at the column's top (0 where it is not loaded; unblended). It is the same shape a server
    /// mod gets from `read_columns`, read from this client's own copies of the chunks, and it is
    /// one call for a whole map tile instead of a `level_block_state` for every block: a 256x256
    /// tile of surface colours costs one call, not 65,536 cross-ABI reads.
    ///
    /// `Err`, reading nothing, when no client world is open, when `below + above` is 0 or more
    /// than the level's height, or when the read would be more than 1,048,576 blocks
    /// (`MAX_READ`): read a big map in pieces, and keep each to the columns the client holds,
    /// as `client_surface_heights` reports them.
    #[access(WorldOnly)]
    fn client_read_columns(
        &self,
        columns: &[(i32, i32)],
        heightmap: Heightmap,
        range: (u32, u32),
    ) -> Result<ColumnBlocks, String>;
    /// Side: client.
    /// The entities of `level` the server tracks to this client within `radius` blocks of
    /// `origin`, nearest first, at most `limit` of them (capped at 256): each one's id, type id,
    /// position and distance. What a minimap or a radar draws, and nothing a client could not see:
    /// only entities the server sent this window, in the level it shows. The window's own player is
    /// not among them (it is not tracked to itself; read `local_player` for it). An empty list
    /// before login, for another level, or when `radius` is not finite and positive.
    #[access(WorldOnly)]
    fn client_entities_in_range(
        &self,
        level: LevelRef,
        origin: [f64; 3],
        radius: f64,
        limit: u32,
    ) -> Vec<NearbyEntity>;
    /// Side: client.
    /// Milliseconds left in this hook's guest-call budget: stop work and return the frame
    /// before the epoch deadline cuts the call short. `None` when the caller has no budget
    /// (a native mod, or an engine callback that is not a wasm hook); zero means the
    /// budget is spent. The clock starts when the wasm runtime enters the outermost call,
    /// so a listener that reads it at the top of its hook knows what it can spend.
    #[access(Metadata)]
    fn hook_budget_remaining(&self) -> Option<u32>;
    /// Side: client.
    /// The skin, cape and elytra the player list carries for the profile with `uuid` (what
    /// the server sent in its player-info update), decoded with the same rules as the
    /// game's own skin lookup, or `None` when this client has not seen that profile or its
    /// `textures` property was invalid. `signed` is the signature state the client judged;
    /// the raw signature is not kept client-side. A player entity's UUID comes from
    /// [`entity_uuid`](crate::Host::entity_uuid).
    #[access(ClientSetup)]
    fn client_player_skin(&self, uuid: u128) -> Option<PlayerTextures>;
    /// Side: client.
    /// Replaces the skin the player with `uuid` is drawn with: a 64x64 RGBA image,
    /// `64 * 64 * 4` bytes, `slim` choosing the narrow-armed model. The image goes into
    /// the client's skin atlas and stays until it is cleared, the player list goes, or
    /// the world closes; at most 64 profiles hold a mod skin at once. False for a wrong
    /// byte count, a full budget, or no client world. Only the picture changes: the
    /// player list, entities and the server keep their own skin.
    #[access(WorldOnly)]
    fn client_set_player_skin(&mut self, uuid: u128, slim: bool, rgba: &[u8]) -> bool;
    /// Side: client.
    /// Drops the skin [`client_set_player_skin`](Self::client_set_player_skin) set for
    /// `uuid`, so the listed skin returns. True when one was set.
    #[access(WorldOnly)]
    fn client_clear_player_skin(&mut self, uuid: u128) -> bool;
    /// Side: client.
    /// Replaces the cape the player with `uuid` is drawn with: a 64x32 RGBA image,
    /// `64 * 32 * 4` bytes, stored in the top half of a skin slot. It stays until it is
    /// cleared, the player list goes, or the world closes, and shares the 64-profile budget
    /// with [`client_set_player_skin`](Self::client_set_player_skin). False for a wrong
    /// byte count, a full budget, or no client world. Only the cape on screen changes.
    #[access(WorldOnly)]
    fn client_set_player_cape(&mut self, uuid: u128, rgba: &[u8]) -> bool;
    /// Side: client.
    /// Drops the cape [`client_set_player_cape`](Self::client_set_player_cape) set for
    /// `uuid`, so the listed cape returns. True when one was set.
    #[access(WorldOnly)]
    fn client_clear_player_cape(&mut self, uuid: u128) -> bool;
    /// Side: client.
    /// How far the chest or shulker box at `pos` is open this frame, 0 (closed) to 1
    /// (open), interpolated to `partial`: a chest's lid from its client ticker, a shulker
    /// box from its progress. `None` for any other block, or a position whose block entity
    /// this client does not hold. A double chest reports each half's own lid. Use it while
    /// drawing that block entity (`block_entity_submit`) to animate a model's lid the way
    /// vanilla's does.
    #[access(WorldOnly)]
    fn block_entity_openness(&self, pos: [i32; 3], partial: f32) -> Option<f32>;
    /// Side: client.
    /// Points the view at `entity` (`Minecraft.setCameraEntity`), as a server's camera packet
    /// does; the local player's own ref puts it back. True when the view now follows it; false,
    /// with nothing changed, for a stale ref, an entity this window is not shown, or one the
    /// camera cannot follow (only the local player and mobs). While the view is off the player,
    /// the player sends no moves (`LocalPlayer.isControlledCamera`). When the camera entity is
    /// removed, the view returns to the local player. A mod can also release the view by calling
    /// this with the player's ref; this client-only selection does not notify the server.
    #[access(WorldOnly)]
    fn set_camera_entity(&mut self, entity: EntityRef) -> bool;
    /// Side: client.
    /// Whether vanilla's crosshair attack indicator sees a living, alive entity in the current
    /// main-hand attack reach. `true` is the target state; `false` means the crosshair is
    /// not over an attackable living target, there is no client world, or no local player.
    /// This is the same target check the HUD uses for the full attack indicator.
    #[access(ClientSetup)]
    #[game_method(native_crosshair_living)]
    fn crosshair_living(&self) -> bool;
    /// Side: client.
    /// The ordinary block-or-entity pick (Minecraft.hitResult), using the
    /// game's targeting ray, reach and occlusion. None without a client world
    /// or on a miss. Entity hits carry this client level's epoch. Unlike
    /// native_view_hit, this never traces distant terrain.
    #[access(ClientSetup)]
    fn crosshair_target(&self) -> Option<CrosshairTarget>;
    /// Side: client.
    /// Current targeting controls. Stale entity overrides are omitted. Reach comes from the
    /// player's vanilla interaction-range attributes, including server and equipment modifiers:
    /// this is the read for the player's block and entity reach.
    #[access(WorldOnly)]
    fn targeting(&self) -> ClientTargeting;
    /// Side: client.
    /// Set the window's targeting controls for subsequent picks. False, without changing any
    /// control, outside a client world or for a stale/self entity. Entity range, item attack
    /// range and (unless enabled here) occlusion are checked again when attacking. This does
    /// not change server reach checks or attack cooldowns. None clears an entity override.
    #[access(WorldOnly)]
    fn set_targeting(&self, targeting: ClientTargeting) -> bool;
    /// Side: client.
    /// Ticks remaining before the local player's next block begins breaking
    /// (`MultiPlayerGameMode.destroyDelay`): 5 after a block breaks (or creative's
    /// instant break), counting down by one per continued-destroy tick, and 0
    /// outside a world.
    #[access(ClientSetup)]
    fn mining_destroy_delay(&self) -> u32;
}
