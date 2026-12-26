// Adapted from Starling (https://github.com/starling-client/starling, `android` branch at
// 150a414b09a1, `crates/horizon-client-render/src/touch/layout.rs`), written by Vasysik and the
// Starling contributors. Copyright (c) 2026 Ludovic Marie and the Horizon contributors, under the
// same MIT license as Horizon (LICENSE at the repository root).

//! The touch layout: which on-screen controls exist, where each one sits for
//! each control scheme, and the player's saved choices. Coordinates are
//! normalized to the surface; sizes are fractions of its height, so a button
//! stays square on wide phones and on tablets. Nothing here reads input or
//! draws: this is the file the touch controls and their editor share.
use serde::{Deserialize, Serialize};
use std::path::Path;

/// How the player moves and aims.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// A joystick moves; attack and use act on the crosshair.
    #[default]
    Crosshair,
    /// A joystick moves; tapping the world attacks or uses what was tapped.
    Tap,
    /// A D-pad moves; tapping the world acts on it (or the crosshair, split).
    Dpad,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Crosshair, Self::Tap, Self::Dpad];
    /// The four schemes a settings screen offers: mode, `split_controls`, label.
    pub const SCHEMES: [(Self, bool, &'static str); 4] = [
        (Self::Crosshair, false, "Joystick & aim crosshair"),
        (Self::Tap, false, "Joystick & tap to interact"),
        (Self::Dpad, false, "D-Pad & tap to interact"),
        (Self::Dpad, true, "D-Pad & aim crosshair"),
    ];

    /// This mode's row in [`Settings::layouts`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The built-in controls. The order is the index into a layout row and into
/// `button_visibility`, so new controls go at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Control {
    Move,
    Sprint,
    Jump,
    Sneak,
    Attack,
    Use,
    Chat,
    Pause,
    Settings,
    Inventory,
    Debug,
    Perspective,
    Offhand,
    Shield,
    Keyboard,
}

/// How many built-in controls a layout row holds.
pub const CONTROLS: usize = Control::ALL.len();

impl Control {
    pub const ALL: [Self; 15] = [
        Self::Move,
        Self::Sprint,
        Self::Jump,
        Self::Sneak,
        Self::Attack,
        Self::Use,
        Self::Chat,
        Self::Pause,
        Self::Settings,
        Self::Inventory,
        Self::Debug,
        Self::Perspective,
        Self::Offhand,
        Self::Shield,
        Self::Keyboard,
    ];

    /// The name the layout editor shows.
    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "Movement",
            Self::Sprint => "Sprint",
            Self::Jump => "Jump / fly up",
            Self::Sneak => "Sneak / fly down",
            Self::Attack => "Attack / mine",
            Self::Use => "Use / place",
            Self::Chat => "Chat",
            Self::Pause => "Pause",
            Self::Settings => "Touch settings",
            Self::Inventory => "Inventory",
            Self::Debug => "Debug overlay (F3)",
            Self::Perspective => "Camera perspective (F5)",
            Self::Offhand => "Swap hands",
            Self::Shield => "Raise shield",
            Self::Keyboard => "System keyboard",
        }
    }

    /// The control the NCLR launcher's `keymap.json` id moves, if it maps to
    /// one of the built-in touch controls. The four movement ids share the
    /// joystick: the launcher draws them as one pad, the game has one stick.
    pub(super) fn from_launcher_id(id: &str) -> Option<Self> {
        match id {
            "move" | "forward" | "back" | "left" | "right" => Some(Self::Move),
            "sprint" => Some(Self::Sprint),
            "jump" => Some(Self::Jump),
            "sneak" => Some(Self::Sneak),
            "attack" => Some(Self::Attack),
            "use" => Some(Self::Use),
            "inventory" => Some(Self::Inventory),
            "chat" => Some(Self::Chat),
            "pause" => Some(Self::Pause),
            "settings" => Some(Self::Settings),
            "debug" => Some(Self::Debug),
            "perspective" => Some(Self::Perspective),
            "offhand" => Some(Self::Offhand),
            "shield" => Some(Self::Shield),
            "keyboard" => Some(Self::Keyboard),
            _ => None,
        }
    }
}

/// Where one control sits: its centre (0..1 of the surface), its height
/// (a fraction of the surface height), its width in the same height units,
/// and its opacity. A width of zero means a square control, so layouts saved
/// before independent width was supported keep their original shape.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub center: [f32; 2],
    pub size: f32,
    #[serde(default)]
    pub width: f32,
    pub opacity: f32,
}

impl Placement {
    pub const fn new(x: f32, y: f32, size: f32) -> Self {
        Self {
            center: [x, y],
            size,
            width: size,
            opacity: 0.65,
        }
    }

    /// Width as a fraction of the surface height. Older layouts have no width
    /// field, so they remain square.
    pub fn effective_width(self) -> f32 {
        if self.width.is_finite() && self.width > 0.0 {
            self.width
        } else {
            self.size
        }
    }

    /// The control as `[x, y, w, h]` in normalized surface coordinates, for a
    /// surface `aspect` (width / height) wide.
    pub fn rect(self, aspect: f32) -> [f32; 4] {
        let w = self.effective_width() / aspect.max(0.1);
        [
            self.center[0] - w / 2.0,
            self.center[1] - self.size / 2.0,
            w,
            self.size,
        ]
    }

    /// Brings a value read from disk back on screen and into range.
    pub fn sanitize(&mut self) {
        self.size = finite_or(self.size, 0.15).clamp(0.045, 0.45);
        self.width = if self.width.is_finite() && self.width > 0.0 {
            self.width.clamp(0.045, 1.0)
        } else {
            self.size
        };
        self.opacity = finite_or(self.opacity, 0.65).clamp(0.0, 1.0);
        for c in &mut self.center {
            *c = finite_or(*c, 0.5).clamp(0.025, 0.975);
        }
    }
}

