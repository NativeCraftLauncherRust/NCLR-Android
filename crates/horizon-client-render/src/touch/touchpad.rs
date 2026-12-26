//! NCLR's versioned iOS touchpad profile, shared by drawing and hit testing.
use super::{Control, DOUBLE_TAP, DRAG_SLOP, HOLD_DELAY, Placement, TouchControls, layout};
use super::layout::Settings;
use crate::hud::{HudAtlas, HudBatch, Rect, rgba};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event::{MouseButton, TouchPhase};
use winit::keyboard::KeyCode;

pub const CONTROLLER_ENV: &str = "HORIZON_IOS_TOUCH_CONTROLLER";
const DEFAULT_ART: &str = "horizon/touchpad/default";
const UPLOAD_PREFIX: &str = "horizon/touchpad/upload/";
const MENU_ESCAPE: &str = "bedrock/native_so/esc";
const MENU_ESCAPE_PRESSED: &str = "bedrock/native_so/esc_pressed";
pub(crate) const MENU_ESCAPE_ART: &[(&str, &[u8])] = &[
    (MENU_ESCAPE, include_bytes!("assets/native_so/esc.png")),
    (MENU_ESCAPE_PRESSED, include_bytes!("assets/native_so/esc_pressed.png")),
];
const MAX_PNG_SIDE: u32 = 2048;
const PNG_TEXEL_BUDGET: u32 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    World,
    Inventory,
    Pause,
    Chat,
    WorldShortcuts,
}

impl Context {
    pub fn is_world(self) -> bool {
        matches!(self, Self::World | Self::WorldShortcuts)
    }

    fn layout_index(self) -> usize {
        if self.is_world() { Self::World as usize } else { self as usize }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    Key(KeyCode),
    Mouse(MouseButton),
    Keyboard,
    Builtin(Control),
    Paddle(bool),
}

impl Input {
    fn is_chord_modifier(self) -> bool {
        self.is_modifier() || self == Self::Key(KeyCode::F3)
    }

    fn is_modifier(self) -> bool {
        matches!(
            self,
            Self::Key(
                KeyCode::ShiftLeft | KeyCode::ShiftRight
                | KeyCode::ControlLeft | KeyCode::ControlRight
                | KeyCode::AltLeft | KeyCode::AltRight
                | KeyCode::SuperLeft | KeyCode::SuperRight
            )
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Binding {
    Single(Input),
    Combo(Arc<[Input]>),
}

impl Binding {
    fn parse(key: &str, keys: Option<&serde_json::Value>) -> Option<Self> {
        let single = launcher_input(key)?;
        let Some(keys) = keys else {
            return Some(Self::Single(single));
        };
        let mut inputs = Vec::new();
        for key in keys.as_array()? {
            let input = launcher_input(key.as_str()?)?;
            if !inputs.contains(&input) {
                inputs.push(input);
            }
        }
        if inputs.is_empty() {
            return None;
        }
        // Keep the selected order within each group.
        inputs.sort_by_key(|input| match *input {
            input if input.is_modifier() => 0,
            Input::Key(KeyCode::F3) => 1,
            _ => 2,
        });
        Some(Self::Combo(inputs.into()))
    }

    fn inputs(&self) -> &[Input] {
        match self {
            Self::Single(input) => std::slice::from_ref(input),
            Self::Combo(inputs) => inputs,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Trigger {
    #[default]
    Tap,
    Hold,
    Repeat,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Movement {
    #[default]
    Dpad,
    Joystick,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Interaction {
    #[default]
    Touch,
    Crosshair,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct Geometry {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default = "full_opacity")]
    opacity: f32,
}

fn full_opacity() -> f32 {
    1.0
}

fn default_touch_sensitivity() -> f32 {
    1.0
}

/// The launcher's 50%..1000% look-drag speed. Missing or bad values keep the
/// stock turn, and older files without the field stay at 100%.
fn touch_sensitivity(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.5, 10.0)
    } else {
        default_touch_sensitivity()
    }
}

/// The scene's opacity times the control's own, both bounded to what can be
/// seen and edited. Missing values keep every earlier layout fully visible.
fn combined_opacity(scene: f32, control: f32) -> f32 {
    let clamp = |value: f32| {
        if value.is_finite() {
            value.clamp(0.15, 1.0)
        } else {
            1.0
        }
    };
    clamp(scene) * clamp(control)
}

impl Geometry {
    fn valid(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .into_iter()
            .all(f32::is_finite)
            && self.width > 0.0
            && self.height > 0.0
    }

    fn placement(self, aspect: f32, square: bool) -> Placement {
        // Placement uses viewport-height units. Convert the shorter side
        // once, then use the same fitted rect for drawing and touch routing.
        let unit = aspect.min(1.0);
        let width = self.width.min(1.0) * unit;
        let height = if square {
            width
        } else {
            self.height.min(1.0) * unit
        };
        Placement {
            center: [
                self.x
                    .clamp(width / aspect / 2.0, 1.0 - width / aspect / 2.0),
                self.y.clamp(height / 2.0, 1.0 - height / 2.0),
            ],
            size: height,
            width,
            opacity: combined_opacity(self.opacity, 1.0),
        }
    }
}

#[derive(Deserialize)]
struct Record {
    id: String,
    #[serde(flatten)]
    geometry: Geometry,
    key: Option<String>,
    label: Option<String>,
    background: Option<String>,
    trigger: Option<Trigger>,
    #[serde(default)]
    swipe: bool,
    #[serde(default, rename = "repeatRate")]
    repeat_rate: Option<serde_json::Value>,
    #[serde(default, rename = "showInKeyboardMouseMode")]
    show_in_keyboard_mouse_mode: bool,
}

#[derive(Clone, Copy)]
struct ButtonOptions {
    trigger: Trigger,
    swipe: bool,
    repeat_interval: Duration,
}

impl ButtonOptions {
    fn new(trigger: Trigger, swipe: bool, rate: Option<&serde_json::Value>) -> Self {
        let rate = rate.and_then(serde_json::Value::as_f64)
            .unwrap_or(10.0).clamp(1.0, 15.0).round();
        Self {
            trigger,
            swipe,
            repeat_interval: Duration::from_secs_f64(1.0 / rate),
        }
    }
}

struct Builtin {
    geometry: Geometry,
    options: ButtonOptions,
    explicit_trigger: bool,
    show_in_keyboard_mouse_mode: bool,
}

struct Button {
    geometry: Geometry,
    binding: Binding,
    label: String,
    background: Option<String>,
    options: ButtonOptions,
    show_in_keyboard_mouse_mode: bool,
}

#[derive(Default)]
struct Layout {
    builtins: BTreeMap<usize, Builtin>,
    custom: Vec<Button>,
}

impl Layout {
    fn parse(context: Context, records: Vec<serde_json::Value>, movement: Movement, legacy: bool) -> Self {
        let mut layout = Self::default();
        let mut ids = HashSet::new();
        for value in records {
            let Ok(record) = Record::deserialize(&value) else {
                continue;
            };
            if !record.geometry.valid() {
                continue;
            }
            let builtin = (context == Context::World)
                .then(|| Control::from_launcher_id(&record.id))
                .flatten()
                .filter(|control| *control != Control::Move || record.id == "move");
            let trigger = match record.trigger {
                Some(Trigger::Tap | Trigger::Hold) if legacy => Trigger::Hold,
                Some(trigger) => trigger,
                None if legacy && record.key.is_some() => Trigger::Hold,
                None => builtin.map_or(Trigger::Tap, |control| builtin_default_trigger(control, movement)),
            };
            let options = ButtonOptions::new(trigger, record.swipe, record.repeat_rate.as_ref());
            if let Some(builtin) = builtin {
                layout.builtins.insert(
                    builtin as usize,
                    Builtin {
                        geometry: record.geometry,
                        options,
                        explicit_trigger: record.trigger.is_some(),
                        show_in_keyboard_mouse_mode: record.show_in_keyboard_mouse_mode,
                    },
                );
            } else if menu_escape(context, &record.id) {
                // The launcher's official menu Escape is a layout row, not a
                // custom key: keep its editable geometry and one fixed action.
                // Layers are stored bottom to top. The Esc is the menu's own
                // outline, so it sits under user-added controls.
                layout.custom.insert(0, Button {
                    geometry: record.geometry,
                    binding: Binding::Single(Input::Key(KeyCode::Escape)),
                    label: String::new(),
                    background: None,
                    options,
                    show_in_keyboard_mouse_mode: record.show_in_keyboard_mouse_mode,
                });
            } else if record.id.strip_prefix("custom-").is_some_and(uuid)
                && let Some(key) = record.key.as_deref()
                && let Some(binding) = Binding::parse(key, value.get("keys"))
                && ids.insert(record.id)
            {
                layout.custom.push(Button {
                    geometry: record.geometry,
                    binding,
                    label: record.label.unwrap_or_else(|| key.to_owned()),
                    background: record
                        .background
                        .filter(|file| {
                            file.strip_suffix(".png").is_some_and(uuid)
                                || context == Context::Chat && chat_button_art(file).is_some()
                        }),
                    options,
                    show_in_keyboard_mouse_mode: record.show_in_keyboard_mouse_mode,
                });
            }
        }
        layout
    }
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn menu_escape(context: Context, id: &str) -> bool {
    matches!(context, Context::Inventory | Context::Pause) && id == "escape"
}

pub fn launcher_input(label: &str) -> Option<Input> {
    let label = label.trim().to_ascii_lowercase();
    let key = match label.as_str() {
        "mouseleft" => return Some(Input::Mouse(MouseButton::Left)),
        "mouseright" => return Some(Input::Mouse(MouseButton::Right)),
        "mousemiddle" => return Some(Input::Mouse(MouseButton::Middle)),
        "keyboard" | "键盘" => return Some(Input::Keyboard),
        "esc" => "escape",
        "ctrl" | "control" => "left.control",
        "shift" => "left.shift",
        "alt" | "option" => "left.alt",
        "cmd" | "command" | "super" => "left.win",
        "return" => "enter",
        "arrowup" => "up",
        "arrowdown" => "down",
        "arrowleft" => "left",
        "arrowright" => "right",
        "backtab" => "tab",
        other => other,
    };
    horizon_client_input::keybinds::key_code(&format!("key.keyboard.{key}")).map(Input::Key)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Rows {
    world: Vec<serde_json::Value>,
    inventory: Vec<serde_json::Value>,
    pause: Vec<serde_json::Value>,
    chat: Option<Vec<serde_json::Value>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SceneOpacities {
    world: Option<f32>,
    inventory: Option<f32>,
    pause: Option<f32>,
    chat: Option<f32>,
}

impl SceneOpacities {
    fn get(&self, context: Context, legacy: f32) -> f32 {
        match context {
            Context::World | Context::WorldShortcuts => self.world.unwrap_or(legacy),
            Context::Inventory => self.inventory.unwrap_or(legacy),
            Context::Pause => self.pause.unwrap_or(legacy),
            Context::Chat => self.chat.unwrap_or(1.0),
        }
    }
}

#[derive(Deserialize)]
struct File {
    version: u32,
    #[serde(default, rename = "buttonModesVersion")]
    button_modes_version: u32,
    #[serde(default, rename = "joystickSprint")]
    joystick_sprint: bool,
    #[serde(default)]
    movement: Movement,
    #[serde(default)]
    interaction: Interaction,
    #[serde(default = "default_touch_sensitivity")]
    sensitivity: f32,
    #[serde(default = "full_opacity")]
    opacity: f32,
    #[serde(default)]
    opacities: Option<SceneOpacities>,
    #[serde(default)]
    layouts: Rows,
}

pub(super) struct Profile {
    movement: Movement,
    joystick_sprint: bool,
    joystick_guard: f32,
    interaction: Interaction,
    sensitivity: f32,
    opacities: [f32; 4],
    layouts: [Layout; 4],
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            movement: Movement::default(),
            joystick_sprint: false,
            joystick_guard: 0.0,
            interaction: Interaction::default(),
            sensitivity: default_touch_sensitivity(),
            opacities: [1.0; 4],
            layouts: [
                Layout::default(),
                Layout::default(),
                Layout::default(),
                default_chat_layout(),
            ],
        }
    }
}

fn default_chat_layout() -> Layout {
    // Match the launcher's editable chat defaults. Keep both controls above
    // the text field and away from the right display edge.
    Layout {
        custom: [
            (0.74, Input::Keyboard, "native_so/keyboard.png"),
            (0.87, Input::Key(KeyCode::Escape), "native_so/esc.png"),
        ]
        .into_iter()
        .map(|(x, input, art)| Button {
            geometry: Geometry {
                x,
                y: 0.15,
                width: 0.075,
                height: 0.075,
                opacity: 1.0,
            },
            binding: Binding::Single(input),
            label: String::new(),
            background: Some(art.to_owned()),
            options: ButtonOptions::new(Trigger::Tap, false, None),
            show_in_keyboard_mouse_mode: false,
        })
        .collect(),
        ..Layout::default()
    }
}

fn chat_button_art(background: &str) -> Option<[&'static str; 2]> {
    match background {
        "native_so/esc.png" => Some([MENU_ESCAPE, MENU_ESCAPE_PRESSED]),
        "native_so/keyboard.png" => Some([
            "bedrock/native_so/keyboard",
            "bedrock/native_so/keyboard_pressed",
        ]),
        _ => None,
    }
}

impl Profile {
    fn load(home: &Path) -> Self {
        let mut profile = Self::load_native(home);
        let overrides_modified = std::fs::metadata(home.join("touch-overrides.json"))
            .and_then(|metadata| metadata.modified()).ok();
        let profile_modified = std::fs::metadata(home.join("touchpad.json"))
            .and_then(|metadata| metadata.modified()).ok();
        if overrides_modified.is_some()
            && (profile_modified.is_none() || overrides_modified > profile_modified)
        {
            profile.apply_overrides(home);
        }
        profile
    }

    fn load_native(home: &Path) -> Self {
        let result = std::fs::read(home.join("touchpad.json"));
        let profile = match result {
            Ok(bytes) => Self::parse(&bytes).unwrap_or_else(|| {
                log::warn!("Invalid touchpad.json version or settings; using factory touchpad");
                Self::default()
            }),
            Err(error) => {
                if error.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("Could not read touchpad.json: {error}");
                }
                Self::default()
            }
        };
        profile
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let file: File = serde_json::from_slice(bytes).ok()?;
        // Apply the original page-wide value to the scenes it covered.
        let values = file.opacities.unwrap_or_default();
        let opacities = [Context::World, Context::Inventory, Context::Pause, Context::Chat]
            .map(|context| combined_opacity(values.get(context, file.opacity), 1.0));
        let parse = |context, records| {
            Layout::parse(context, records, file.movement, file.button_modes_version == 0)
        };
        (file.version == 1).then(|| Self {
            movement: file.movement,
            joystick_sprint: file.joystick_sprint,
            joystick_guard: file.layouts.world.iter()
                .find(|row| row["id"] == "move")
                .map_or(0.0, layout::joystick_guard),
            interaction: file.interaction,
            sensitivity: touch_sensitivity(file.sensitivity),
            opacities,
            layouts: [
                parse(Context::World, file.layouts.world),
                parse(Context::Inventory, file.layouts.inventory),
                parse(Context::Pause, file.layouts.pause),
                file.layouts.chat.map_or_else(default_chat_layout, |rows| {
                    parse(Context::Chat, rows)
                }),
            ],
        })
    }

    fn layout(&self, context: Context) -> &Layout {
        &self.layouts[context.layout_index()]
    }

    fn sensitivity(&self) -> f32 {
        self.sensitivity
    }

    fn layout_mut(&mut self, context: Context) -> &mut Layout {
        &mut self.layouts[context.layout_index()]
    }

    /// Applies `touch-overrides.json` on top of the launcher's profile: the
    /// in-game editor's moves, kept out of the launcher's own file. `builtins`
    /// is the world scene; `scenes` holds the menus.
    fn apply_overrides(&mut self, home: &std::path::Path) {
        let Ok(text) = std::fs::read_to_string(home.join("touch-overrides.json")) else {
            return;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            return;
        };
        if let Some(map) = json.get("builtins").and_then(serde_json::Value::as_object) {
            self.apply_scene(Context::World, map);
        }
        if let Some(scenes) = json.get("scenes").and_then(serde_json::Value::as_object) {
            for (name, context) in [
                ("inventory", Context::Inventory),
                ("pause", Context::Pause),
                ("chat", Context::Chat),
            ] {
                if let Some(map) = scenes.get(name).and_then(serde_json::Value::as_object) {
                    self.apply_scene(context, map);
                }
            }
        }
    }

    /// One scene's built-in controls from an overrides map.
    fn apply_scene(&mut self, context: Context, map: &serde_json::Map<String, serde_json::Value>) {
        for (key, value) in map {
            let Ok(index) = key.parse::<usize>() else {
                continue;
            };
            let Some(button) = self.layout_mut(context).builtins.get_mut(&index) else {
                continue;
            };
            let number = |field: &str| value.get(field).and_then(serde_json::Value::as_f64);
            if let Some(x) = number("x") {
                button.geometry.x = x as f32;
            }
            if let Some(y) = number("y") {
                button.geometry.y = y as f32;
            }
            if let Some(width) = number("width") {
                button.geometry.width = width as f32;
            }
            if let Some(height) = number("height") {
                button.geometry.height = height as f32;
            }
            if let Some(opacity) = number("opacity") {
                button.geometry.opacity = (opacity as f32).clamp(0.1, 1.0);
            }
        }
    }

    fn opacity(&self, context: Context) -> f32 {
        self.opacities[context.layout_index()]
    }
}

/// The scene an editor selection names: 0 world, 1 inventory, 2 pause, 3 chat.
fn scene_context(scene: u8) -> Context {
    match scene {
        1 => Context::Inventory,
        2 => Context::Pause,
        3 => Context::Chat,
        _ => Context::World,
    }
}

fn builtin_default_trigger(control: Control, movement: Movement) -> Trigger {
    if control == Control::Sprint
        || control == Control::Sneak && matches!(movement, Movement::Dpad)
    {
        Trigger::Hold
    } else {
        Trigger::Tap
    }
}

fn world_geometry(control: Control, aspect: f32) -> Geometry {
    let (x, y, size) = match control {
        Control::Move => (0.14, 0.74, 0.48),
        Control::Sprint => (0.30, 0.90, 0.16),
        Control::Jump => (0.86, 0.78, 0.16),
        Control::Sneak => (0.72, 0.88, 0.09),
        Control::Attack => (0.86, 0.61, 0.16),
        Control::Use => (0.86, 0.45, 0.16),
        Control::Inventory => (0.73, 0.95, 0.075),
        Control::Offhand => (0.80, 0.96, 0.075),
        Control::Shield => (0.92, 0.36, 0.12),
        Control::Keyboard => {
            let size = 0.075;
            let center = (0.018 + size / 2.0) * aspect.min(1.0);
            (center / aspect, center, size)
        }
        Control::Pause
        | Control::Chat
        | Control::Settings
        | Control::Debug
        | Control::Perspective => {
            let index = match control {
                Control::Pause => -2.0,
                Control::Chat => -1.0,
                Control::Settings => 0.0,
                Control::Debug => 1.0,
                _ => 2.0,
            };
            let size = 0.075;
            (
                0.5 + index * size * 1.04 / aspect.max(1.0),
                (size / 2.0 + 0.012) * aspect.min(1.0),
                size,
            )
        }
    };
    Geometry {
        x,
        y,
        width: size,
        height: size,
        opacity: 1.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Press(Input),
    ComboPress(Input),
    Release(Input),
    Click(Input),
    // Standalone and chord modifiers participate in the game's live modifier word.
    Modifier(KeyCode, bool),
}

const REPEAT_DELAY: Duration = Duration::from_millis(350);
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ButtonId {
    Custom(usize),
    Builtin(Control),
}

struct SneakTap {
    start: [f32; 2],
    since: Instant,
    rect: [f32; 4],
    valid: bool,
}

impl SneakTap {
    fn contains(&self, point: [f32; 2], aspect: f32) -> bool {
        layout::contains(self.rect, point)
            && ((point[0] - self.start[0]) * aspect).hypot(point[1] - self.start[1]) <= DRAG_SLOP
    }
}

struct Contact {
    button: ButtonId,
    binding: Binding,
    options: ButtonOptions,
    previous: [f32; 2],
    next_repeat: Instant,
    polled: bool,
    latched_here: bool,
    sneak_tap: Option<SneakTap>,
}

#[derive(Default)]
pub(super) struct Contacts {
    context: Option<Context>,
    // Keep cancelled fingers claimed until their release. A release must
    // never become an inventory click after the button changed screens.
    fingers: BTreeMap<u64, Option<Contact>>,
    latched: BTreeMap<ButtonId, (Binding, [f32; 2])>,
    movement_pulse: Option<[f32; 2]>,
    last_sneak_tap: Option<Instant>,
}

#[derive(Default)]
pub struct Delivery {
    pub consumed: bool,
    pub edges: Vec<Edge>,
    pub swipe: [f32; 2],
}

impl Contacts {
    fn reset(&mut self, context: Option<Context>) -> Vec<Edge> {
        self.context = context;
        self.movement_pulse = None;
        self.last_sneak_tap = None;
        let holds: Vec<_> = self
            .fingers
            .values_mut()
            .filter_map(Option::take)
            .filter(|contact| contact.options.trigger == Trigger::Tap)
            .map(|contact| contact.binding)
            .chain(std::mem::take(&mut self.latched).into_values().map(|(binding, _)| binding))
            .collect();
        self.release_holds(&holds)
    }

    fn holds(&self) -> impl Iterator<Item = &Binding> {
        self.fingers
            .values()
            .flatten()
            .filter(|contact| contact.options.trigger == Trigger::Tap)
            .map(|contact| &contact.binding)
            .chain(self.latched.values().map(|(binding, _)| binding))
    }

    fn touching(&self, button: ButtonId) -> bool {
        self.fingers.values().flatten().any(|contact| contact.button == button)
    }

    fn pressed(&self, button: ButtonId) -> bool {
        self.latched.contains_key(&button) || self.touching(button)
    }

    fn movement_point(&self) -> Option<[f32; 2]> {
        let move_button = ButtonId::Builtin(Control::Move);
        self.fingers.values().flatten()
            .find(|contact| contact.button == move_button && contact.options.trigger == Trigger::Tap)
            .map(|contact| contact.previous)
            .or_else(|| self.latched.get(&move_button).map(|(_, point)| *point))
    }

    fn held(&self, input: Input) -> bool {
        self.holds().any(|binding| match binding {
            Binding::Single(key) => *key == input,
            Binding::Combo(inputs) => input != Input::Keyboard && inputs.contains(&input),
        })
    }

    fn press(&self, binding: &Binding, hold: bool) -> Vec<Edge> {
        let inputs = match binding {
            Binding::Single(Input::Key(key)) if Input::Key(*key).is_modifier() => {
                // The virtual cursor reads the live modifier state on mouse down.
                let input = Input::Key(*key);
                if self.held(input) {
                    return Vec::new();
                }
                return if hold {
                    vec![Edge::Modifier(*key, true), Edge::Press(input)]
                } else {
                    vec![Edge::Modifier(*key, true), Edge::Click(input), Edge::Modifier(*key, false)]
                };
            }
            Binding::Single(input) => {
                return if !hold {
                    vec![Edge::Click(*input)]
                } else if !self.held(*input) {
                    vec![Edge::Press(*input)]
                } else {
                    Vec::new()
                };
            }
            Binding::Combo(inputs) => inputs,
        };
        let mut edges = Vec::new();
        for &input in inputs.iter().filter(|&&input| input != Input::Keyboard) {
            if let Input::Key(key) = input
                && input.is_modifier()
                && !self.held(input)
            {
                edges.push(Edge::Modifier(key, true));
            }
            // A click can retrigger an ordinary key another finger holds.
            // A held modifier already serves the chord and must not toggle again.
            if !self.held(input) || (!hold && !input.is_chord_modifier()) {
                edges.push(Edge::ComboPress(input));
            }
        }
        if inputs.contains(&Input::Keyboard) {
            edges.push(Edge::Press(Input::Keyboard));
        }
        if !hold {
            edges.extend(self.release_holds(std::slice::from_ref(binding)));
        }
        edges
    }

    fn release_holds(&self, bindings: &[Binding]) -> Vec<Edge> {
        let mut released = HashSet::new();
        let mut edges = Vec::new();
        for binding in bindings {
            for &input in binding.inputs().iter().rev() {
                if input == Input::Keyboard {
                    continue;
                }
                if released.insert(input) && !self.held(input) {
                    edges.push(Edge::Release(input));
                    if let Input::Key(key) = input && input.is_modifier() {
                        edges.push(Edge::Modifier(key, false));
                    }
                }
            }
        }
        // A reset can release several chords at once. Finish all ordinary
        // releases before letting go of any modifier.
        edges.sort_by_key(|edge| match *edge {
            Edge::Release(input) if !input.is_chord_modifier() => 0,
            Edge::Release(Input::Key(KeyCode::F3)) => 1,
            _ => 2,
        });
        edges
    }

    fn toggle(&mut self, contact: &mut Contact) -> Vec<Edge> {
        if let Some((binding, _)) = self.latched.remove(&contact.button) {
            self.release_holds(&[binding])
        } else {
            let edges = self.press(&contact.binding, true);
            self.latched.insert(contact.button, (contact.binding.clone(), contact.previous));
            contact.latched_here = true;
            edges
        }
    }

    fn begin(&mut self, id: u64, mut contact: Contact) -> Delivery {
        let edges = match contact.options.trigger {
            Trigger::Tap => self.press(&contact.binding, true),
            Trigger::Hold if contact.sneak_tap.is_some() => {
                let tap = contact.sneak_tap.as_mut().unwrap();
                for active in self.fingers.values_mut().flatten() {
                    if let Some(other) = &mut active.sneak_tap {
                        other.valid = false;
                        tap.valid = false;
                    }
                }
                if !tap.valid {
                    self.last_sneak_tap = None;
                }
                Vec::new()
            }
            Trigger::Hold if !self.touching(contact.button) => self.toggle(&mut contact),
            Trigger::Repeat => {
                if contact.button == ButtonId::Builtin(Control::Move) {
                    self.movement_pulse = Some(contact.previous);
                }
                self.press(&contact.binding, false)
            }
            Trigger::Hold => Vec::new(),
        };
        self.fingers.insert(id, Some(contact));
        Delivery {
            consumed: true,
            edges,
            ..Delivery::default()
        }
    }

    fn update(&mut self, id: u64, phase: TouchPhase, point: [f32; 2], aspect: f32, now: Instant) -> Delivery {
        let Some(finger) = self.fingers.get_mut(&id) else {
            return Delivery::default();
        };
        let mut result = Delivery {
            consumed: true,
            ..Delivery::default()
        };
        match phase {
            TouchPhase::Moved => {
                if let Some(contact) = finger {
                    if contact.options.swipe {
                        result.swipe = [
                            point[0] - contact.previous[0],
                            point[1] - contact.previous[1],
                        ];
                    }
                    if let Some(tap) = &mut contact.sneak_tap {
                        tap.valid &= tap.contains(point, aspect);
                    }
                    contact.previous = point;
                    if let Some((_, latched_point)) = self.latched.get_mut(&contact.button) {
                        *latched_point = point;
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                if let Some(Some(mut contact)) = self.fingers.remove(&id) {
                    if let Some(tap) = &contact.sneak_tap {
                        let last = self.last_sneak_tap.take();
                        if phase == TouchPhase::Ended && tap.valid && tap.contains(point, aspect)
                            && now.duration_since(tap.since) < HOLD_DELAY
                        {
                            if last.is_some_and(|last| now.duration_since(last) < DOUBLE_TAP) {
                                result.edges = self.toggle(&mut contact);
                            } else {
                                self.last_sneak_tap = Some(now);
                            }
                        }
                        return result;
                    }
                    match contact.options.trigger {
                        Trigger::Tap => {
                            if contact.button == ButtonId::Builtin(Control::Move)
                                && !contact.polled
                                && phase == TouchPhase::Ended
                            {
                                self.movement_pulse = Some(contact.previous);
                            }
                            result.edges = self.release_holds(&[contact.binding]);
                        }
                        Trigger::Hold if phase == TouchPhase::Cancelled && contact.latched_here => {
                            if let Some((binding, _)) = self.latched.remove(&contact.button) {
                                result.edges = self.release_holds(&[binding]);
                            }
                        }
                        _ => {}
                    }
                }
            }
            TouchPhase::Started => {}
        }
        result
    }

    fn repeats(&mut self, now: Instant) -> Vec<Vec<Edge>> {
        let mut bindings = Vec::new();
        for contact in self.fingers.values_mut().flatten() {
            if contact.options.trigger == Trigger::Repeat && now >= contact.next_repeat {
                contact.next_repeat += contact.options.repeat_interval;
                if contact.next_repeat <= now {
                    contact.next_repeat = now + contact.options.repeat_interval;
                }
                if contact.button == ButtonId::Builtin(Control::Move) {
                    self.movement_pulse = Some(contact.previous);
                }
                if !bindings.contains(&contact.binding) {
                    bindings.push(contact.binding.clone());
                }
            }
        }
        bindings
            .iter()
            .map(|binding| self.press(binding, false))
            .collect()
    }
}

/// The fingers editing the layout: one moves the control it grabbed, a second
/// one pinches to resize it, and a tap that did not move cycles its opacity.
pub(super) struct Edit {
    finger: u64,
    control: usize,
    /// The scene being edited: 0 world, 1 inventory, 2 pause, 3 chat.
    scene: u8,
    /// From the control's centre to the finger, so it does not jump on grab.
    grab: [f32; 2],
    /// A second finger pinching: its id, the start distance, and the control's
    /// width and height when it landed.
    pinch: Option<(u64, f32, f32, f32)>,
    /// The first finger moved: a tap that did not is an opacity change.
    moved: bool,
    /// The control's x, y, width, height and opacity when the gesture began.
    before: [f32; 5],
}

impl TouchControls {
    pub fn load_ios_controller(home: Option<&Path>, selection: Option<&str>) -> Self {
        Self::load_ios_controller_with_profile(home, selection, false)
    }

    /// Native editor saves own touchpad.json directly, so explicit reloads
    /// skip the separate legacy engine-editor overrides.
    pub fn reload_native_ios_controller(home: Option<&Path>, selection: Option<&str>) -> Self {
        Self::load_ios_controller_with_profile(home, selection, true)
    }

    fn load_ios_controller_with_profile(home: Option<&Path>, selection: Option<&str>, native: bool) -> Self {
        let mut controls = Self::default();
        controls.home = home.map(Path::to_path_buf);
        if selection == Some("touchpad") {
            let mut profile = home.map_or_else(Profile::default, |home| {
                if native { Profile::load_native(home) } else { Profile::load(home) }
            });
            controls.settings.experimental_pixel_touch = true;
            controls.settings.sensitivity = profile.sensitivity();
            controls.settings.joystick_guard = profile.joystick_guard;
            controls.settings.bedrock_joystick = matches!(profile.movement, Movement::Joystick);
            controls.settings.bedrock_crosshair =
                matches!(profile.interaction, Interaction::Crosshair);
            controls.settings.sprint_with_joystick =
                controls.settings.bedrock_joystick && profile.joystick_sprint;
            controls.settings.sprint_button = controls.settings.bedrock_joystick;
            controls.settings.offhand_button = profile
                .layout(Context::World)
                .builtins
                .contains_key(&(Control::Offhand as usize));
            controls.settings.launcher_trigger_modes = true;
            // A widened touch aim and a held-attack rate have no switch in the
            // launcher yet: the keymap carries them for either controller.
            if let Some(home) = home {
                let mut probe = layout::Settings::default();
                probe.apply_launcher_keymap(&home.join("keymap.json"));
                controls.settings.hitbox = probe.hitbox;
                controls.settings.attack_speed = probe.attack_speed;
                controls.settings.acceleration_sensitivity = probe.acceleration_sensitivity;
                controls.settings.cursor_scale = probe.cursor_scale;
                controls.settings.hotbar_scale = probe.hotbar_scale;
                controls.settings.look_damping = probe.look_damping;
                if let Ok(bytes) = std::fs::read(home.join("keymap.json"))
                    && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes)
                    && let Some(sensitivity) = json.get("sensitivity").and_then(|v| v.as_f64())
                {
                    profile.sensitivity = touch_sensitivity(sensitivity as f32);
                    controls.settings.sensitivity = profile.sensitivity;
                }
            }
            controls.touchpad = Some(profile);
            log::info!("Horizon: touchpad button modes enabled");
        } else {
            if let Some(home) = home {
                controls
                    .settings
                    .apply_launcher_keymap(&home.join("keymap.json"));
            }
            if selection == Some("keypad") {
                controls.launcher_keypad = true;
                controls.settings.experimental_pixel_touch = false;
            }
        }
        controls
    }

    /// Writes one of the in-game panel's settings back to `keymap.json`,
    /// keeping the file's other keys (the launcher's own save may drop the
    /// ones it does not know).
    pub fn save_touch_option(&mut self, key: &str, value: serde_json::Value) {
        let Some(home) = &self.home else {
            return;
        };
        if key == "sensitivity" {
            if let Some(value) = value.as_f64() {
                let sensitivity = touch_sensitivity(value as f32);
                self.settings.sensitivity = sensitivity;
                if let Some(profile) = self.touchpad.as_mut() {
                    profile.sensitivity = sensitivity;
                    let path = home.join("touchpad.json");
                    if let Ok(bytes) = std::fs::read(&path)
                        && let Ok(mut profile_json) = serde_json::from_slice::<serde_json::Value>(&bytes)
                        && profile_json.get("version").and_then(|v| v.as_u64()) == Some(1)
                        && let Some(map) = profile_json.as_object_mut()
                    {
                        map.insert("sensitivity".to_owned(), serde_json::json!(sensitivity));
                        if let Ok(text) = serde_json::to_string_pretty(&profile_json)
                            && let Err(error) = std::fs::write(path, text)
                        {
                            log::warn!("touchpad sensitivity was not saved: {error}");
                        }
                    }
                }
            }
        };
        let path = home.join("keymap.json");
        let mut json: serde_json::Value = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let Some(map) = json.as_object_mut() else {
            return;
        };
        map.insert(key.to_owned(), value);
        let Ok(text) = serde_json::to_string_pretty(&json) else {
            return;
        };
        if let Err(e) = std::fs::write(&path, text) {
            log::warn!("the touch setting {key} was not written: {e}");
        }
    }

    pub fn has_touchpad(&self) -> bool {
        self.touchpad.is_some()
    }

    /// The built-in control of `context` under `point`, if any.
    fn builtin_at(&self, context: Context, point: [f32; 2], aspect: f32) -> Option<usize> {
        let profile = self.touchpad.as_ref()?;
        profile
            .layout(context)
            .builtins
            .iter()
            .find(|(_, button)| {
                super::layout::contains(
                    button.geometry.placement(aspect, false).rect(aspect),
                    point,
                )
            })
            .map(|(index, _)| *index)
    }

    /// The scene the editor works on (`editScene` in keymap.json).
    fn edit_context(&self) -> (u8, Context) {
        let scene = self.settings.edit_scene.min(3);
        (scene, scene_context(scene))
    }

    /// The in-game layout editor (`layoutEditor` in keymap.json): the finger
    /// that starts on a built-in control moves it. True when the editor took
    /// the touch. Moves are written to `touch-overrides.json` on release, so
    /// the launcher's `touchpad.json` stays as it wrote it.
    pub fn layout_edit(
        &mut self,
        id: u64,
        phase: winit::event::TouchPhase,
        point: [f32; 2],
        aspect: f32,
    ) -> bool {
        use winit::event::TouchPhase;
        if !self.settings.layout_editor {
            return false;
        }
        let (scene, context) = self.edit_context();
        match phase {
            TouchPhase::Started => {
                if let Some(edit) = self.edit.as_mut() {
                    if edit.finger != id && edit.pinch.is_none() {
                        // A second finger on the same gesture: pinch to resize.
                        let Some(profile) = self.touchpad.as_ref() else {
                            return false;
                        };
                        let Some(button) = profile.layout(context).builtins.get(&edit.control)
                        else {
                            return false;
                        };
                        let center = button.geometry.placement(aspect, false).center;
                        let first = [center[0] + edit.grab[0], center[1] + edit.grab[1]];
                        let distance = ((point[0] - first[0]) * aspect)
                            .hypot(point[1] - first[1])
                            .max(0.01);
                        edit.pinch = Some((
                            id,
                            distance,
                            button.geometry.width,
                            button.geometry.height,
                        ));
                        return true;
                    }
                    return false;
                }
                let Some(control) = self.builtin_at(context, point, aspect) else {
                    return false;
                };
                let Some(profile) = self.touchpad.as_ref() else {
                    return false;
                };
                let Some(button) = profile.layout(context).builtins.get(&control) else {
                    return false;
                };
                let center = button.geometry.placement(aspect, false).center;
                let geometry = button.geometry;
                let before = [
                    geometry.x,
                    geometry.y,
                    geometry.width,
                    geometry.height,
                    geometry.opacity,
                ];
                self.layout_history.push((scene, control, before));
                if self.layout_history.len() > 24 {
                    self.layout_history.remove(0);
                }
                self.edit = Some(Edit {
                    finger: id,
                    control,
                    scene,
                    grab: [point[0] - center[0], point[1] - center[1]],
                    pinch: None,
                    moved: false,
                    before,
                });
                true
            }
            TouchPhase::Moved => {
                let Some(edit) = self.edit.as_ref() else {
                    return false;
                };
                let (control, grab, pinch) = (edit.control, edit.grab, edit.pinch);
                if let Some((pinch_id, start_distance, start_width, start_height)) = pinch {
                    if pinch_id != id {
                        return false;
                    }
                    let Some(profile) = self.touchpad.as_ref() else {
                        return false;
                    };
                    let Some(button) = profile.layout(context).builtins.get(&control) else {
                        return false;
                    };
                    let center = button.geometry.placement(aspect, false).center;
                    let first = [center[0] + grab[0], center[1] + grab[1]];
                    let distance = ((point[0] - first[0]) * aspect)
                        .hypot(point[1] - first[1])
                        .max(0.01);
                    let scale = (distance / start_distance).clamp(0.4, 3.0);
                    let Some(profile) = self.touchpad.as_mut() else {
                        return false;
                    };
                    let Some(button) = profile.layout_mut(context).builtins.get_mut(&control)
                    else {
                        return false;
                    };
                    button.geometry.width = (start_width * scale).clamp(0.03, 0.6);
                    button.geometry.height = (start_height * scale).clamp(0.03, 0.6);
                    return true;
                }
                if edit.finger != id {
                    return false;
                }
                if let Some(edit) = self.edit.as_mut() {
                    edit.moved = true;
                }
                let Some(profile) = self.touchpad.as_mut() else {
                    return false;
                };
                let Some(button) = profile.layout_mut(context).builtins.get_mut(&control) else {
                    return false;
                };
                button.geometry.x = (point[0] - grab[0]).clamp(0.0, 1.0);
                button.geometry.y = (point[1] - grab[1]).clamp(0.0, 1.0);
                true
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                let Some(edit) = self.edit.as_mut() else {
                    return false;
                };
                if let Some((pinch_id, ..)) = edit.pinch {
                    if pinch_id == id {
                        edit.pinch = None;
                        self.save_layout_overrides();
                        return true;
                    }
                    return false;
                }
                if edit.finger != id {
                    return false;
                }
                let (control, moved, before) = (edit.control, edit.moved, edit.before);
                if !moved {
                    // A tap cycles this control's opacity.
                    let next = match before[4] {
                        opacity if opacity > 0.85 => 0.75,
                        opacity if opacity > 0.6 => 0.5,
                        opacity if opacity > 0.35 => 0.25,
                        _ => 1.0,
                    };
                    if let Some(profile) = self.touchpad.as_mut()
                        && let Some(button) =
                            profile.layout_mut(context).builtins.get_mut(&control)
                    {
                        button.geometry.opacity = next;
                    }
                }
                self.edit = None;
                self.save_layout_overrides();
                true
            }
        }
    }

    /// Saves the edited layout as `touch-preset.json`: the panel's "保存预设".
    pub fn layout_save_preset(&self) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        let overrides = home.join("touch-overrides.json");
        if !overrides.exists() {
            return false;
        }
        std::fs::copy(overrides, home.join("touch-preset.json")).is_ok()
    }

    /// Puts `touch-preset.json` back: the panel's "加载预设".
    pub fn layout_load_preset(&mut self) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        let preset = home.join("touch-preset.json");
        if !preset.exists() {
            return false;
        }
        if std::fs::copy(preset, home.join("touch-overrides.json")).is_err() {
            return false;
        }
        self.touchpad = Some(Profile::load(home));
        true
    }

    /// Writes the live layout to `touch-layout-export.json` for sharing.
    pub fn layout_export(&self) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        self.save_layout_overrides();
        std::fs::copy(
            home.join("touch-overrides.json"),
            home.join("touch-layout-export.json"),
        )
        .is_ok()
    }

    /// Reads `touch-layout-export.json` back: the panel's "导入布局".
    pub fn layout_import(&mut self) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        let source = home.join("touch-layout-export.json");
        if !source.exists() {
            return false;
        }
        if std::fs::copy(source, home.join("touch-overrides.json")).is_err() {
            return false;
        }
        self.touchpad = Some(Profile::load(home));
        true
    }

    /// Drops the editor's overrides and returns to the launcher's layout.
    pub fn layout_reset(&mut self) -> bool {
        let Some(home) = &self.home else {
            return false;
        };
        let _ = std::fs::remove_file(home.join("touch-overrides.json"));
        self.touchpad = Some(Profile::load(home));
        self.layout_history.clear();
        true
    }

    /// Undoes the editor's last change (the panel's "撤销布局" row).
    pub fn layout_undo(&mut self) -> bool {
        let Some((scene, control, [x, y, width, height, opacity])) = self.layout_history.pop()
        else {
            return false;
        };
        let context = scene_context(scene);
        if let Some(profile) = self.touchpad.as_mut()
            && let Some(button) = profile.layout_mut(context).builtins.get_mut(&control)
        {
            button.geometry.x = x;
            button.geometry.y = y;
            button.geometry.width = width;
            button.geometry.height = height;
            button.geometry.opacity = opacity;
        }
        self.save_layout_overrides();
        true
    }

    /// Writes each scene's built-in controls where the game reads them back at
    /// the next start: `touch-overrides.json`, beside `touchpad.json`. The
    /// world is `builtins` (as it always was), the menus are `scenes`.
    fn save_layout_overrides(&self) {
        let (Some(home), Some(profile)) = (&self.home, &self.touchpad) else {
            return;
        };
        let scene = |context: Context| {
            let mut builtins = serde_json::Map::new();
            for (index, button) in &profile.layout(context).builtins {
                let geometry = &button.geometry;
                builtins.insert(
                    index.to_string(),
                    serde_json::json!({
                        "x": geometry.x,
                        "y": geometry.y,
                        "width": geometry.width,
                        "height": geometry.height,
                        "opacity": geometry.opacity,
                    }),
                );
            }
            serde_json::Value::Object(builtins)
        };
        let text = serde_json::json!({
            "version": 1,
            "builtins": scene(Context::World),
            "scenes": {
                "inventory": scene(Context::Inventory),
                "pause": scene(Context::Pause),
                "chat": scene(Context::Chat),
            },
        })
        .to_string();
        if let Err(e) = std::fs::write(home.join("touch-overrides.json"), text) {
            log::warn!("the touch layout overrides were not written: {e}");
        }
    }

    pub(super) fn touchpad_builtin_trigger(&self, control: Control) -> Trigger {
        self.touchpad_builtin_options(control).trigger
    }

    fn touchpad_builtin_options(&self, control: Control) -> ButtonOptions {
        let Some(profile) = &self.touchpad else {
            return ButtonOptions::new(Trigger::Tap, false, None);
        };
        let button = profile.layout(Context::World).builtins.get(&(control as usize));
        let mut options = button
            .map(|button| button.options)
            .unwrap_or_else(|| ButtonOptions::new(builtin_default_trigger(control, profile.movement), false, None));
        if control == Control::Move && !self.settings.dpad() && self.settings.joystick_guard > 0.0 {
            options.swipe = false;
        }
        if control == Control::Sneak
            && (self.vertical_movement || self.swimming
                || (!self.dpad_sneak_cell(control)
                    && !button.is_some_and(|button| button.explicit_trigger)))
        {
            options.trigger = Trigger::Tap;
        }
        options
    }

    pub(super) fn reset_touchpad_sneak_trigger(&mut self) {
        let contacts = &mut self.touchpad_contacts;
        let sneak = ButtonId::Builtin(Control::Sneak);
        contacts.last_sneak_tap = None;
        contacts.latched.remove(&sneak);
        // A still-held momentary press can follow the player into water.
        // Consume the rest of any gesture started in a ground-only mode.
        for finger in contacts.fingers.values_mut() {
            if finger.as_ref().is_some_and(|contact| {
                contact.button == sneak && contact.options.trigger != Trigger::Tap
            }) {
                *finger = None;
            }
        }
    }

    pub(super) fn touchpad_builtin_pressed(&self, control: Control) -> bool {
        self.touchpad_contacts.pressed(ButtonId::Builtin(control))
    }

    pub(super) fn touchpad_movement_point(&self) -> Option<[f32; 2]> {
        self.touchpad_contacts.movement_point()
    }

    pub(super) fn take_touchpad_movement_pulse(&mut self) -> Option<[f32; 2]> {
        for contact in self.touchpad_contacts.fingers.values_mut().flatten() {
            if contact.button == ButtonId::Builtin(Control::Move) {
                contact.polled = true;
            }
        }
        self.touchpad_contacts.movement_pulse.take()
    }

    pub fn uses_launcher_keypad(&self) -> bool {
        self.launcher_keypad
    }

    pub fn set_touchpad_hardware_mode(&mut self, attached: bool) {
        self.touchpad_hardware_mode = attached && self.has_touchpad();
    }

    fn show_touchpad_builtin(&self, context: Context, index: usize) -> bool {
        !self.touchpad_hardware_mode
            || self.touchpad.as_ref().is_some_and(|profile| {
                profile.layout(context).builtins.get(&index)
                    .is_some_and(|button| button.show_in_keyboard_mouse_mode)
            })
    }

    pub fn show_world_touch_control(&self, control: Control) -> bool {
        self.show_touchpad_builtin(Context::World, control as usize)
    }

    pub(super) fn touchpad_pixel_placement(&self, control: Control) -> Placement {
        let aspect = self.aspect();
        if self.dpad_sneak_cell(control) {
            let movement = self.touchpad_pixel_placement(Control::Move);
            return Placement {
                size: movement.size / 3.0,
                width: movement.width / 3.0,
                ..movement
            };
        }
        let layout = self
            .touchpad
            .as_ref()
            .expect("touchpad controller")
            .layout(Context::World);
        let paired = (self.vertical_movement || self.swimming || self.mounted)
            && (self.settings.dpad() || !layout.builtins.contains_key(&(Control::Sneak as usize)));
        if paired && control == Control::Sneak {
            let mut jump = self.touchpad_pixel_placement(Control::Jump);
            jump.center[1] += 1.04 * jump.size;
            return jump;
        }
        let geometry = layout
            .builtins
            .get(&(control as usize))
            .map(|button| button.geometry)
            .unwrap_or_else(|| world_geometry(control, aspect));
        let mut placement = geometry.placement(aspect, control == Control::Move);
        placement.opacity = combined_opacity(self.touchpad_opacity(Context::World), placement.opacity);
        if paired && control == Control::Jump {
            // Fit both buttons below the edited anchor before drawing descent.
            let scale = (1.0 / (2.04 * placement.size)).min(1.0);
            placement.size *= scale;
            placement.width *= scale;
            let half = placement.size / 2.0;
            let bottom = (1.0 - placement.size * 1.54).max(half);
            placement.center[1] = placement.center[1].clamp(half, bottom);
        }
        placement
    }

    fn touchpad_opacity(&self, context: Context) -> f32 {
        self.touchpad.as_ref().map_or(1.0, |profile| profile.opacity(context))
    }

    pub fn touchpad_context(&self) -> Option<Context> {
        self.touchpad_contacts.context
    }

    pub fn reset_touchpad(&mut self, context: Option<Context>) -> Vec<Edge> {
        if self.touchpad_contacts.context.is_some_and(Context::is_world) {
            self.pending = Default::default();
            self.touchpad_sprint_used = false;
            self.touchpad_sprint_pulse = false;
            self.touchpad_sprint_pulsed = false;
            self.touchpad_paddles_pulse = [false; 2];
        }
        self.touchpad_contacts.reset(context)
    }

    /// Retain the ownership of world fingers until UIKit delivers their ends.
    pub fn clear_world_touch_for_chat(&mut self) {
        self.touchpad_contacts
            .fingers
            .extend(self.fingers.keys().map(|&id| (id, None)));
        self.clear();
    }

    pub(super) fn touchpad_keyboard_placement(&self, safe_origin: Option<[f32; 2]>) -> Placement {
        let aspect = self.aspect();
        let mut placement = self.touchpad_pixel_placement(Control::Keyboard);
        let layout = self.touchpad.as_ref().expect("touchpad controller").layout(Context::World);
        if layout.builtins.contains_key(&(Control::Keyboard as usize)) {
            return placement;
        }
        if let Some([left, top]) = safe_origin {
            placement.center[0] = (placement.center[0] + left).min(1.0 - placement.width / aspect / 2.0);
            placement.center[1] = (placement.center[1] + top).min(1.0 - placement.size / 2.0);
        } else {
            placement.center = [0.66, 0.12];
        }
        placement
    }

    pub fn touchpad_input_held(&self, input: Input) -> bool {
        self.touchpad_contacts.held(input)
    }

    pub fn touchpad_repeats(&mut self, now: Instant) -> Vec<Vec<Edge>> {
        self.touchpad_contacts.repeats(now)
    }

    pub fn touchpad_has_contacts(&self) -> bool {
        self.touchpad_contacts.fingers.values().any(Option::is_some)
    }

    pub fn touchpad_contact_was_reset(&self, id: u64) -> bool {
        matches!(self.touchpad_contacts.fingers.get(&id), Some(None))
    }

    pub fn touchpad_contact(
        &mut self,
        id: u64,
        phase: TouchPhase,
        point: [f32; 2],
        now: Instant,
    ) -> Delivery {
        self.touchpad_contact_with_keyboard(id, phase, point, now, None)
    }

    pub fn touchpad_contact_with_keyboard(
        &mut self,
        id: u64,
        phase: TouchPhase,
        point: [f32; 2],
        now: Instant,
        keyboard: Option<[f32; 4]>,
    ) -> Delivery {
        if phase != TouchPhase::Started {
            let aspect = self.aspect();
            return self.touchpad_contacts.update(id, phase, point, aspect, now);
        }
        let (Some(profile), Some(context)) = (&self.touchpad, self.touchpad_contacts.context) else {
            return Delivery::default();
        };
        let aspect = self.aspect();
        let custom = profile.layout(context).custom.iter().enumerate().rev()
            .filter(|(_, button)| {
                context != Context::WorldShortcuts
                    && (!self.touchpad_hardware_mode || button.show_in_keyboard_mouse_mode)
            })
            .find(|(_, button)| layout::contains(button.geometry.placement(aspect, false).rect(aspect), point))
            .map(|(index, button)| (ButtonId::Custom(index), button.binding.clone(), button.options));
        let builtin = || {
            if !context.is_world() {
                return None;
            }
            let control = if keyboard.is_some_and(|rect| layout::contains(rect, point)) {
                Control::Keyboard
            } else {
                self.control_at(point)?
            };
            if context == Context::WorldShortcuts && !Self::auxiliary_control(control) {
                return None;
            }
            let input = match control {
                Control::Keyboard => Input::Keyboard,
                Control::Debug => Input::Key(KeyCode::F3),
                _ => Input::Builtin(control),
            };
            let (button, input) = (ButtonId::Builtin(control), input);
            Some((button, Binding::Single(input), self.touchpad_builtin_options(control)))
        };
        let Some((button, binding, mut options)) = custom.or_else(builtin) else {
            return Delivery::default();
        };
        // Repeating F3 would immediately release the modifier. While it is
        // held, every separate F4 contact is exactly one press and release.
        if (binding == Binding::Single(Input::Key(KeyCode::F3)) && options.trigger == Trigger::Repeat)
            || (binding == Binding::Single(Input::Key(KeyCode::F4))
                && self.touchpad_contacts.held(Input::Key(KeyCode::F3)))
        {
            options.trigger = Trigger::Tap;
        }
        // Keep one steering finger for the movement group. A latched direction
        // can be released with the next press anywhere on the group.
        if button == ButtonId::Builtin(Control::Move)
            && self.touchpad_contacts.touching(button)
        {
            self.touchpad_contacts.fingers.insert(id, None);
            return Delivery { consumed: true, ..Delivery::default() };
        }
        let sneak_tap = (button == ButtonId::Builtin(Control::Sneak)
            && self.double_tap_sneak(Control::Sneak))
            .then(|| SneakTap {
                start: point,
                since: now,
                rect: self.placement(Control::Sneak).rect(aspect),
                valid: true,
            });
        self.touchpad_contacts.begin(id, Contact {
            button, binding, options, previous: point, next_repeat: now + REPEAT_DELAY,
            polled: false, latched_here: false, sneak_tap,
        })
    }

    /// The switcher keeps only its two independent world keys visible.
    /// Hit testing and drawing use the same saved rectangles.
    fn switcher_buttons(&self, keys: [KeyCode; 2]) -> Vec<([f32; 4], &str, bool)> {
        let aspect = self.aspect();
        let mut buttons = Vec::new();
        if keys.contains(&KeyCode::F3) && self.visible(Control::Debug) {
            let held = self.touchpad_builtin_pressed(Control::Debug)
                || self.fingers.values().any(|(role, _)| matches!(role, super::Role::Debug));
            buttons.push((self.placement(Control::Debug).rect(aspect), "F3", held));
        }
        if let Some(profile) = &self.touchpad {
            for (index, button) in profile.layout(Context::World).custom.iter().enumerate() {
                if let Binding::Single(Input::Key(key)) = &button.binding
                    && keys.contains(key)
                    && (!self.touchpad_hardware_mode || button.show_in_keyboard_mouse_mode)
                {
                    let rect = button.geometry.placement(aspect, false).rect(aspect);
                    buttons.push((rect, button.label.as_str(), self.touchpad_contacts.pressed(ButtonId::Custom(index))));
                }
            }
        } else {
            for (index, button) in self.settings.extra_buttons.iter().enumerate() {
                if button.keys.is_empty() && let Some(Input::Key(key)) = launcher_input(&button.label)
                    && keys.contains(&key)
                {
                    let label = button.label_text.as_deref().unwrap_or(&button.label);
                    buttons.push((self.extra_placement(index).rect(aspect), label, self.extra_held(&button.label)));
                }
            }
        }
        buttons
    }

    pub fn switcher_key_at(&self, keys: [KeyCode; 2], point: [f32; 2]) -> bool {
        self.switcher_buttons(keys).iter().any(|(rect, _, _)| layout::contains(*rect, point))
    }

    pub fn draw_switcher_keys(&self, batch: &mut HudBatch, atlas: &HudAtlas, keys: [KeyCode; 2]) {
        for ([x, y, w, h], label, pressed) in self.switcher_buttons(keys) {
            let bounds = [x * batch.width, y * batch.height, w * batch.width, h * batch.height];
            self.draw_keypad_button(batch, atlas, bounds, label, pressed);
        }
    }

    /// One of the launcher keypad's own buttons, in its theme (the three
    /// `buttonStyle` skins). The menu pointer's L/R pair uses this so a keypad
    /// player sees the pair in the skin they picked.
    pub fn draw_keypad_button(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        bounds: [f32; 4],
        label: &str,
        pressed: bool,
    ) {
        // NCLR's 7-argument styled button path; in the merged tree the pack-sprite
        // `button` is 6 arguments and the configured-shape one is `styled_button`.
        super::draw::styled_button(
            batch,
            atlas,
            bounds,
            label,
            pressed,
            rgba(255, 255, 255, 255),
            self.settings.button_style,
        );
    }

    pub fn draw_touchpad(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        context: Context,
        aspect: f32,
    ) {
        self.draw_touchpad_inner(batch, atlas, context, aspect, false);
    }

    // Walk the resting world layout topmost first, without starting a live
    // contact (which would also trigger holds, swipes, toggles or macros).
    pub(crate) fn preview_inputs(
        &self,
        point: [f32; 2],
        keys: &crate::keybinds::KeyBinds,
    ) -> Option<Vec<Input>> {
        let aspect = self.aspect();
        if let Some(profile) = &self.touchpad {
            for button in profile.layout(Context::World).custom.iter().rev() {
                let p = button.geometry.placement(aspect, false);
                if layout::contains(p.rect(aspect), point) {
                    return Some(button.binding.inputs().to_vec());
                }
            }
        }
        for (i, button) in self.settings.custom_buttons.iter().enumerate().rev() {
            let p = self.custom_placement(i);
            if p.opacity > 0.0 && layout::contains(p.rect(aspect), point) {
                let token = button.key.strip_prefix("action:")
                    .map_or(button.key.as_str(), |action| keys.get(action));
                let input = crate::keybinds::key_code(token).map(Input::Key)
                    .or_else(|| crate::keybinds::mouse_button(token).map(Input::Mouse));
                return Some(input.into_iter().collect());
            }
        }
        for i in (0..self.settings.extra_buttons.len()).rev() {
            let p = self.extra_placement(i);
            if self.settings.experimental_pixel_touch && p.center[1] < 0.3 {
                continue;
            }
            if layout::contains(p.rect(aspect), point) {
                return Some(self.extra_keys(i).iter().filter_map(|k| launcher_input(k)).collect());
            }
        }
        for c in Control::ALL.into_iter().rev() {
            if c == Control::Keyboard || !self.settings.visible(c) {
                continue;
            }
            let rect = self.placement(c).rect(aspect);
            if !layout::contains(rect, point) {
                continue;
            }
            use KeyCode as K;
            let key = match c {
                Control::Move => {
                    let [x, y, w, h] = rect;
                    let dx = (point[0] - x) / w - 0.5;
                    let dy = (point[1] - y) / h - 0.5;
                    if self.settings.dpad() && dx.abs() > 1.0 / 6.0 && dy.abs() > 1.0 / 6.0 {
                        continue; // diagonals are hidden at rest
                    }
                    if dx.abs().max(dy.abs()) < 1.0 / 6.0 {
                        if !self.settings.dpad() { return Some(vec![]); }
                        K::ShiftLeft
                    } else if dx.abs() > dy.abs() {
                        if dx < 0.0 { K::KeyA } else { K::KeyD }
                    } else if dy < 0.0 { K::KeyW } else { K::KeyS }
                }
                Control::Jump => K::Space,
                Control::Sprint => K::ControlLeft,
                Control::Sneak => K::ShiftLeft,
                Control::Chat => K::KeyT,
                Control::Inventory => K::KeyE,
                Control::Debug => K::F3,
                Control::Perspective => K::F5,
                Control::Offhand => K::KeyF,
                Control::Settings => K::F1,
                Control::Pause => K::Escape,
                Control::Attack => return Some(vec![Input::Mouse(MouseButton::Left)]),
                Control::Use | Control::Shield => return Some(vec![Input::Mouse(MouseButton::Right)]),
                Control::Keyboard => unreachable!(),
            };
            return Some(vec![Input::Key(key)]);
        }
        None
    }

    /// Draw every configured world button at rest, including buttons normally
    /// hidden while a hardware keyboard is attached. Used only by the editor preview.
    pub fn draw_touchpad_preview(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        context: Context,
        aspect: f32,
    ) {
        self.draw_touchpad_inner(batch, atlas, context, aspect, true);
    }

    fn draw_touchpad_inner(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        context: Context,
        aspect: f32,
        preview: bool,
    ) {
        let Some(profile) = &self.touchpad else {
            return;
        };
        let (width, height) = (batch.width, batch.height);
        let bounds = |[x, y, w, h]: [f32; 4]| [x * width, y * height, w * width, h * height];
        let pressed = |index| {
            !preview
                && self.touchpad_contacts.context == Some(context)
                && self.touchpad_contacts.pressed(ButtonId::Custom(index))
        };
        for (index, button) in profile
            .layout(context)
            .custom
            .iter()
            .enumerate()
            .filter(|(_, button)| {
                preview || !self.touchpad_hardware_mode || button.show_in_keyboard_mouse_mode
            })
        {
            let placement = button.geometry.placement(aspect, false);
            let opacity = combined_opacity(profile.opacity(context), placement.opacity);
            let bounds = bounds(placement.rect(aspect));
            let color = if pressed(index) {
                rgba(210, 210, 210, (opacity * 255.0).round() as u8)
            } else {
                rgba(255, 255, 255, (opacity * 255.0).round() as u8)
            };
            let builtin_art = if context == Context::Chat {
                button.background.as_deref().and_then(chat_button_art)
            } else if context != Context::World
                && button.binding == Binding::Single(Input::Key(KeyCode::Escape))
                && button.background.is_none()
                && button.label.is_empty()
            {
                Some([MENU_ESCAPE, MENU_ESCAPE_PRESSED])
            } else {
                None
            };
            if let Some(art) = builtin_art {
                let art = art[usize::from(pressed(index))];
                if let Some(&sprite) = atlas.sprites.get(art) {
                    let [x, y, w, h] = bounds;
                    batch.rect_uv(x, y, w, h, sprite, rgba(255, 255, 255,
                        (opacity.clamp(0.0, 1.0) * 255.0).round() as u8));
                } else {
                    super::bedrock::sprite(batch, atlas, "bedrock/native_so/menu",
                                           bounds, opacity);
                }
                continue;
            }
            let uploaded = button
                .background
                .as_ref()
                .and_then(|file| atlas.sprites.get(&format!("{UPLOAD_PREFIX}{file}")));
            let [x, y, w, h] = bounds;
            if let Some(&sprite) = uploaded {
                batch.rect_uv(x, y, w, h, sprite, color);
            } else if let Some(&sprite) = atlas.sprites.get(DEFAULT_ART) {
                nine_slice(batch, sprite, bounds, color);
            } else {
                super::bedrock::panel(batch, atlas, bounds, pressed(index), opacity);
            }
            button_label(batch, atlas, bounds, &button.label, opacity);
        }
    }
}

fn button_label(batch: &mut HudBatch, atlas: &HudAtlas, [x, y, w, h]: [f32; 4], label: &str, opacity: f32) {
    if label.is_empty() {
        return;
    }
    let width = HudBatch::text_width(atlas, label);
    let start = batch.vertices.len();
    batch.text(
        atlas,
        label,
        x + (w - width) / 2.0,
        y + (h - 8.0) / 2.0,
        rgba(255, 255, 255, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8),
        true,
    );
    let scale = ((w - 4.0).max(1.0) / width.max(1.0))
        .min((h - 4.0).max(1.0) / 8.0)
        .min(1.0);
    batch.scale_since(start, x + w / 2.0, y + h / 2.0, scale, scale);
}

fn nine_slice(batch: &mut HudBatch, sprite: Rect, [x, y, w, h]: [f32; 4], color: u32) {
    let cap = 3.0_f32.min(w / 2.0).min(h / 2.0);
    let dx = [x, x + cap, x + w - cap, x + w];
    let dy = [y, y + cap, y + h - cap, y + h];
    let cuts = [0.0, 3.0 / 18.0, 15.0 / 18.0, 1.0];
    let u = cuts.map(|p| sprite.u0 + p * (sprite.u1 - sprite.u0));
    let v = cuts.map(|p| sprite.v0 + p * (sprite.v1 - sprite.v0));
    for col in 0..3 {
        for row in 0..3 {
            batch.rect_uv(
                dx[col],
                dy[row],
                dx[col + 1] - dx[col],
                dy[row + 1] - dy[row],
                Rect {
                    u0: u[col],
                    u1: u[col + 1],
                    v0: v[row],
                    v1: v[row + 1],
                    ..sprite
                },
                color,
            );
        }
    }
}

pub(crate) fn atlas_images() -> Vec<(String, u32, u32, Vec<u8>)> {
    let touchpad = std::env::var(CONTROLLER_ENV).as_deref() == Ok("touchpad");
    let mut images = Vec::new();
    match crate::hud::decode_bytes(include_bytes!("assets/custom_button.png")) {
        Ok((18, 18, bytes)) => images.push((DEFAULT_ART.to_owned(), 18, 18, bytes)),
        _ => log::warn!("The factory touchpad background must be an 18x18 PNG"),
    }
    for (name, png) in MENU_ESCAPE_ART {
        match crate::hud::decode_bytes(png) {
            Ok((15, 15, bytes)) => images.push(((*name).to_owned(), 15, 15, bytes)),
            _ => log::warn!("The official menu Esc must be a 15x15 PNG"),
        }
    }
    let Some(home) = std::env::var_os("HORIZON_HOME").map(std::path::PathBuf::from) else {
        return images;
    };
    let dir = home.join("touchpad-backgrounds");
    let mut seen = HashSet::new();
    let mut budget = PNG_TEXEL_BUDGET;
    let profile = Profile::load(&home);
    // The keypad's own buttons keep their images beside the touchpad's, and are
    // named by `art` in keymap.json.
    if !touchpad
        && let Ok(bytes) = std::fs::read(home.join("keymap.json"))
        && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(art) = json.get("art").and_then(|v| v.as_object())
    {
        for file in art.values().filter_map(|v| v.as_str()) {
            if !seen.insert(file.to_owned()) {
                continue;
            }
            if let Some((w, h, rgba)) = uploaded_png(&dir.join(file), budget) {
                budget -= w * h;
                images.push((uploaded_art_name(file), w, h, rgba));
            }
        }
    }
    for button in profile.layouts.iter().flat_map(|layout| &layout.custom) {
        if let Some(file) = button.background.as_ref().filter(|file| seen.insert((*file).clone()))
            && let Some((w, h, rgba)) = uploaded_png(&dir.join(file), budget)
        {
            budget -= w * h;
            images.push((format!("{UPLOAD_PREFIX}{file}"), w, h, rgba));
        }
    }
    images
}

/// The atlas name for one of the launcher's uploaded button images (the same
/// folder the touchpad's art uses: `touchpad-backgrounds/`).
pub(crate) fn uploaded_art_name(file: &str) -> String {
    format!("{UPLOAD_PREFIX}{file}")
}

pub(crate) fn uploaded_sprite(name: &str) -> bool {
    name.starts_with(UPLOAD_PREFIX)
}

pub(crate) fn uploaded_png(path: &Path, budget: u32) -> Option<(u32, u32, Vec<u8>)> {
    // Bound compressed input and validate dimensions before RGBA allocation.
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(20 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&bytes));
    let header = decoder.read_header_info().ok()?;
    let (w, h) = (header.width, header.height);
    if w == 0 || h == 0 || w > MAX_PNG_SIDE || h > MAX_PNG_SIDE || w * h > budget {
        return None;
    }
    crate::hud::decode_bytes(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOVE_ID: &str = "custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb13";

    #[test]
    fn joystick_guard_follows_dynamic_anchor_until_release() {
        let mut t = TouchControls::default();
        t.settings.dynamic_joystick = true;
        t.settings.joystick_guard = 1.5;
        let anchor = [0.12, 0.6];
        assert!(!t.guarded_joystick(anchor));
        t.update(1, anchor, true, false);
        assert!(t.guarded_joystick(anchor));
        assert_eq!(t.update(1, [0.6, 0.2], false, false), [0.0; 2]);
        assert!(t.guarded_joystick(anchor));
        t.update(1, [0.6, 0.2], false, true);
        assert!(!t.guarded_joystick(anchor));
    }

    #[test]
    fn joystick_guard_moves_scales_and_preserves_nearby_buttons() {
        let mut t = TouchControls::default();
        t.viewport(2048, 1536);
        t.settings.joystick_guard = 2.0;
        let old = t.placement(Control::Move).center;
        let row = t.settings.mode.index();
        let stick = &mut t.settings.layouts[row][Control::Move as usize];
        stick.center = [0.55, 0.5];
        stick.size = 0.12;
        stick.width = 0.12;
        let jump = [0.55, 0.32];
        t.settings.layouts[row][Control::Jump as usize].center = jump;
        assert!(!t.guarded_joystick(old));
        assert!(!t.guarded_joystick(jump));
        t.settings.button_scale = 1.8;
        assert!(t.guarded_joystick(jump));
        assert_eq!(t.control_at(jump), Some(Control::Jump));
        t.settings.mode = layout::Mode::Dpad;
        assert!(!t.guarded_joystick(t.placement(Control::Move).center));
    }

    #[test]
    fn joystick_guard_tracks_both_layouts_and_owns_only_new_empty_contacts() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("keymap.json"), br#"{
            "touchMode":"crosshair","joystickSafeZone":true,
            "layout":{"move":{"x":0.35,"y":0.5,"size":0.2}}
        }"#).unwrap();
        std::fs::write(home.path().join("touchpad.json"), br#"{
            "version":1,"movement":"joystick","layouts":{"world":[
                {"id":"move","x":0.65,"y":0.5,"width":0.2,"height":0.2,
                 "joystickSafeZone":true,"joystickSafeScale":2.0,"swipe":true}
            ]}
        }"#).unwrap();
        for (mode, scale) in [("keypad", 1.5), ("touchpad", 2.0)] {
            let mut t = TouchControls::load_ios_controller(Some(home.path()), Some(mode));
            t.viewport(2048, 1536);
            assert_eq!(t.settings.joystick_guard, scale);
            let p = t.placement(Control::Move);
            let edge = [p.center[0], p.center[1] - p.size * 0.62];
            assert!(t.guarded_joystick(edge));
            assert!(!t.guarded_joystick([0.05, 0.05]));
            t.update(1, edge, true, false);
            assert_eq!(t.update(1, [0.5, 0.1], false, false), [0.0; 2]);
            assert!(matches!(t.fingers[&1].0, super::super::Role::Ignore));
            let outside = [0.50, 0.28];
            assert!(!t.guarded_joystick(outside), "{mode} {p:?}");
            assert_eq!(t.control_at(outside), None, "{mode}");
            t.update(2, outside, true, false);
            assert_ne!(t.update(2, edge, false, false), [0.0; 2]);
            t.update(1, edge, false, true);
            assert!(!t.owns_pointer(1));
            if mode == "touchpad" {
                assert!(!t.touchpad_builtin_options(Control::Move).swipe);
                t.reset_touchpad(Some(Context::World));
                let now = Instant::now();
                assert!(t.touchpad_contact(3, TouchPhase::Started, p.center, now).consumed);
                let moved = t.touchpad_contact(3, TouchPhase::Moved, [0.3, 0.3], now);
                assert!(moved.consumed);
                assert_eq!(moved.swipe, [0.0; 2]);
            }
            t.settings.joystick_guard = 0.0;
            assert!(!t.guarded_joystick(edge));
        }
    }

    #[test]
    fn controllers_keep_their_files_and_movement_independent() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join("keymap.json"),
            br#"{
            "experimentalPixelTouch": true, "touchMode": "dpad",
            "layout": {"move": {"x": 0.28, "y": 0.8, "size": 0.32}}
        }"#,
        )
        .unwrap();
        std::fs::write(
            home.path().join("touchpad.json"),
            br#"{
            "version": 1, "movement": "dpad", "interaction": "touch",
            "layouts": {"world": [{"id":"move","x":0.25,"y":0.5,"width":0.36,"height":0.2}]}
        }"#,
        )
        .unwrap();
        let mut touchpad = TouchControls::load_ios_controller(Some(home.path()), Some("touchpad"));
        touchpad.viewport(844, 390);
        assert!(touchpad.has_touchpad());
        let pad = touchpad.placement(Control::Move);
        let center = touchpad.placement(Control::Sneak);
        assert_eq!(pad.center, [0.25, 0.5]);
        assert_eq!(pad.width, pad.size);
        assert_eq!(center.center, pad.center);
        assert_eq!(center.size, pad.size / 3.0);
        assert!(!touchpad.visible(Control::Attack));
        assert!(!touchpad.visible(Control::Use));
        assert!(!touchpad.visible(Control::Sprint));

        // A file saved before the slider existed keeps the stock turn.
        assert_eq!(touchpad.settings.sensitivity, 1.0);
        for (saved, expected) in [("0.2", 0.5), ("1.35", 1.35), ("2.7", 2.7), ("10.0", 10.0), ("12.0", 10.0)] {
            let profile = Profile::parse(
                format!(r#"{{"version":1,"sensitivity":{saved},"layouts":{{}}}}"#).as_bytes(),
            )
            .unwrap();
            assert_eq!(profile.sensitivity(), expected);
        }
        let missing = Profile::parse(br#"{"version":1,"layouts":{}}"#).unwrap();
        assert_eq!(missing.sensitivity(), 1.0);

        let keypad = TouchControls::load_ios_controller(Some(home.path()), Some("keypad"));
        assert!(!keypad.has_touchpad());
        assert!(keypad.uses_launcher_keypad());
        assert!(!keypad.settings.experimental_pixel_touch);
        assert_eq!(keypad.settings.placement(Control::Move).center, [0.28, 0.8]);
    }

    #[test]
    fn hardware_mode_filters_world_controls_and_restores_them_after_disconnect() {
        let profile = Profile::parse(br#"{
            "version": 1, "layouts": {"world": [
                {"id":"jump","x":0.85,"y":0.75,"width":0.1,"height":0.1,
                 "showInKeyboardMouseMode":true}
            ]}
        }"#);
        let mut controls = TouchControls::load_ios_controller(None, Some("touchpad"));
        controls.touchpad = profile;
        controls.viewport(844, 390);
        let jump = controls.placement(Control::Jump).center;
        let pause = controls.placement(Control::Pause).center;
        assert_eq!(controls.control_at(pause), Some(Control::Pause));

        controls.set_touchpad_hardware_mode(true);
        assert_eq!(controls.control_at(jump), Some(Control::Jump));
        assert_eq!(controls.control_at(pause), None);
        assert!(!controls.show_world_touch_control(Control::Keyboard));
        assert!(!controls.visible(Control::Sneak));

        controls.set_touchpad_hardware_mode(false);
        assert_eq!(controls.control_at(pause), Some(Control::Pause));
        assert!(controls.show_world_touch_control(Control::Keyboard));
    }

    #[test]
    fn hardware_mode_respects_each_menu_button_and_ignores_hidden_overlaps() {
        let profile = Profile::parse(br#"{
            "version": 1, "buttonModesVersion": 1, "layouts": {
                "inventory": [
                    {"id":"custom-e26d46ca-3a84-4461-b911-84aea929d79d",
                     "x":0.1,"y":0.1,"width":0.1,"height":0.1,
                     "key":"Esc","trigger":"tap","showInKeyboardMouseMode":true},
                    {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb13",
                     "x":0.5,"y":0.5,"width":0.15,"height":0.1,
                     "key":"Space","showInKeyboardMouseMode":true},
                    {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb14",
                     "x":0.5,"y":0.5,"width":0.15,"height":0.1,"key":"Enter"}
                ]
            }
        }"#);
        let mut controls = TouchControls {
            touchpad: profile,
            ..TouchControls::default()
        };
        controls.viewport(844, 390);
        controls.set_touchpad_hardware_mode(true);
        controls.reset_touchpad(Some(Context::Inventory));
        let now = Instant::now();
        let started = controls.touchpad_contact(1, TouchPhase::Started, [0.5, 0.5], now);
        assert_eq!(started.edges, [Edge::Press(Input::Key(KeyCode::Space))]);
        controls.touchpad_contact(1, TouchPhase::Ended, [0.5, 0.5], now);
        assert!(controls.touchpad_contact(2, TouchPhase::Started, [0.1, 0.1], now).consumed);
        let ended = controls.touchpad_contact(2, TouchPhase::Ended, [0.1, 0.1], now);
        assert_eq!(ended.edges, [Edge::Release(Input::Key(KeyCode::Escape))]);
        assert!(!controls.touchpad_contact(3, TouchPhase::Started, [0.18, 0.066], now).consumed);
        controls.reset_touchpad(Some(Context::Pause));
        assert!(!controls.touchpad_contact(4, TouchPhase::Started, [0.057, 0.066], now).consumed);
    }

    #[test]
    fn chat_defaults_upgrade_legacy_profiles_and_preserve_explicit_empty_layouts() {
        let legacy = Profile::parse(br#"{"version":1,"opacity":0.4}"#).unwrap();
        let saved = Profile::parse(br#"{
            "version":1, "opacity":0.4, "opacities":{"chat":0.65}, "layouts":{"chat":[]}
        }"#).unwrap();
        for context in [Context::World, Context::Inventory, Context::Pause] {
            assert_eq!(legacy.opacity(context), 0.4);
            assert_eq!(saved.opacity(context), 0.4);
        }
        assert_eq!(legacy.opacity(Context::Chat), 1.0);
        assert_eq!(saved.opacity(Context::Chat), 0.65);
        assert!(saved.layout(Context::Chat).custom.is_empty());

        let mut controls = TouchControls::load_ios_controller(None, Some("touchpad"));
        controls.touchpad = Some(legacy);
        controls.viewport(844, 390);
        controls.reset_touchpad(Some(Context::Chat));
        let now = Instant::now();
        for (id, x, input) in [(1, 0.74, Input::Keyboard), (2, 0.87, Input::Key(KeyCode::Escape))] {
            let start = controls.touchpad_contact(id, TouchPhase::Started, [x, 0.15], now);
            assert!(start.consumed);
            assert_eq!(start.edges, [Edge::Press(input)]);
            let end = controls.touchpad_contact(id, TouchPhase::Ended, [x, 0.15], now);
            if input == Input::Keyboard {
                assert!(end.edges.is_empty());
            } else {
                assert_eq!(end.edges, [Edge::Release(input)]);
            }
        }
        controls.set_touchpad_hardware_mode(true);
        assert!(!controls.touchpad_contact(3, TouchPhase::Started, [0.74, 0.15], now).consumed);
    }

    #[test]
    fn chat_transition_releases_old_controls_and_consumes_their_lifts() {
        let mut controls = with_buttons("hold", false, "world");
        controls.reset_touchpad(Some(Context::World));
        let now = Instant::now();
        let input = Input::Mouse(MouseButton::Right);
        assert_eq!(
            controls.touchpad_contact(1, TouchPhase::Started, [0.5, 0.5], now).edges,
            [Edge::Press(input)]
        );
        controls.ignore(2); // A finger already owned by the world HUD.
        assert_eq!(controls.reset_touchpad(Some(Context::Chat)), [Edge::Release(input)]);
        controls.clear_world_touch_for_chat();
        assert!(!controls.touchpad_input_held(input));
        for id in [1, 2] {
            let end = controls.touchpad_contact(id, TouchPhase::Ended, [0.74, 0.15], now);
            assert!(end.consumed && end.edges.is_empty());
        }
    }

    #[test]
    fn world_keyboard_uses_safe_origin_and_keeps_saved_placement() {
        let mut controls = TouchControls::load_ios_controller(None, Some("touchpad"));
        for (width, height, safe) in [(844, 390, [47.0, 0.0]), (390, 844, [0.0, 47.0])] {
            controls.viewport(width, height);
            let (w, h) = (width as f32, height as f32);
            let [x, y, size, _] = controls.keyboard_rect(w, h, Some([safe[0] / w, safe[1] / h]));
            assert!((x - safe[0] - 390.0 * 0.018).abs() < 0.001);
            assert!((y - safe[1] - 390.0 * 0.018).abs() < 0.001);
            assert!((size - 390.0 * 0.075).abs() < 0.001);
        }

        controls.touchpad = Profile::parse(br#"{
            "version":1, "layouts":{"world":[
                {"id":"keyboard","x":0.66,"y":0.12,"width":0.075,"height":0.075}
            ]}
        }"#);
        assert_eq!(
            controls.keyboard_rect(390.0, 844.0, Some([0.08, 0.12])),
            controls.keyboard_rect(390.0, 844.0, None)
        );
    }

    #[test]
    fn shift_stays_live_for_pointer_click_until_the_last_release() {
        let mut contacts = Contacts::default();
        let key = KeyCode::ShiftLeft;
        let shift = Input::Key(key);
        let single = Binding::Single(shift);
        let mouse = Input::Mouse(MouseButton::Left);
        let chord = Binding::Combo(Arc::from([shift, mouse]));
        let button = ButtonId::Builtin(Control::Move);
        assert_eq!(contacts.press(&single, true), [Edge::Modifier(key, true), Edge::Press(shift)]);
        contacts.latched.insert(button, (single.clone(), [0.0; 2]));
        assert_eq!(contacts.press(&chord, true), [Edge::ComboPress(mouse)]);
        assert_eq!(contacts.release_holds(&[chord.clone()]), [Edge::Release(mouse)]);
        contacts.latched.insert(button, (chord.clone(), [0.0; 2]));
        assert!(contacts.release_holds(&[single.clone()]).is_empty());
        contacts.latched.clear();
        assert_eq!(contacts.release_holds(&[single, chord]), [
            Edge::Release(mouse), Edge::Release(shift), Edge::Modifier(key, false),
        ]);
    }

    #[test]
    fn standalone_modifiers_pair_down_and_up_even_for_repeat() {
        let contacts = Contacts::default();
        for key in [
            KeyCode::ShiftLeft, KeyCode::ShiftRight, KeyCode::ControlLeft, KeyCode::ControlRight,
            KeyCode::AltLeft, KeyCode::AltRight, KeyCode::SuperLeft, KeyCode::SuperRight,
        ] {
            let input = Input::Key(key);
            let binding = Binding::Single(input);
            assert_eq!(contacts.press(&binding, true), [Edge::Modifier(key, true), Edge::Press(input)]);
            assert_eq!(contacts.press(&binding, false), [
                Edge::Modifier(key, true), Edge::Click(input), Edge::Modifier(key, false),
            ]);
            assert_eq!(contacts.release_holds(&[binding]), [Edge::Release(input), Edge::Modifier(key, false)]);
        }
    }

    #[test]
    fn separate_switcher_keys_stay_down_until_their_own_finger_lifts() {
        let mut c = TouchControls {
            touchpad: Profile::parse(br#"{
                "version":1,"buttonModesVersion":1,"layouts":{"world":[
                    {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb13","key":"F3","trigger":"repeat","x":0.3,"y":0.5,"width":0.1,"height":0.1},
                    {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb14","key":"F4","trigger":"repeat","x":0.7,"y":0.5,"width":0.1,"height":0.1}
                ]}
            }"#),
            ..TouchControls::default()
        };
        c.viewport(844, 390);
        c.reset_touchpad(Some(Context::World));
        let now = Instant::now();
        let modifier = Input::Key(KeyCode::F3);
        let cycle = Input::Key(KeyCode::F4);
        let keys = [KeyCode::F3, KeyCode::F4];
        assert!(c.switcher_key_at(keys, [0.7, 0.5]));
        assert!(!c.switcher_key_at(keys, [0.5, 0.5]));
        assert_eq!(c.touchpad_contact(1, TouchPhase::Started, [0.3, 0.5], now).edges, [Edge::Press(modifier)]);
        for _ in 0..5 {
            assert_eq!(c.touchpad_contact(2, TouchPhase::Started, [0.7, 0.5], now).edges, [Edge::Press(cycle)]);
            assert!(c.touchpad_repeats(now + Duration::from_secs(1)).is_empty());
            assert_eq!(c.touchpad_contact(2, TouchPhase::Ended, [0.7, 0.5], now).edges, [Edge::Release(cycle)]);
            assert!(c.touchpad_input_held(modifier));
        }
        assert_eq!(c.touchpad_contact(1, TouchPhase::Ended, [0.3, 0.5], now).edges, [Edge::Release(modifier)]);
    }

    fn with_buttons(trigger: &str, swipe: bool, scene: &str) -> TouchControls {
        let file = format!(
            r#"{{
            "version": 1, "buttonModesVersion": 1, "layouts": {{"{scene}": [{{
                "id":"{MOVE_ID}","x":0.5,"y":0.5,"width":0.2,"height":0.1,
                "key":"MouseRight","label":"Use","trigger":"{trigger}","swipe":{swipe},"repeatRate":5
            }}]}}
        }}"#
        );
        TouchControls {
            touchpad: Profile::parse(file.as_bytes()),
            ..TouchControls::default()
        }
    }

    #[test]
    fn momentary_swipe_and_scene_change_release_exactly_once() {
        let mut controls = with_buttons("tap", true, "world");
        controls.reset_touchpad(Some(Context::World));
        let now = Instant::now();
        let click = Input::Mouse(MouseButton::Right);
        let first = controls.touchpad_contact(1, TouchPhase::Started, [0.5, 0.5], now);
        assert_eq!(first.edges, [Edge::Press(click)]);
        let second = controls.touchpad_contact(2, TouchPhase::Started, [0.5, 0.5], now);
        assert!(second.consumed && second.edges.is_empty());
        let moved = controls.touchpad_contact(1, TouchPhase::Moved, [0.625, 0.5], now);
        assert_eq!(moved.swipe, [0.125, 0.0]);
        assert_eq!(controls.reset_touchpad(Some(Context::Inventory)), [Edge::Release(click)]);
        for id in [1, 2] {
            let lifted = controls.touchpad_contact(id, TouchPhase::Ended, [0.5, 0.5], now);
            assert!(lifted.consumed && lifted.edges.is_empty());
        }
    }

    #[test]
    fn hold_toggles_on_successive_presses_and_releases_on_scene_change() {
        let now = Instant::now();
        let mouse = Input::Mouse(MouseButton::Right);
        let at = [0.5, 0.5];
        let mut controls = with_buttons("hold", true, "world");
        controls.reset_touchpad(Some(Context::World));
        assert_eq!(controls.touchpad_contact(1, TouchPhase::Started, at, now).edges, [Edge::Press(mouse)]);
        assert!(controls.touchpad_contact(1, TouchPhase::Ended, at, now).edges.is_empty());
        assert!(controls.touchpad_input_held(mouse));
        assert_eq!(controls.touchpad_contact(2, TouchPhase::Started, at, now).edges, [Edge::Release(mouse)]);
        assert!(controls.touchpad_contact(2, TouchPhase::Ended, at, now).edges.is_empty());
        assert!(!controls.touchpad_input_held(mouse));
        controls.touchpad_contact(3, TouchPhase::Started, at, now);
        controls.touchpad_contact(3, TouchPhase::Ended, at, now);
        assert_eq!(controls.reset_touchpad(Some(Context::Inventory)), [Edge::Release(mouse)]);
    }

    #[test]
    fn button_modes_migrate_only_old_selections() {
        for (version, tap) in [(0, Trigger::Hold), (1, Trigger::Tap)] {
            let file = serde_json::json!({
                "version": 1, "buttonModesVersion": version, "layouts": {
                    "world": [{
                        "id":"jump","x":0.75,"y":0.5,"width":0.2,"height":0.1,"trigger":"tap"
                    }, {
                        "id":MOVE_ID,"key":"Space","x":0.5,"y":0.5,"width":0.2,"height":0.1,"trigger":"hold"
                    }],
                    "pause": [{
                        "id":"escape","x":0.95,"y":0.1,"width":0.1,"height":0.1,"trigger":"repeat","repeatRate":5
                    }]
                }
            });
            let profile = Profile::parse(&serde_json::to_vec(&file).unwrap()).unwrap();
            let world = profile.layout(Context::World);
            assert_eq!(world.builtins[&(Control::Jump as usize)].options.trigger, tap);
            assert_eq!(world.custom[0].options.trigger, Trigger::Hold);
            let escape = &profile.layout(Context::Pause).custom[0].options;
            assert_eq!(escape.trigger, Trigger::Repeat);
            assert_eq!(escape.repeat_interval, Duration::from_millis(200));
        }
    }

    #[test]
    fn repeat_uses_saved_rate_and_stops_on_release() {
        let now = Instant::now();
        let mouse = Input::Mouse(MouseButton::Right);
        let at = [0.5, 0.5];
        let mut repeat = with_buttons("repeat", true, "pause");
        assert!(!repeat.touchpad_contact(1, TouchPhase::Started, at, now).consumed);
        repeat.reset_touchpad(Some(Context::Pause));
        assert_eq!(repeat.touchpad_contact(1, TouchPhase::Started, at, now).edges, [Edge::Click(mouse)]);
        assert!(!repeat.touchpad_input_held(mouse));
        let moved = repeat.touchpad_contact(1, TouchPhase::Moved, [0.625, 0.5], now);
        assert_eq!(moved.swipe, [0.125, 0.0]);
        assert!(repeat.touchpad_repeats(now + Duration::from_millis(349)).is_empty());
        assert_eq!(repeat.touchpad_repeats(now + Duration::from_millis(350)), [vec![Edge::Click(mouse)]]);
        assert!(repeat.touchpad_repeats(now + Duration::from_millis(549)).is_empty());
        assert_eq!(repeat.touchpad_repeats(now + Duration::from_millis(550)), [vec![Edge::Click(mouse)]]);
        repeat.touchpad_contact(1, TouchPhase::Ended, at, now);
        assert!(repeat.touchpad_repeats(now + Duration::from_secs(1)).is_empty());
    }

    #[test]
    fn opacity_defaults_to_opaque_and_multiplies_per_page_and_control() {
        let legacy = Profile::parse(
            br#"{
                "version": 1,
                "layouts": {"world": [
                    {"id":"jump","x":0.85,"y":0.75,"width":0.1,"height":0.1}
                ]}
            }"#,
        )
        .unwrap();
        assert_eq!(legacy.opacity(Context::World), 1.0);
        assert_eq!(legacy.opacity(Context::Inventory), 1.0);
        assert_eq!(legacy.opacity(Context::Pause), 1.0);
        assert_eq!(legacy.layout(Context::World).builtins[&(Control::Jump as usize)].geometry.opacity, 1.0);

        let faded = Profile::parse(
            br#"{
                "version": 1, "opacity": 0.5,
                "layouts": {"world": [
                    {"id":"jump","x":0.85,"y":0.75,"width":0.1,"height":0.1,
                     "opacity":0.4}
                ]}
            }"#,
        )
        .unwrap();
        assert_eq!(faded.opacity(Context::World), 0.5);
        assert_eq!(faded.opacity(Context::Inventory), 0.5);
        assert_eq!(faded.opacity(Context::Pause), 0.5);
        assert_eq!(faded.layout(Context::World).builtins[&(Control::Jump as usize)].geometry.opacity, 0.4);
        assert_eq!(combined_opacity(faded.opacity(Context::World), 0.4), 0.2);
        assert_eq!(combined_opacity(0.0, 1.0), 0.15);

        let mut controls = TouchControls {
            touchpad: Some(faded),
            ..TouchControls::default()
        };
        // A full-opacity menu must not redraw the world at full opacity.
        let scene_file = serde_json::json!({
            "version": 1,
            "opacities": {"world": 0.3, "inventory": 1.0, "pause": 1.0},
            "layouts": {
                "world": [{"id":"jump","x":0.85,"y":0.75,"width":0.16,"height":0.16}],
                "inventory": [{"id":"escape","x":0.9,"y":0.07,"width":0.08,"height":0.08}]
            }
        });
        let mut scene_controls = TouchControls {
            touchpad: Profile::parse(&serde_json::to_vec(&scene_file).unwrap()),
            ..TouchControls::default()
        };
        scene_controls.viewport(844, 390);
        scene_controls.settings.experimental_pixel_touch = true;
        let scene_atlas = HudAtlas::build(&horizon_assets::resource_source::ResourceSource::directory(
            std::path::PathBuf::from("/nonexistent/horizon-touch-opacity"),
        ))
        .unwrap();
        let mut scene_batch = HudBatch::new([844, 390], crate::hud::GuiScale {
            requested: 0, unicode: false,
        });
        scene_controls.draw_touchpad(&mut scene_batch, &scene_atlas, Context::Inventory,
            scene_controls.aspect());
        assert!(scene_batch.vertices.iter().any(|vertex| vertex.color >> 24 == 255));
        assert_eq!(scene_controls.touchpad_pixel_placement(Control::Jump).opacity, 0.3);
        scene_batch.vertices.clear();
        scene_controls.draw(&mut scene_batch, &scene_atlas);
        assert!(scene_batch.vertices.iter().all(|vertex| vertex.color >> 24 != 255));
        controls.viewport(844, 390);
        controls.settings.experimental_pixel_touch = true;
        assert_eq!(controls.touchpad_pixel_placement(Control::Jump).opacity, 0.2);


        let separated = Profile::parse(
            br#"{
                "version": 1,
                "opacities": {"world": 0.8, "inventory": 0.6, "pause": 0.4},
                "layouts": {}
            }"#,
        )
        .unwrap();
        assert_eq!(separated.opacity(Context::World), 0.8);
        assert_eq!(separated.opacity(Context::Inventory), 0.6);
        assert_eq!(separated.opacity(Context::Pause), 0.4);

        let partial = Profile::parse(
            br#"{
                "version": 1, "opacity": 0.7,
                "opacities": {"pause": 0.35},
                "layouts": {}
            }"#,
        )
        .unwrap();
        assert_eq!(partial.opacity(Context::World), 0.7);
        assert_eq!(partial.opacity(Context::Inventory), 0.7);
        assert_eq!(partial.opacity(Context::Pause), 0.35);
    }

    #[test]
    fn menu_draws_and_routes_only_its_configured_close_button() {
        let menu = serde_json::json!([
            {"id":"escape","x":0.057,"y":0.066,"width":0.2024,"height":0.092},
            {"id":"keyboard","x":0.180,"y":0.066,"width":0.2024,"height":0.092},
            {"id":"custom-e26d46ca-3a84-4461-b911-84aea929d79d","key":"Esc","label":"X",
             "trigger":"hold","x":0.958573,"y":0.073784,"width":0.088119,"height":0.090996,
             "opacity":0.5}
        ]);
        let size = [844, 390];
        let atlas = HudAtlas::build(&horizon_assets::resource_source::ResourceSource::directory(
            std::path::PathBuf::from("/nonexistent/horizon-touch-menu"),
        ))
        .unwrap();
        let now = Instant::now();
        let close = [0.958573, 0.073784];
        let escape = Input::Key(KeyCode::Escape);
        for (context, scene) in [(Context::Inventory, "inventory"), (Context::Pause, "pause")] {
            let mut file = serde_json::json!({
                "version":1, "defaultsVersion":2, "opacity":0.75, "layouts":{}
            });
            file["layouts"][scene] = menu.clone();
            let mut controls = TouchControls {
                touchpad: Profile::parse(&serde_json::to_vec(&file).unwrap()),
                ..TouchControls::default()
            };
            controls.viewport(size[0], size[1]);
            controls.reset_touchpad(Some(context));

            let profile = controls.touchpad.as_ref().unwrap();
            let layout = profile.layout(context);
            assert!(layout.builtins.is_empty());
            // The official Escape row plus the user's custom X. Each keeps
            // its own geometry; the X sits above the built-in row.
            assert_eq!(layout.custom.len(), 2);
            assert_eq!(layout.custom[0].binding, Binding::Single(escape));
            assert_eq!(layout.custom[1].label, "X");
            assert_eq!(combined_opacity(profile.opacity(context), layout.custom[1].geometry.opacity), 0.375);

            let mut batch = HudBatch::new(size, crate::hud::GuiScale {
                requested: 0, unicode: false,
            });
            controls.draw_touchpad(&mut batch, &atlas, context, controls.aspect());
            assert!(!batch.vertices.is_empty());
            // The configured custom X is top-right; the built-in Escape uses
            // the old top-left geometry from this v2 fixture, and both are
            // drawn from the same layout without the retired keyboard row.
            assert!(batch.vertices.iter().all(|vertex|
                (vertex.pos[0] > batch.width * 0.9 && vertex.pos[1] < batch.height * 0.15)
                    || (vertex.pos[0] < batch.width * 0.3 && vertex.pos[1] < batch.height * 0.15)
            ));

            // The top-left ESC is now the official built-in row, so it is
            // interactive; the retired keyboard row still has no hit area.
            for point in [[0.180, 0.066], [0.057, 0.934], [0.180, 0.934]] {
                assert!(!controls.touchpad_contact(1, TouchPhase::Started, point, now).consumed);
            }
            for id in [2, 3] {
                let down = controls.touchpad_contact(id, TouchPhase::Started, close, now);
                assert!(down.consumed);
                assert_eq!(down.edges, [Edge::Press(escape)]);
                assert_eq!(controls.reset_touchpad(Some(Context::World)), [Edge::Release(escape)]);
                assert!(controls.touchpad_contact_was_reset(id));
                let moved = controls.touchpad_contact(id, TouchPhase::Moved, [0.5, 0.5], now);
                assert!(moved.consumed);
                assert_eq!(moved.swipe, [0.0; 2]);
                let up = controls.touchpad_contact(id, TouchPhase::Ended, close, now);
                assert!(up.consumed);
                assert!(up.edges.is_empty());
                assert!(!controls.touchpad_contact_was_reset(id));
                controls.reset_touchpad(Some(context));
            }

            file["layouts"][scene] = serde_json::json!([]);
            controls.touchpad = Profile::parse(&serde_json::to_vec(&file).unwrap());
            batch.vertices.clear();
            controls.draw_touchpad(&mut batch, &atlas, context, controls.aspect());
            assert!(batch.vertices.is_empty());
            assert!(!controls.touchpad_contact(4, TouchPhase::Started, close, now).consumed);
        }
    }

    #[test]
    fn official_menu_escape_draws_its_unpressed_and_pressed_art() {
        let atlas = HudAtlas::build(&horizon_assets::resource_source::ResourceSource::directory(
            std::path::PathBuf::from("/nonexistent/horizon-touch-escape"),
        ))
        .unwrap();
        let normal = atlas.sprites[MENU_ESCAPE];
        let pressed = atlas.sprites[MENU_ESCAPE_PRESSED];
        assert_ne!((normal.u0, normal.v0), (pressed.u0, pressed.v0));
        let file = serde_json::json!({
            "version": 1, "layouts": {"inventory": [
                {"id": "escape", "x": 0.92, "y": 0.08, "width": 0.12, "height": 0.12}
            ]}
        });
        let mut controls = TouchControls {
            touchpad: Profile::parse(&serde_json::to_vec(&file).unwrap()),
            ..TouchControls::default()
        };
        controls.viewport(844, 390);
        controls.reset_touchpad(Some(Context::Inventory));
        let mut batch = HudBatch::new([844, 390], crate::hud::GuiScale {
            requested: 0, unicode: false,
        });
        controls.draw_touchpad(&mut batch, &atlas, Context::Inventory, controls.aspect());
        assert!(batch.vertices.iter().any(|v| {
            v.uv == [normal.u0, normal.v0]
        }));
        let uvs_normal = batch.vertices.len();
        let down = controls.touchpad_contact(7, TouchPhase::Started, [0.92, 0.08], Instant::now());
        assert!(down.consumed);
        batch.vertices.clear();
        controls.draw_touchpad(&mut batch, &atlas, Context::Inventory, controls.aspect());
        assert!(batch.vertices.iter().any(|v| {
            v.uv == [pressed.u0, pressed.v0]
        }));
        assert_eq!(uvs_normal > 0, true);
    }

    #[test]
    fn native_touchpad_boat_dpad_moves_forward_and_back() {
        let mut touch = TouchControls::load_ios_controller(None, Some("touchpad"));
        touch.viewport(844, 390);
        touch.boat = true;
        touch.reset_touchpad(Some(Context::World));
        let [x, y, w, h] = touch.placement(Control::Move).rect(844.0 / 390.0);
        let forward = [x + w / 2.0, y + h / 6.0];
        let backward = [x + w / 2.0, y + h * 5.0 / 6.0];
        let now = Instant::now();
        assert!(touch.touchpad_contact(1, TouchPhase::Started, forward, now).consumed);
        let vector = touch.poll_state().left;
        assert!(vector[1] > 0.5, "native dpad boat forward: {vector:?}");
        touch.touchpad_contact(1, TouchPhase::Ended, forward, now);
        assert!(touch.touchpad_contact(2, TouchPhase::Started, backward, now).consumed);
        let vector = touch.poll_state().left;
        assert!(vector[1] < -0.5, "native dpad boat backward: {vector:?}");
        touch.touchpad_contact(2, TouchPhase::Ended, backward, now);
    }

    #[test]
    fn native_touchpad_boat_joystick_moves_forward_and_back() {
        let mut touch = TouchControls {
            touchpad: Profile::parse(br#"{
            "version": 1, "movement": "joystick", "layouts": {}
        }"#),
            ..TouchControls::default()
        };
        touch.viewport(844, 390);
        touch.settings.experimental_pixel_touch = true;
        touch.settings.bedrock_joystick = true;
        touch.settings.launcher_trigger_modes = true;
        touch.boat = true;
        touch.reset_touchpad(Some(Context::World));
        let movement = touch.placement(Control::Move);
        let [x, y] = movement.center;
        let now = Instant::now();
        assert!(touch.touchpad_contact(1, TouchPhase::Started, movement.center, now).consumed);
        touch.touchpad_contact(1, TouchPhase::Moved, [x, y - movement.size * 0.45], now);
        let vector = touch.poll_state().left;
        assert!(vector[1] > 0.5, "native joystick boat forward: {vector:?}");
        touch.touchpad_contact(1, TouchPhase::Ended, [x, y - movement.size * 0.45], now);
        assert!(touch.touchpad_contact(2, TouchPhase::Started, movement.center, now).consumed);
        touch.touchpad_contact(2, TouchPhase::Moved, [x, y + movement.size * 0.45], now);
        let vector = touch.poll_state().left;
        assert!(vector[1] < -0.5, "native joystick boat backward: {vector:?}");
        touch.touchpad_contact(2, TouchPhase::Ended, [x, y + movement.size * 0.45], now);
    }

    #[test]
    fn keybinds_preview_resolves_world_controls_and_layer_order() {
        let mut controls = TouchControls::load_ios_controller(None, Some("touchpad"));
        controls.viewport(844, 390);
        let keys = crate::keybinds::KeyBinds::default();
        let [x, y, w, h] = controls.placement(Control::Move).rect(controls.aspect());
        for (col, row, key) in [
            (1, 0, KeyCode::KeyW), (1, 2, KeyCode::KeyS),
            (0, 1, KeyCode::KeyA), (2, 1, KeyCode::KeyD), (1, 1, KeyCode::ShiftLeft),
        ] {
            let point = [x + w * (col as f32 + 0.5) / 3.0, y + h * (row as f32 + 0.5) / 3.0];
            assert_eq!(controls.preview_inputs(point, &keys), Some(vec![Input::Key(key)]));
        }
        // The default tap-to-interact layout hides the two mouse buttons.
        controls.settings.bedrock_crosshair = true;
        for (control, input) in [
            (Control::Jump, Input::Key(KeyCode::Space)),
            (Control::Attack, Input::Mouse(MouseButton::Left)),
            (Control::Use, Input::Mouse(MouseButton::Right)),
        ] {
            let point = controls.placement(control).center;
            assert_eq!(controls.preview_inputs(point, &keys), Some(vec![input]));
        }
        controls.touchpad = Profile::parse(br#"{"version":1,"layouts":{"world":[
            {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb13","key":"F4",
             "x":0.45,"y":0.5,"width":0.12,"height":0.12,"opacity":0.6},
            {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb14","key":"R","label":"Skill",
             "x":0.45,"y":0.5,"width":0.12,"height":0.12,"opacity":0.6}
        ]}}"#);
        assert_eq!(controls.preview_inputs([0.45, 0.5], &keys), Some(vec![Input::Key(KeyCode::KeyR)]));
    }

    #[test]
    fn keybinds_preview_shows_the_world_layout_at_rest_even_in_hardware_mode() {
        let profile = Profile::parse(br#"{
            "version": 1, "layouts": {"world": [
                {"id":"custom-98c5dd43-cbd0-46c8-b927-d963b8b7eb13","key":"Space","label":"Jump",
                  "x":0.8,"y":0.7,"width":0.12,"height":0.12,"opacity":0.6}
            ]}
        }"#);
        let mut controls = TouchControls {
            touchpad: profile,
            ..TouchControls::default()
        };
        controls.viewport(844, 390);
        controls.set_touchpad_hardware_mode(true);
        let atlas = HudAtlas::build(&horizon_assets::resource_source::ResourceSource::directory(
            std::path::PathBuf::from("/nonexistent/horizon-touch-preview"),
        ))
        .unwrap();
        let mut live = HudBatch::scratch([844, 390]);
        controls.draw_touchpad(&mut live, &atlas, Context::World, controls.aspect());
        assert!(live.vertices.is_empty(), "hardware mode hides the opt-out button in play");
        let picture = |controls: &TouchControls| {
            let mut batch = HudBatch::scratch([844, 390]);
            controls.draw_touchpad_preview(&mut batch, &atlas, Context::World, controls.aspect());
            assert!(!batch.vertices.is_empty());
            batch
                .vertices
                .iter()
                .map(|v| (v.pos, v.uv, v.color))
                .collect::<Vec<_>>()
        };
        let idle = picture(&controls);
        controls.set_touchpad_hardware_mode(false);
        controls.reset_touchpad(Some(Context::World));
        let now = Instant::now();
        assert!(
            controls
                .touchpad_contact(1, TouchPhase::Started, [0.8, 0.7], now)
                .consumed
        );
        assert_eq!(
            picture(&controls),
            idle,
            "a finger on the button does not draw it pressed in the preview"
        );
    }
}