/// `button_visibility` values: follow the scheme, always shown, always hidden.
pub const FOLLOW_SCHEME: u8 = 0;
pub const SHOWN: u8 = 1;
pub const HIDDEN: u8 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtraButton {
    /// The key the button presses (the first of `keys` when it is a combination).
    pub label: String,
    /// A combination (`combinations` in keymap.json), pressed in order and
    /// released in reverse; empty for a single key.
    #[serde(default)]
    pub keys: Vec<String>,
    /// The caption the player gave it in the launcher (`labels` in keymap.json).
    #[serde(default)]
    pub label_text: Option<String>,
    /// The image the player gave it (`art` in keymap.json), as an atlas name.
    #[serde(default)]
    pub art: Option<String>,
    pub placement: Placement,
    pub toggle: bool,
    #[serde(default)]
    pub swipe_through: bool,
}

/// A key button on the inventory or pause menu. Menu buttons are taps; the
/// keyboard label toggles the system keyboard and other labels deliver their
/// key once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MenuButton {
    pub screen: u8,
    pub label: String,
    pub placement: Placement,
}

/// Whether the game can act on this key name. The launcher keypad may add any
/// key the picker offers, so this follows the same resolver the button press
/// uses instead of a short whitelist (which silently dropped F2, F4, arrows
/// and the rest).
fn launcher_key(label: &str) -> bool {
    crate::touch::touchpad::launcher_input(label).is_some()
}

/// The player's touch layout, saved as JSON. Missing fields take their
/// defaults, so later options can be added without resetting a saved file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub mode: Mode,
    /// Bedrock textures, movement choices and context-sensitive interaction.
    pub experimental_pixel_touch: bool,
    /// Independent movement and interaction choices for the Bedrock controls.
    pub bedrock_joystick: bool,
    pub bedrock_crosshair: bool,
    /// With [`Mode::Dpad`]: attack and use act on the crosshair.
    pub split_controls: bool,
    /// Mirrors every control left to right.
    pub left_handed: bool,
    /// With [`Mode::Dpad`]: the jump and sneak buttons trade places.
    pub swap_jump_sneak: bool,
    pub sprint_button: bool,
    /// Sprint by pushing the joystick past its rim instead of with a button.
    pub sprint_with_joystick: bool,
    pub offhand_button: bool,
    pub shield_button: bool,
    /// Per control: [`FOLLOW_SCHEME`], [`SHOWN`] or [`HIDDEN`].
    pub button_visibility: [u8; CONTROLS],
    /// One row of placements per [`Mode`], indexed by [`Control`].
    pub layouts: [[Placement; CONTROLS]; 3],
    /// Camera turn speed for look drags; scales both axes.
    pub sensitivity: f32,
    /// A widened aim for touch taps and holds: an entity's box grows by this
    /// factor (1.0 = off, up to 2.25). The reach and the block pick are
    /// unchanged, and it only applies after the exact pick missed.
    pub hitbox: f32,
    /// A held attack repeats at this many attacks a second (0 = off, else
    /// 5..12): vanilla's hold waits for the weapon's cooldown, which a touch
    /// player cannot see. Only a held touch attack repeats.
    pub attack_speed: u8,
    /// Joystick centre dead zone (0.05..0.35), as a fraction of its radius.
    pub joystick_deadzone: f32,
    /// Button look: 0 disc, 1 square outline, 2 minimal filled disc.
    pub button_style: u8,
    /// The menu pointer's L and R centres (fractions of the screen), per
    /// controller: the touchpad's editor and the keypad's own keep their own,
    /// and the game reads the one that belongs to the controller in use.
    pub menu_pair: [[Option<[f32; 2]>; 2]; 2],
    /// The menu pointer pair's size multiplier per controller (0.5..2.0).
    pub menu_pair_scale: [f32; 2],
    /// The in-game layout editor (`layoutEditor` in keymap.json): a finger on
    /// a built-in control moves it, and `touch-overrides.json` keeps it.
    pub layout_editor: bool,
    /// Retained for callers and old settings files; the hotbar uses its standard size.
    pub hotbar_scale: f32,
    /// The scene the in-game editor works on (0 world, 1 inventory, 2 pause,
    /// 3 chat; editScene).
    pub edit_scene: u8,
    /// Retained for existing touch runtime callers. Disabled by default.
    pub use_once: bool,
    /// A look drag turns this much while the use button is held
    /// (`lookDamping`): 1.0 is off, lower steadies the aim.
    pub look_damping: f32,
    /// Touch look acceleration, applied as a bounded curve (`accelerationSensitivity`).
    pub acceleration_sensitivity: f32,
    /// The menu cursor is drawn this many times its size (cursorScale).
    pub cursor_scale: f32,
    /// Use short symbol labels instead of key names.
    pub icon_labels: bool,
    /// Touch buttons that keep their pressed state after lifting.
    #[serde(default)]
    pub toggle_buttons: Vec<usize>,
    /// Touch buttons whose drag gestures continue to camera look.
    #[serde(default)]
    pub swipe_buttons: Vec<usize>,
    #[serde(default)]
    pub launcher_trigger_modes: bool,
    #[serde(default)]
    pub extra_buttons: Vec<ExtraButton>,
    #[serde(default)]
    pub menu_buttons: Vec<MenuButton>,
    pub menu_escape: [Placement; 2],
    /// The keyboard toggle shown beside the back button in every menu.
    pub menu_keyboard: [Placement; 2],
    /// Extra scale on the yaw (left and right) turn.
    pub sensitivity_horizontal: f32,
    /// Extra scale on the pitch (up and down) turn.
    pub sensitivity_vertical: f32,
    /// The sprint button toggles sprinting instead of holding it.
    pub sprint_toggle: bool,
    /// In the crosshair schemes, taps and holds on the world also attack and
    /// use (at the crosshair), as in the tap schemes.
    pub crosshair_gestures: bool,
    /// In the crosshair schemes, dragging the attack button turns the camera.
    pub attack_button_look: bool,
    /// In the tap schemes, the use button shows while it would act on what
    /// the crosshair points at.
    pub contextual_interact: bool,
    /// The joystick appears where the finger lands, within the dynamic area.
    pub dynamic_joystick: bool,
    /// Relative diameter of the launcher joystick guard. Zero disables it.
    #[serde(skip)]
    pub joystick_guard: f32,
    /// The dynamic area's width: a fraction of the surface, from the
    /// joystick's edge inwards.
    pub dynamic_area_x: f32,
    /// The dynamic area's height, centred on the joystick (1 is the whole height).
    pub dynamic_area_y: f32,
    /// Scales every control without changing the saved sizes (0.5-2).
    pub button_scale: f32,
    /// The touch marker's diameter in GUI pixels (16-64).
    pub circle_size: f32,
    /// Buttons the player added (at most 32).
    pub custom_buttons: Vec<super::CustomButton>,
}

impl Default for Settings {
    fn default() -> Self {
        let row = [
            Placement::new(0.13, 0.76, 0.32),   // Move
            Placement::new(0.72, 0.78, 0.105),  // Sprint
            Placement::new(0.92, 0.78, 0.16),   // Jump
            Placement::new(0.81, 0.86, 0.115),  // Sneak
            Placement::new(0.80, 0.64, 0.16),   // Attack
            Placement::new(0.92, 0.52, 0.16),   // Use
            Placement::new(0.46, 0.055, 0.075), // Chat
            Placement::new(0.50, 0.055, 0.075), // Pause
            Placement::new(0.54, 0.055, 0.075), // Settings
            Placement::new(0.73, 0.95, 0.075),  // Inventory
            Placement::new(0.42, 0.055, 0.075), // Debug
            Placement::new(0.58, 0.055, 0.075), // Perspective
            Placement::new(0.80, 0.96, 0.075),  // Offhand
            Placement::new(0.92, 0.36, 0.12),   // Shield
            Placement::new(0.66, 0.12, 0.075),  // Keyboard
        ];
        let mut layouts = [row; 3];
        // The D-pad sits where the joystick does; sneak becomes its centre.
        layouts[Mode::Dpad.index()][Control::Sneak as usize] = Placement::new(0.13, 0.76, 0.10);
        layouts[Mode::Dpad.index()][Control::Jump as usize] = Placement::new(0.90, 0.78, 0.14);
        Self {
            mode: Mode::Crosshair,
            experimental_pixel_touch: false,
            bedrock_joystick: false,
            bedrock_crosshair: false,
            split_controls: false,
            left_handed: false,
            swap_jump_sneak: false,
            sprint_button: true,
            sprint_with_joystick: false,
            offhand_button: false,
            shield_button: true,
            button_visibility: [FOLLOW_SCHEME; CONTROLS],
            layouts,
            sensitivity: 1.0,
            hitbox: 1.0,
            attack_speed: 0,
            joystick_deadzone: 0.16,
            button_style: 0,
            menu_pair: [[None; 2]; 2],
            menu_pair_scale: [1.0; 2],
            layout_editor: false,
            edit_scene: 0,
            use_once: false,
            look_damping: 1.0,
            acceleration_sensitivity: 0.0,
            hotbar_scale: 1.0,
            cursor_scale: 1.0,
            icon_labels: false,
            toggle_buttons: Vec::new(),
            swipe_buttons: Vec::new(),
            launcher_trigger_modes: false,
            extra_buttons: Vec::new(),
            menu_buttons: Vec::new(),
            menu_escape: [Placement { center: [0.057, 0.066], size: 0.092, width: 0.2024, opacity: 1.0 }; 2],
            menu_keyboard: [Placement { center: [0.18, 0.066], size: 0.092, width: 0.2024, opacity: 1.0 }; 2],
            sensitivity_horizontal: 1.0,
            sensitivity_vertical: 1.0,
            sprint_toggle: false,
            crosshair_gestures: false,
            attack_button_look: true,
            contextual_interact: false,
            dynamic_joystick: false,
            joystick_guard: 0.0,
            dynamic_area_x: 0.25,
            dynamic_area_y: 1.0,
            button_scale: 1.0,
            circle_size: 32.0,
            custom_buttons: Vec::new(),
        }
    }
}

impl Settings {
    /// Reads `path`; a missing or unreadable file gives the defaults.
    pub fn load(path: &Path) -> Self {
        let mut settings: Self = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        settings.sanitize();
        settings
    }

    /// Writes `path` through a temporary file, so a crash never leaves half a layout.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(temp, path)
    }

    /// Applies the NCLR launcher's `keymap.json` (`buttonSize` and `layout`)
    /// to the built-in controls. New ids the launcher adds stay in the file;
    /// this game version has no extra touch controls to bind them to.
    /// A live change from the shell's floating panel: 1 hitbox, 2 attack
    /// speed, 3 layout editor, 4 look sensitivity.
    pub fn apply_ios_option(&mut self, option: u16, value: f32) {
        match option {
            1 => self.hitbox = value.clamp(1.0, 2.25),
            2 => {
                self.attack_speed = if value < 0.5 {
                    0
                } else {
                    (value.round() as u8).clamp(5, 12)
                }
            }
            3 => self.layout_editor = false,
            4 => self.sensitivity = value.clamp(0.5, 10.0),
            6 => self.cursor_scale = value.clamp(0.5, 2.5),
            7 => self.hotbar_scale = 1.0,
            8 => self.look_damping = value.clamp(0.3, 1.0),
            10 => self.edit_scene = (value as u8).min(3),
            11 => self.acceleration_sensitivity = value.clamp(0.0, 2.0),
            _ => {}
        }
    }

    pub fn apply_launcher_keymap(&mut self, path: &Path) {
        let Ok(bytes) = std::fs::read(path) else {
            return;
        };
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return;
        };
        self.joystick_guard = joystick_guard(&json);
        if let Some(enabled) = json.get("experimentalPixelTouch").and_then(|v| v.as_bool()) {
            self.experimental_pixel_touch = enabled;
        }
        if let Some(scale) = json.get("buttonSize").and_then(|v| v.as_f64()) {
            self.button_scale = (scale as f32).clamp(0.5, 2.5);
        }
        // Button opacity is per key now. Older files had one global `opacity`
        // field; it is deliberately ignored so individual buttons carry their
        // own value (100% when unset).
        let key_opacity = |id: &str| -> f32 {
            json.get("keyOpacities")
                .and_then(|v| v.get(id))
                .and_then(|v| v.as_f64())
                .map(|v| (v as f32).clamp(0.0, 1.0))
                .unwrap_or(1.0)
        };
        if let Some(mode) = json.get("touchMode").and_then(|v| v.as_str()) {
            self.mode = match mode {
                "tap" => Mode::Tap,
                "dpad" => Mode::Dpad,
                _ => Mode::Crosshair,
            };
        }
        if let Some(movement) = json.get("bedrockMovement").and_then(|v| v.as_str()) {
            self.bedrock_joystick = movement == "joystick";
        }
        if let Some(interaction) = json.get("bedrockInteraction").and_then(|v| v.as_str()) {
            self.bedrock_crosshair = interaction == "crosshair";
        }
        if let Some(split) = json.get("splitControls").and_then(|v| v.as_bool()) {
            self.split_controls = split;
        }
        if let Some(dynamic) = json.get("dynamicJoystick").and_then(|v| v.as_bool()) {
            self.dynamic_joystick = dynamic;
        }
        if let Some(left) = json.get("leftHanded").and_then(|v| v.as_bool()) {
            self.left_handed = left;
        }
        if let Some(sprint) = json.get("joystickSprint").and_then(|v| v.as_bool()) {
            self.sprint_with_joystick = sprint;
        }
        if let Some(sensitivity) = json.get("sensitivity").and_then(|v| v.as_f64()) {
            self.sensitivity = (sensitivity as f32).clamp(0.5, 10.0);
        }
        if let Some(acceleration) = json.get("accelerationSensitivity").and_then(|v| v.as_f64()) {
            self.acceleration_sensitivity = (acceleration as f32).clamp(0.0, 2.0);
        }
        if let Some(hitbox) = json.get("hitbox").and_then(|v| v.as_f64()) {
            self.hitbox = (hitbox as f32).clamp(1.0, 2.25);
        }
        if let Some(speed) = json.get("attackSpeed").and_then(|v| v.as_u64()) {
            // 0 turns it off; anything else is a rate a player can hold.
            self.attack_speed = if speed == 0 { 0 } else { (speed as u8).clamp(5, 12) };
        }
        if let Some(deadzone) = json.get("joystickDeadzone").and_then(|v| v.as_f64()) {
            self.joystick_deadzone = (deadzone as f32).clamp(0.05, 0.35);
        }
        if let Some(swap) = json.get("swapJumpSneak").and_then(|v| v.as_bool()) {
            self.swap_jump_sneak = swap;
        }
        if let Some(button) = json.get("sprintButton").and_then(|v| v.as_bool()) {
            self.sprint_button = button;
        }
        if let Some(toggle) = json.get("sprintToggle").and_then(|v| v.as_bool()) {
            self.sprint_toggle = toggle;
        }
        if let Some(style) = json.get("buttonStyle").and_then(|v| v.as_u64()) {
            self.button_style = (style as u8).min(2);
        }
        // The menu pointer's pair, arranged in each controller's own editor.
        if let Some(pairs) = json.get("menuButtons") {
            for (index, key) in ["touchpad", "keypad"].into_iter().enumerate() {
                self.menu_pair[index] = menu_pair_from_json(&pairs[key]);
                self.menu_pair_scale[index] = menu_pair_scale_from_json(&pairs[key]);
            }
        }
        self.layout_editor = false;
        if let Some(scene) = json.get("editScene").and_then(|v| v.as_u64()) {
            self.edit_scene = (scene as u8).min(3);
        }
        if let Some(damping) = json.get("lookDamping").and_then(|v| v.as_f64()) {
            self.look_damping = (damping as f32).clamp(0.3, 1.0);
        }
        self.hotbar_scale = 1.0;
        if let Some(scale) = json.get("cursorScale").and_then(|v| v.as_f64()) {
            self.cursor_scale = (scale as f32).clamp(0.5, 2.5);
        }
        if let Some(icons) = json.get("iconLabels").and_then(|v| v.as_bool()) {
            self.icon_labels = icons;
        }
        if let Some(modes) = json.get("triggerModes").and_then(|v| v.as_object()) {
            self.launcher_trigger_modes = true;
            self.sprint_toggle = false;
            self.toggle_buttons = modes.iter().filter_map(|(id, mode)| {
                let control = Control::from_launcher_id(id)?;
                // Attack, use and shield are hold-to-act in Minecraft. Letting a
                // launcher keymap latch them made one tap keep mining forever
                // ("the block breaking never stops"), so they stay momentary.
                let momentary = matches!(
                    control,
                    Control::Attack | Control::Use | Control::Shield
                );
                (control != Control::Move && !momentary && mode.as_str() == Some("toggle"))
                    .then_some(control as usize)
            }).collect();
        }
        let swipe_ids: std::collections::HashSet<&str> = json
            .get("swipeThrough")
            .and_then(|v| v.as_array())
            .map(|items| items.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        self.swipe_buttons = swipe_ids
            .iter()
            .filter_map(|id| Control::from_launcher_id(id))
            .filter(|control| !matches!(control, Control::Move | Control::Keyboard))
            .map(|control| control as usize)
            .collect();
        self.menu_buttons.clear();
        if let Some(items) = json.get("menuKeys").and_then(|v| v.as_array()) {
            let layout = json.get("layout").and_then(|v| v.as_object());
            for item in items {
                let Some(item) = item.as_object() else {
                    continue;
                };
                let Some(id) = item.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let screen = match item.get("screen").and_then(|v| v.as_str()) {
                    Some("inventory") => 0,
                    Some("pause") => 1,
                    _ => continue,
                };
                let Some(label) = item.get("label").and_then(|v| v.as_str()) else {
                    continue;
                };
                let position = layout
                    .and_then(|layout| layout.get(id))
                    .and_then(|v| v.as_object())
                    .or(Some(item));
                let Some(position) = position else {
                    continue;
                };
                let x = position.get("x").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
                let y = position.get("y").and_then(|v| v.as_f64()).unwrap_or(0.3) as f32;
                let size = position.get("size").and_then(|v| v.as_f64()).unwrap_or(0.12) as f32;
                let width = position.get("width").and_then(|v| v.as_f64()).unwrap_or(size as f64) as f32;
                let mut placement = Placement {
                    center: [x, y],
                    size,
                    width,
                    opacity: key_opacity(id),
                };
                placement.sanitize();
                self.menu_buttons.push(MenuButton {
                    screen,
                    label: label.to_owned(),
                    placement,
                });
            }
        }
        let Some(layout) = json.get("layout").and_then(|v| v.as_object()) else {
            return;
        };
        let joystick = layout.contains_key("move");
        let deleted = json.get("deletedKeys").and_then(|v| v.as_array());
        let deleted_key = |id: &str| deleted.is_some_and(|keys| keys.iter().any(|key| key.as_str() == Some(id)));
        self.extra_buttons.clear();
        for (id, value) in layout {
            if id.starts_with("menu.") {
                continue;
            }
            if let Some(index) = match id.as_str() {
                "inventoryEscape" => Some(0),
                "pauseEscape" => Some(1),
                _ => None,
            } {
                if let Some(value) = value.as_object() {
                    let mut placement = self.menu_escape[index];
                    for (axis, key) in ["x", "y"].into_iter().enumerate() {
                        if let Some(v) = value.get(key).and_then(|v| v.as_f64()) {
                            placement.center[axis] = v as f32;
                        }
                    }
                    if let Some(v) = value.get("size").and_then(|v| v.as_f64()) {
                        placement.size = v as f32;
                    }
                    if let Some(v) = value.get("width").and_then(|v| v.as_f64()) {
                        placement.width = v as f32;
                    } else if let Some(v) = value.get("size").and_then(|v| v.as_f64()) {
                        // Old menu layouts were wide by 2.2; preserve that shape.
                        placement.width = (v as f32) * 2.2;
                    }
                    placement.opacity = key_opacity(id);
                    placement.sanitize();
                    self.menu_escape[index] = placement;
                }
                continue;
            }
            if let Some(index) = match id.as_str() {
                "inventoryKeyboard" => Some(0),
                "pauseKeyboard" => Some(1),
                _ => None,
            } {
                if let Some(value) = value.as_object() {
                    let mut placement = self.menu_keyboard[index];
                    for (axis, key) in ["x", "y"].into_iter().enumerate() {
                        if let Some(v) = value.get(key).and_then(|v| v.as_f64()) {
                            placement.center[axis] = v as f32;
                        }
                    }
                    if let Some(v) = value.get("size").and_then(|v| v.as_f64()) {
                        placement.size = v as f32;
                    }
                    if let Some(v) = value.get("width").and_then(|v| v.as_f64()) {
                        placement.width = v as f32;
                    } else if let Some(v) = value.get("size").and_then(|v| v.as_f64()) {
                        placement.width = (v as f32) * 2.2;
                    }
                    placement.opacity = key_opacity(id);
                    placement.sanitize();
                    self.menu_keyboard[index] = placement;
                }
                continue;
            }
            if deleted_key(id) {
                continue;
            }
            if joystick && matches!(id.as_str(), "forward" | "back" | "left" | "right") {
                continue;
            }
            let control = Control::from_launcher_id(id);
            let Some(value) = value.as_object() else {
                continue;
            };
            let x = value.get("x").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
            let y = value.get("y").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
            let size = value.get("size").and_then(|v| v.as_f64()).unwrap_or(0.12) as f32;
            let width = value.get("width").and_then(|v| v.as_f64()).unwrap_or(size as f64) as f32;
            let placement = Placement {
                center: [x, y],
                size,
                width,
                opacity: key_opacity(id),
            };
            if let Some(control) = control {
                for row in &mut self.layouts {
                    row[control as usize] = placement;
                }
                self.button_visibility[control as usize] = SHOWN;
            } else if self.extra_buttons.len() < 48 {
                let hidden = json.get("hidden").and_then(|v| v.as_array())
                    .is_some_and(|ids| ids.iter().any(|v| v.as_str() == Some(id.as_str())));
                let label = json.get("bindings").and_then(|v| v.get(id)).and_then(|v| v.as_str())
                    .unwrap_or(id.as_str());
                // Old launchers saved "Ctrl+C" in bindings, newer ones save
                // "Ctrl". The structured chord is authoritative in both cases.
                let mut keys = Vec::new();
                if let Some(names) = json.get("combinations").and_then(|v| v.get(id)).and_then(|v| v.as_array()) {
                    for name in names.iter().filter_map(|name| name.as_str()).take(4) {
                        if launcher_key(name) && !keys.iter().any(|key: &String| key.eq_ignore_ascii_case(name)) {
                            keys.push(name.to_owned());
                        }
                    }
                }
                let chord = keys.join("+");
                let label = if keys.is_empty() { label } else { chord.as_str() };
                if !hidden && (!keys.is_empty() || launcher_key(label))
                    && !self.extra_buttons.iter().any(|p| p.label == label && p.keys == keys)
                {
                    let mut placement = placement;
                    placement.sanitize();
                    let toggle = json.get("triggerModes").and_then(|v| v.get(id)).and_then(|v| v.as_str())
                        == Some("toggle");
                    let art = json
                        .get("art")
                        .and_then(|v| v.get(id))
                        .and_then(|v| v.as_str())
                        .map(crate::touch::touchpad::uploaded_art_name);
                    let caption = json
                        .get("labels")
                        .and_then(|v| v.get(id))
                        .and_then(|v| v.as_str())
                        .map(|text| text.chars().take(12).collect::<String>())
                        .filter(|text| !text.trim().is_empty());
                    self.extra_buttons.push(ExtraButton {
                        label: label.to_owned(),
                        keys,
                        label_text: caption,
                        art,
                        placement,
                        toggle,
                        swipe_through: swipe_ids.contains(id.as_str()),
                    });
                }
            }
        }
        if let Some(deleted) = deleted {
            for id in deleted.iter().filter_map(|v| v.as_str()) {
                if let Some(control) = Control::from_launcher_id(id) {
                    self.button_visibility[control as usize] = HIDDEN;
                }
            }
        }
        if let Some(hidden) = json.get("hidden").and_then(|v| v.as_array()) {
            for id in hidden.iter().filter_map(|v| v.as_str()) {
                if let Some(control) = Control::from_launcher_id(id) {
                    self.button_visibility[control as usize] = HIDDEN;
                }
            }
        }
        self.sanitize();
    }

    /// The pair's own place for the controller in use: the keypad's when the
    /// launcher keypad is the controller, the touchpad's otherwise.
    pub fn menu_pair_for(&self, keypad: bool) -> [Option<[f32; 2]>; 2] {
        self.menu_pair[usize::from(keypad)]
    }
    /// The launcher's size multiplier for the menu pointer's pair.
    pub fn menu_pair_scale_for(&self, keypad: bool) -> f32 {
        self.menu_pair_scale[usize::from(keypad)]
    }

    pub fn sanitize(&mut self) {
        self.hotbar_scale = 1.0;
        // Only the D-pad has a split variant (see `Mode::SCHEMES`).
        if self.mode != Mode::Dpad {
            self.split_controls = false;
        }
        for v in &mut self.button_visibility {
            if *v > HIDDEN {
                *v = FOLLOW_SCHEME;
            }
        }
        for p in self.layouts.iter_mut().flatten() {
            p.sanitize();
        }
        // Upstream's player-added buttons (touch-overrides.json); NCLR's
        // launcher keymap adds `extra_buttons` instead, so both are kept.
        self.custom_buttons.truncate(32);
        self.custom_buttons
            .retain(|b| super::CustomButton::valid_token(&b.key));
        for p in self.custom_buttons.iter_mut().flat_map(|b| &mut b.layouts) {
            p.sanitize();
        }
        // NCLR touch options: sensitivity is a wider range than upstream's
        // per-axis multipliers, and acceleration has its own clamp.
        self.sensitivity = finite_or(self.sensitivity, 1.0).clamp(0.5, 10.0);
        self.acceleration_sensitivity = finite_or(self.acceleration_sensitivity, 0.0).clamp(0.0, 2.0);
        for v in [
            &mut self.sensitivity_horizontal,
            &mut self.sensitivity_vertical,
        ] {
            *v = finite_or(*v, 1.0).clamp(0.1, 3.0);
        }
        self.joystick_deadzone = finite_or(self.joystick_deadzone, 0.16).clamp(0.05, 0.35);
        self.button_style = self.button_style.min(2);
        self.button_scale = finite_or(self.button_scale, 1.0).clamp(0.5, 2.5);
        self.circle_size = finite_or(self.circle_size, 32.0).clamp(16.0, 64.0);
        self.dynamic_area_x = finite_or(self.dynamic_area_x, 0.25).clamp(0.0, 1.0);
        self.dynamic_area_y = finite_or(self.dynamic_area_y, 1.0).clamp(0.0, 1.0);
    }

    /// Whether attack and use act on the crosshair rather than on a tap.
    pub fn crosshair(&self) -> bool {
        if self.experimental_pixel_touch {
            self.bedrock_crosshair
        } else {
            self.mode == Mode::Crosshair || self.split_controls
        }
    }

    pub fn dpad(&self) -> bool {
        if self.experimental_pixel_touch { !self.bedrock_joystick } else { self.mode == Mode::Dpad }
    }

    pub fn layout_mode(&self) -> Mode {
        if !self.experimental_pixel_touch { self.mode }
        else if self.dpad() { Mode::Dpad }
        else if self.crosshair() { Mode::Crosshair }
        else { Mode::Tap }
    }

    pub fn visible(&self, c: Control) -> bool {
        match self.button_visibility[c as usize] {
            SHOWN => return true,
            HIDDEN => return false,
            _ => {}
        }
        match c {
            Control::Offhand => self.offhand_button,
            Control::Shield => self.shield_button && !self.visible(Control::Use),
            Control::Attack | Control::Use => self.crosshair(),
            Control::Sprint => {
                self.sprint_button && (self.experimental_pixel_touch || !self.dpad()) && !self.sprint_with_joystick
            }
            _ => true,
        }
    }

    /// Shared bounds, in GUI units, for drawing and tapping the menu back button.
    pub fn menu_escape_rect(&self, inventory: bool, width: f32, height: f32) -> [f32; 4] {
        let placement = self.menu_escape[if inventory { 0 } else { 1 }];
        let h = (placement.size * height).min(height);
        let w = (placement.effective_width() * height).min(width);
        let [x, y] = placement.center;
        [(x * width - w / 2.0).clamp(0.0, (width - w).max(0.0)),
         (y * height - h / 2.0).clamp(0.0, (height - h).max(0.0)), w, h]
    }

    /// Shared bounds for the keyboard toggle in a menu.
    pub fn menu_keyboard_rect(&self, inventory: bool, width: f32, height: f32) -> [f32; 4] {
        let placement = self.menu_keyboard[if inventory { 0 } else { 1 }];
        let h = (placement.size * height).min(height);
        let w = (placement.effective_width() * height).min(width);
        let [x, y] = placement.center;
        [(x * width - w / 2.0).clamp(0.0, (width - w).max(0.0)),
         (y * height - h / 2.0).clamp(0.0, (height - h).max(0.0)), w, h]
    }

    /// The layout slot a control is drawn in (jump and sneak may trade places).
    pub fn slot(&self, c: Control) -> usize {
        let swap = self.dpad() && self.swap_jump_sneak;
        match c {
            Control::Jump if swap => Control::Sneak as usize,
            Control::Sneak if swap => Control::Jump as usize,
            _ => c as usize,
        }
    }

    /// Where a control is in the current scheme, mirrored for left hands.
    pub fn placement(&self, c: Control) -> Placement {
        let mut p = self.layouts[self.layout_mode().index()][self.slot(c)];
        if self.left_handed {
            p.center[0] = 1.0 - p.center[0];
        }
        p
    }
}

/// Whether `p` lies in the rectangle `[x, y, w, h]` (edges included).
pub fn contains([x, y, w, h]: [f32; 4], p: [f32; 2]) -> bool {
    (x..=x + w).contains(&p[0]) && (y..=y + h).contains(&p[1])
}

pub(super) fn joystick_guard(json: &serde_json::Value) -> f32 {
    if json.get("joystickSafeZone").and_then(|v| v.as_bool()) != Some(true) {
        return 0.0;
    }
    json.get("joystickSafeScale").and_then(|v| v.as_f64()).unwrap_or(1.5).clamp(1.0, 2.5) as f32
}

/// `menuButtons` from `keymap.json`: `{"l": [x, y], "r": [x, y], "scale": 1.0}`.
fn menu_pair_from_json(value: &serde_json::Value) -> [Option<[f32; 2]>; 2] {
    let read = |key: &str| {
        let point = value.get(key)?;
        let x = point.get(0)?.as_f64()? as f32;
        let y = point.get(1)?.as_f64()? as f32;
        (x.is_finite() && y.is_finite()).then(|| [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)])
    };
    [read("l"), read("r")]
}

fn menu_pair_scale_from_json(value: &serde_json::Value) -> f32 {
    value
        .get("scale")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map(|v| (v as f32).clamp(0.5, 2.0))
        .unwrap_or(1.0)
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("horizon-touch-{name}-{}.json", std::process::id()))
    }

    #[test]
    fn mode_indices_match_layout_rows_and_schemes() {
        for (i, mode) in Mode::ALL.into_iter().enumerate() {
            assert_eq!(mode.index(), i);
        }
        for (mode, split, _) in Mode::SCHEMES {
            assert!(!split || mode == Mode::Dpad);
        }
        for (i, c) in Control::ALL.into_iter().enumerate() {
            assert_eq!(c as usize, i);
        }
    }

    #[test]
    fn scheme_decides_attack_use_sprint_and_shield() {
        let mut s = Settings::default();
        assert!(s.visible(Control::Attack) && s.visible(Control::Use));
        assert!(s.visible(Control::Sprint));
        // The shield button only stands in when Use is hidden.
        assert!(!s.visible(Control::Shield));
        s.mode = Mode::Tap;
        assert!(!s.visible(Control::Attack) && !s.visible(Control::Use));
        assert!(s.visible(Control::Shield));
        s.mode = Mode::Dpad;
        assert!(!s.visible(Control::Sprint));
        s.split_controls = true;
        assert!(s.crosshair() && s.visible(Control::Attack));
        s.mode = Mode::Crosshair;
        s.sprint_with_joystick = true;
        assert!(!s.visible(Control::Sprint));
        assert!(!s.visible(Control::Offhand));
    }

    #[test]
    fn player_visibility_overrides_the_scheme_and_survives_a_save() {
        let mut s = Settings {
            mode: Mode::Tap,
            ..Settings::default()
        };
        s.button_visibility[Control::Attack as usize] = SHOWN;
        s.button_visibility[Control::Chat as usize] = HIDDEN;
        assert!(s.visible(Control::Attack));
        assert!(!s.visible(Control::Chat));
        let file = temp_file("visibility");
        s.save(&file).unwrap();
        let read = Settings::load(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read, s);
    }

    #[test]
    fn menu_keyboard_positions_are_edited_per_screen() {
        let file = temp_file("menu-keyboard");
        std::fs::write(
            &file,
            br#"{"layout":{"inventoryKeyboard":{"x":0.25,"y":0.1,"size":0.08,"width":0.3},"pauseKeyboard":{"x":0.7,"y":0.2,"size":0.1}}}"#,
        )
        .unwrap();
        let mut s = Settings::default();
        s.apply_launcher_keymap(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(s.menu_keyboard[0].center, [0.25, 0.1]);
        assert!((s.menu_keyboard[0].width - 0.3).abs() < 0.0001);
        assert_eq!(s.menu_keyboard[1].center, [0.7, 0.2]);
        assert!((s.menu_keyboard[1].width - 0.22).abs() < 0.0001);
        let [x, y, w, h] = s.menu_keyboard_rect(true, 1600.0, 900.0);
        assert!((x + w / 2.0 - 400.0).abs() < 0.1);
        assert!((y + h / 2.0 - 90.0).abs() < 0.1);
    }

    #[test]
    fn per_key_opacity_replaces_the_old_global_value() {
        let file = temp_file("key-opacities");
        std::fs::write(
            &file,
            br#"{
                "opacity": 0.25,
                "keyOpacities": {
                    "jump": 0.4,
                    "custom.foo": 0.6,
                    "menu.foo": 0.3,
                    "inventoryEscape": 0.7
                },
                "bindings": {
                    "jump": "Space",
                    "custom.foo": "F3",
                    "menu.foo": "E"
                },
                "layout": {
                    "jump": {"x":0.8,"y":0.8,"size":0.1,"width":0.1},
                    "attack": {"x":0.9,"y":0.6,"size":0.1,"width":0.1},
                    "custom.foo": {"x":0.3,"y":0.3,"size":0.1,"width":0.1},
                    "menu.foo": {"x":0.4,"y":0.4,"size":0.1,"width":0.1},
                    "inventoryEscape": {"x":0.1,"y":0.1,"size":0.1,"width":0.2}
                },
                "menuKeys": [{"id":"menu.foo","screen":"inventory","label":"E"}]
            }"#,
        )
        .unwrap();
        let mut s = Settings::default();
        s.apply_launcher_keymap(&file);
        std::fs::remove_file(&file).unwrap();
        assert!((s.layouts[0][Control::Jump as usize].opacity - 0.4).abs() < 0.0001);
        assert!((s.layouts[0][Control::Attack as usize].opacity - 1.0).abs() < 0.0001);
        let custom = s.extra_buttons.iter().find(|b| b.label == "F3").unwrap();
        assert!((custom.placement.opacity - 0.6).abs() < 0.0001);
        let menu = s.menu_buttons.iter().find(|b| b.label == "E").unwrap();
        assert!((menu.placement.opacity - 0.3).abs() < 0.0001);
        assert!((s.menu_escape[0].opacity - 0.7).abs() < 0.0001);
    }

    #[test]
    fn missing_bad_or_partial_files_fall_back_to_defaults() {
        assert_eq!(Settings::load(&temp_file("absent")), Settings::default());
        let file = temp_file("bad");
        std::fs::write(&file, b"{ not json").unwrap();
        assert_eq!(Settings::load(&file), Settings::default());
        std::fs::write(&file, br#"{"mode":"dpad","left_handed":true}"#).unwrap();
        let read = Settings::load(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read.mode, Mode::Dpad);
        assert!(read.left_handed);
        assert_eq!(read.layouts, Settings::default().layouts);
    }

    #[test]
    fn sanitize_brings_controls_back_on_screen() {
        let mut s = Settings {
            mode: Mode::Tap,
            split_controls: true,
            ..Settings::default()
        };
        s.button_visibility[0] = 9;
        s.layouts[0][0] = Placement {
            center: [f32::NAN, 7.0],
            size: 0.0,
            width: 0.0,
            opacity: f32::INFINITY,
        };
        s.sanitize();
        assert!(!s.split_controls);
        assert_eq!(s.button_visibility[0], FOLLOW_SCHEME);
        let p = s.layouts[0][0];
        assert_eq!(p.center, [0.5, 0.975]);
        assert_eq!(p.size, 0.045);
        assert_eq!(p.opacity, 0.65);
    }

    #[test]
    fn sensitivity_stays_finite_and_in_range() {
        let mut s = Settings {
            sensitivity: f32::INFINITY,
            sensitivity_horizontal: 9.0,
            sensitivity_vertical: 0.0,
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(
            [
                s.sensitivity,
                s.sensitivity_horizontal,
                s.sensitivity_vertical
            ],
            [1.0, 3.0, 0.1]
        );
        // Files saved before these options existed keep the defaults.
        let read: Settings = serde_json::from_str(r#"{"mode":"tap"}"#).unwrap();
        assert_eq!(read.sensitivity, 1.0);
    }

    #[test]
    fn control_options_default_safely_and_stay_in_range() {
        let read: Settings = serde_json::from_str(r#"{"mode":"tap"}"#).unwrap();
        assert!(read.attack_button_look && !read.sprint_toggle && !read.dynamic_joystick);
        assert_eq!([read.dynamic_area_x, read.dynamic_area_y], [0.25, 1.0]);
        let mut s = Settings {
            button_scale: f32::NAN,
            dynamic_area_x: -1.0,
            dynamic_area_y: f32::INFINITY,
            ..Settings::default()
        };
        s.sanitize();
        assert_eq!(
            [s.button_scale, s.dynamic_area_x, s.dynamic_area_y],
            [1.0, 0.0, 1.0]
        );
        s.button_scale = 9.0;
        s.sanitize();
        assert_eq!(s.button_scale, 2.5);
    }

    #[test]
    fn the_marker_size_defaults_and_stays_in_range() {
        let mut s: Settings = serde_json::from_str(r#"{"mode":"tap"}"#).unwrap();
        assert_eq!(s.circle_size, 32.0);
        for (bad, fixed) in [(f32::NAN, 32.0), (1.0, 16.0), (500.0, 64.0)] {
            s.circle_size = bad;
            s.sanitize();
            assert_eq!(s.circle_size, fixed);
        }
    }

    #[test]
    fn left_hands_mirror_and_dpad_can_swap_jump_and_sneak() {
        let mut s = Settings::default();
        let right = s.placement(Control::Jump).center;
        s.left_handed = true;
        assert_eq!(
            s.placement(Control::Jump).center,
            [1.0 - right[0], right[1]]
        );
        s.left_handed = false;
        s.mode = Mode::Dpad;
        s.swap_jump_sneak = true;
        let row = s.layouts[Mode::Dpad.index()];
        assert_eq!(s.placement(Control::Jump), row[Control::Sneak as usize]);
        assert_eq!(s.placement(Control::Sneak), row[Control::Jump as usize]);
        // Only the D-pad swaps.
        s.mode = Mode::Crosshair;
        assert_eq!(s.slot(Control::Jump), Control::Jump as usize);
    }

    #[test]
    fn controls_stay_square_on_wide_surfaces() {
        let p = Placement::new(0.5, 0.5, 0.2);
        let [x, y, w, h] = p.rect(2.0);
        assert_eq!([w, h], [0.1, 0.2]);
        assert!(contains([x, y, w, h], [0.5, 0.5]));
        assert!(contains([x, y, w, h], [x + w, y + h]));
        assert!(!contains([x, y, w, h], [0.56, 0.5]));
    }

    #[test]
    fn factory_controls_are_on_screen_in_every_mode() {
        let s = Settings::default();
        for row in s.layouts {
            for p in row {
                let mut clamped = p;
                clamped.sanitize();
                assert_eq!(clamped, p);
            }
        }
    }
}
