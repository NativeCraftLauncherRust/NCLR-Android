//! Raw menu contacts share one owner and one cursor, independent of UIKit gestures.
//!
//! The L/R pair is the menu's pointer buttons, and it can be moved where a thumb rests:
//! a finger held on the grip above the pair for [`GRIP_HOLD`] drags the pair, and the
//! place it was left is saved (Horizon PE's mouse grip). The module owns the pair's
//! geometry so drawing and hit-testing cannot disagree.
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub enum Phase {
    Start,
    Move,
    End,
    Cancel,
}
#[derive(Debug, PartialEq)]
pub enum Action {
    Cursor([f32; 2]),
    Button(u8, bool),
    Wheel(f32),
    /// The grip left the pair somewhere new: the fraction of the screen it starts at.
    Save([f32; 2]),
}
struct Contact {
    point: [f32; 2],
    origin: [f32; 2],
    since: Instant,
    dragged: bool,
    button: Option<u8>,
    right_sent: bool,
    second_tap: bool,
}
/// A finger resting on the grip above the pair: it moves the pair only after resting for
/// [`GRIP_HOLD`]; a tap, or a finger sweeping across it, moves nothing.
struct Grip {
    id: u64,
    start: [f32; 2],
    since: Instant,
    /// The pair's top left corner when the finger took hold: the pair follows the finger.
    origin: Option<[f32; 2]>,
    /// Where the pair was left before this grip took it: a cancelled grip puts it back.
    origin_offset: Option<[f32; 2]>,
    /// It moved before it had rested: it will move nothing.
    swept: bool,
    moved: bool,
}
/// The pair as it is drawn, and the strip above it that takes the grip.
pub struct Geometry {
    pub lmb: [f32; 4],
    pub rmb: [f32; 4],
    pub grip: [f32; 4],
}
/// The pointer buttons' side, their gap, and the grip above them.
const SIDE_MAX: f32 = 24.0;
const SIDE_MIN: f32 = 16.0;
const BUTTON_GAP: f32 = 8.0;
const GRIP_HEIGHT: f32 = 12.0;
const GRIP_ABOVE: f32 = 16.0;
/// How long a finger rests on the grip before the pair follows it.
const GRIP_HOLD: Duration = Duration::from_millis(400);
/// How far a resting finger may wander meanwhile.
const GRIP_SLOP: f32 = 6.0;
#[derive(Default)]
pub struct Pointer {
    contacts: HashMap<u64, Contact>,
    owner: Option<u64>,
    secondary: Option<u64>,
    scrolling: bool,
    pub buttons_hidden: bool,
    // Lock to the first deliberate vertical motion, so two moving fingers
    // produce one wheel stream regardless of touch delivery order.
    wheel_owner: Option<u64>,
    last_tap: Option<(Instant, [f32; 2])>,
    drag_owner: Option<u64>,
    /// At most one finger grips the pair: another finger on the grip is swallowed.
    grip: Option<Grip>,
    /// Where the player left the pair: fractions of the screen, `None` for the default place.
    offset: Option<[f32; 2]>,
    /// The place the launcher's own editor gave each button (fractions of the
    /// screen): L and R separately, when the player arranged them there.
    l_centre: Option<[f32; 2]>,
    r_centre: Option<[f32; 2]>,
    /// The launcher's size multiplier for the pair, `None` for the default.
    scale: Option<f32>,
}
fn side(size: [f32; 2], scale: f32) -> f32 {
    SIDE_MAX.min(size[1] / 4.0).max(SIDE_MIN) * scale
}
/// A button centred on `centre` (fractions of the screen), kept fully on screen.
fn centred([_, _, w, h]: [f32; 4], centre: [f32; 2], size: [f32; 2]) -> [f32; 4] {
    let x = (centre[0] * size[0] - w / 2.0).clamp(0.0, (size[0] - w).max(0.0));
    let y = (centre[1] * size[1] - h / 2.0).clamp(0.0, (size[1] - h).max(0.0));
    [x, y, w, h]
}
fn pair_width(size: [f32; 2], scale: f32) -> f32 {
    side(size, scale) * 2.0 + BUTTON_GAP
}
fn default_origin(size: [f32; 2], scale: f32) -> [f32; 2] {
    [size[0] - pair_width(size, scale) - 8.0, size[1] * 0.42]
}
/// The pair's top left corner, moved whole onto the screen with its grip.
fn clamp_origin(origin: [f32; 2], size: [f32; 2], scale: f32) -> [f32; 2] {
    let wide = pair_width(size, scale);
    let tall = side(size, scale);
    let left = 2.0;
    let right = (size[0] - wide - 2.0).max(left);
    let top = GRIP_ABOVE + 2.0;
    let bottom = (size[1] - tall - 2.0).max(top);
    [
        if origin[0].is_finite() {
            origin[0].clamp(left, right)
        } else {
            left
        },
        if origin[1].is_finite() {
            origin[1].clamp(top, bottom)
        } else {
            top
        },
    ]
}
impl Pointer {
    /// A pointer at the place the player left the pair, loaded by the caller.
    pub fn with_offset(offset: Option<[f32; 2]>) -> Self {
        let mut pointer = Self::default();
        pointer.set_offset(offset);
        pointer
    }
    pub fn set_offset(&mut self, offset: Option<[f32; 2]>) {
        self.offset = offset.filter(|[x, y]| x.is_finite() && y.is_finite());
    }
    /// The launcher's own places for L and R, or `None` to keep the pair where
    /// its default/dragged place puts it.
    pub fn set_centres(&mut self, centres: [Option<[f32; 2]>; 2]) {
        let clean = |value: Option<[f32; 2]>| {
            value.filter(|[x, y]| x.is_finite() && y.is_finite())
                .map(|[x, y]| [x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)])
        };
        self.l_centre = clean(centres[0]);
        self.r_centre = clean(centres[1]);
    }
    /// The launcher's size multiplier for the pair, or `None` for the default.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale.is_finite().then(|| scale.clamp(0.5, 2.0));
    }
    pub fn offset(&self) -> Option<[f32; 2]> {
        self.offset
    }
    /// The pair's drawn rectangles and the grip's: drawing and hit-testing both use this.
    pub fn geometry(&self, size: [f32; 2]) -> Geometry {
        let scale = self.scale.unwrap_or(1.0);
        let edge = side(size, scale);
        let origin = clamp_origin(
            self.offset
                .map_or_else(
                    || default_origin(size, scale),
                    |[x, y]| [x * size[0], y * size[1]],
                ),
            size,
            scale,
        );
        let [x, y] = origin;
        let mut lmb = [x, y, edge, edge];
        let mut rmb = [x + edge + BUTTON_GAP, y, edge, edge];
        // A pair the player arranged in the launcher keeps each button where it
        // was put, instead of the default pair's place.
        if let Some(centre) = self.l_centre {
            lmb = centred(lmb, centre, size);
        }
        if let Some(centre) = self.r_centre {
            rmb = centred(rmb, centre, size);
        }
        Geometry {
            lmb,
            rmb,
            // Independently positioned buttons have no shared origin to move.
            grip: if self.l_centre.is_none() && self.r_centre.is_none() {
                [x, y - GRIP_ABOVE, pair_width(size, scale), GRIP_HEIGHT]
            } else {
                [0.0; 4]
            },
        }
    }
    /// The LMB and RMB as they are drawn, left to right.
    pub fn buttons(size: [f32; 2]) -> [[f32; 4]; 2] {
        let geometry = Pointer::default().geometry(size);
        [geometry.lmb, geometry.rmb]
    }
    pub fn reset(&mut self) -> Vec<Action> {
        let releases = self
            .contacts
            .values()
            .filter_map(|c| c.button)
            .chain(self.drag_owner.map(|_| 0))
            .map(|b| Action::Button(b, false))
            .collect();
        // A screen change drops the contact state, never the place the player put the pair.
        // A context switch cancels a drag before it can emit Save.
        let offset = self.grip.as_ref().map_or(self.offset, |grip| grip.origin_offset);
        let centres = [self.l_centre, self.r_centre];
        let scale = self.scale;
        *self = Self::default();
        self.offset = offset;
        self.set_centres(centres);
        self.scale = scale;
        releases
    }
    pub fn active(&self) -> bool {
        !self.contacts.is_empty() || self.grip.is_some()
    }
    pub fn owns(&self, id: u64) -> bool {
        self.contacts.contains_key(&id) || self.grip.as_ref().is_some_and(|grip| grip.id == id)
    }
    fn contains(rect: [f32; 4], point: [f32; 2]) -> bool {
        point[0] >= rect[0]
            && point[0] < rect[0] + rect[2]
            && point[1] >= rect[1]
            && point[1] < rect[1] + rect[3]
    }
    /// A contact that owns its finger and says nothing: a second finger on the grip, or a
    /// second finger on a button another finger holds.
    fn swallow(&mut self, id: u64, point: [f32; 2], now: Instant) {
        self.contacts.insert(
            id,
            Contact {
                point,
                origin: point,
                since: now,
                dragged: true,
                button: None,
                right_sent: true,
                second_tap: false,
            },
        );
    }
    /// The pair follows the finger from where it was when the finger took hold.
    fn drag_grip(&mut self, grip: &mut Grip, point: [f32; 2], size: [f32; 2]) -> bool {
        let Some(origin) = grip.origin.or_else(|| {
            let geometry = self.geometry(size);
            Some([geometry.lmb[0], geometry.lmb[1]])
        }) else {
            return false;
        };
        let moved = [
            origin[0] + point[0] - grip.start[0],
            origin[1] + point[1] - grip.start[1],
        ];
        let origin = clamp_origin(moved, size, self.scale.unwrap_or(1.0));
        self.offset = Some([
            origin[0] / size[0].max(1.0),
            origin[1] / size[1].max(1.0),
        ]);
        true
    }
    /// Takes the grip contact through one event; returns what to emit and whether it ends here.
    fn grip_event(
        &mut self,
        grip: &mut Grip,
        phase: Phase,
        point: [f32; 2],
        size: [f32; 2],
        now: Instant,
    ) -> (Vec<Action>, bool) {
        let mut output = Vec::new();
        match phase {
            Phase::Move => {
                // A finger that rested is the pair's to move, however far this first
                // event travelled; one that wandered before resting moves nothing.
                if grip.origin.is_none() && !grip.swept {
                    if now.duration_since(grip.since) >= GRIP_HOLD {
                        let geometry = self.geometry(size);
                        grip.origin = Some([geometry.lmb[0], geometry.lmb[1]]);
                        grip.origin_offset = self.offset;
                    } else if (point[0] - grip.start[0]).hypot(point[1] - grip.start[1]) > GRIP_SLOP
                    {
                        grip.swept = true;
                    }
                }
                if grip.origin.is_some() {
                    grip.moved |= self.drag_grip(grip, point, size);
                }
                (output, false)
            }
            Phase::End => {
                if grip.moved {
                    if let Some(offset) = self.offset {
                        output.push(Action::Save(offset));
                    }
                }
                (output, true)
            }
            Phase::Cancel => {
                // A cancelled grip was never placed: the pair goes back where it was.
                self.offset = grip.origin_offset;
                (output, true)
            }
            Phase::Start => (output, false),
        }
    }
    pub fn event(
        &mut self,
        id: u64,
        phase: Phase,
        point: [f32; 2],
        cursor: [f32; 2],
        size: [f32; 2],
        speed: f32,
        now: Instant,
    ) -> Vec<Action> {
        let mut output = Vec::new();
        if self.grip.as_ref().is_some_and(|grip| grip.id == id) {
            let mut grip = self.grip.take().expect("the grip was just found");
            let (actions, done) = self.grip_event(&mut grip, phase, point, size, now);
            output.extend(actions);
            if !done {
                self.grip = Some(grip);
            }
            return output;
        }
        if matches!(phase, Phase::Start) {
            if self.owns(id) {
                return output;
            }
            let previous = self.last_tap.take();
            let geometry = self.geometry(size);
            if !self.buttons_hidden && Self::contains(geometry.grip, point) {
                if self.grip.is_some() {
                    // One grip at a time: the second finger holds nothing and says nothing.
                    self.swallow(id, point, now);
                } else {
                    self.grip = Some(Grip {
                        id,
                        start: point,
                        since: now,
                        origin: None,
                        origin_offset: self.offset,
                        swept: false,
                        moved: false,
                    });
                }
                return output;
            }
            let button = [geometry.lmb, geometry.rmb]
                .iter()
                .position(|rect| !self.buttons_hidden && Self::contains(*rect, point))
                .map(|b| b as u8);
            let mut dragged = false;
            let mut second_tap = false;
            if let Some(button) = button {
                if self.drag_owner.is_some() {
                    self.swallow(id, point, now);
                    return output;
                }
                if let Some(owner) = self.owner.and_then(|k| self.contacts.get_mut(&k)) {
                    owner.dragged = true;
                }
                if self
                    .contacts
                    .values()
                    .any(|contact| contact.button == Some(button))
                {
                    self.swallow(id, point, now);
                    return output;
                }
                output.push(Action::Button(button, true));
            } else if self.owner.is_none() && !self.scrolling {
                self.owner = Some(id);
                dragged = self.contacts.values().any(|c| c.button.is_some());
                // A tap followed by a swipe is ordinary motion. Only commit
                // the second press after a stationary hold, or on tap release.
                second_tap = !dragged && previous.is_some_and(|(at, p)| {
                    now.duration_since(at) <= Duration::from_millis(280)
                        && (p[0] - point[0]).hypot(p[1] - point[1]) <= 12.0
                });
            } else if self.drag_owner.is_some() || self.secondary.is_some() {
                self.swallow(id, point, now);
                return output;
            } else {
                self.secondary = Some(id);
                self.scrolling = true;
                if let Some(owner) = self.owner.and_then(|key| self.contacts.get_mut(&key)) {
                    owner.dragged = true;
                    owner.origin = owner.point;
                }
            }
            self.contacts.insert(
                id,
                Contact {
                    point,
                    origin: point,
                    since: now,
                    dragged,
                    button,
                    right_sent: false,
                    second_tap,
                },
            );
            return output;
        }
        let Some(contact) = self.contacts.get_mut(&id) else {
            return output;
        };
        // UIKit may coalesce a short swipe into just Start and End. Deliver
        // the last position before releasing a drag, but never on cancellation.
        if matches!(phase, Phase::Move | Phase::End) && contact.button.is_none() {
            let delta = [point[0] - contact.point[0], point[1] - contact.point[1]];
            if self.scrolling && (self.owner == Some(id) || self.secondary == Some(id)) {
                contact.point = point;
                let travel = point[1] - contact.origin[1];
                let dy = match self.wheel_owner {
                    None if travel.abs() > 1.5 => {
                        self.wheel_owner = Some(id);
                        travel
                    }
                    Some(owner) if owner == id => delta[1],
                    _ => 0.0,
                };
                if dy != 0.0 {
                    output.push(Action::Wheel(-dy / 9.0));
                }
            } else if self.owner == Some(id) && delta != [0.0, 0.0]
                && (contact.dragged || delta[0].hypot(delta[1]) > 1.0)
            {
                contact.point = point;
                contact.dragged = true;
                let speed = if speed.is_finite() {
                    speed.clamp(0.5, 10.0)
                } else {
                    1.0
                };
                output.push(Action::Cursor([
                    (cursor[0] + delta[0] * speed).clamp(0.0, (size[0] - 1.0).max(0.0)),
                    (cursor[1] + delta[1] * speed).clamp(0.0, (size[1] - 1.0).max(0.0)),
                ]));
            }
        }
        if matches!(phase, Phase::Move) {
            return output;
        }
        if self.drag_owner == Some(id) {
            self.drag_owner = None;
            output.push(Action::Button(0, false));
        } else if let Some(button) = contact.button {
            output.push(Action::Button(button, false));
        } else if matches!(phase, Phase::End)
            && self.owner == Some(id)
            && !self.scrolling
            && !contact.dragged
            && !contact.right_sent
        {
            let button = u8::from(!contact.second_tap && now.duration_since(contact.since) >= Duration::from_millis(500));
            if button == 0 && !contact.second_tap {
                self.last_tap = Some((now, point));
            }
            output.extend([Action::Button(button, true), Action::Button(button, false)]);
        }
        self.contacts.remove(&id);
        if self.owner == Some(id) {
            self.owner = self.secondary.take();
        } else if self.secondary == Some(id) {
            self.secondary = None;
        }
        if self.scrolling && self.secondary.is_none() {
            self.scrolling = false;
            self.wheel_owner = None;
            if let Some(c) = self.owner.and_then(|k| self.contacts.get_mut(&k)) {
                c.dragged = true;
            }
        }
        output
    }
    pub fn tick(&mut self, now: Instant) -> Vec<Action> {
        if self.scrolling || self.grip.is_some() {
            return Vec::new();
        }
        let Some(contact) = self.owner.and_then(|key| self.contacts.get_mut(&key)) else {
            return Vec::new();
        };
        if contact.second_tap && !contact.dragged
            && now.duration_since(contact.since) >= Duration::from_millis(120)
        {
            self.drag_owner = self.owner;
            contact.dragged = true;
            return vec![Action::Button(0, true)];
        }
        if contact.button.is_none()
            && !contact.dragged
            && !contact.right_sent
            && now.duration_since(contact.since) >= Duration::from_millis(500)
        {
            contact.right_sent = true;
            return vec![Action::Button(1, true), Action::Button(1, false)];
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(p: &mut Pointer, id: u64, phase: Phase, at: [f32; 2], now: Instant) -> Vec<Action> {
        p.event(id, phase, at, [50.0, 50.0], [300.0, 200.0], 2.0, now)
    }
    fn lmb_point(p: &Pointer) -> [f32; 2] {
        let [x, y, w, h] = p.geometry([300.0, 200.0]).lmb;
        [x + w / 2.0, y + h / 2.0]
    }
    fn grip_point(p: &Pointer) -> [f32; 2] {
        let [x, y, w, h] = p.geometry([300.0, 200.0]).grip;
        [x + w / 2.0, y + h / 2.0]
    }
    #[test]
    fn relative_drag_and_tap() {
        let n = Instant::now();
        let mut p = Pointer::default();
        event(&mut p, 0, Phase::Start, [10.0, 10.0], n);
        assert_eq!(
            event(&mut p, 0, Phase::Move, [20.0, 15.0], n),
            vec![Action::Cursor([70.0, 60.0])]
        );
        assert!(event(&mut p, 0, Phase::End, [20.0, 15.0], n).is_empty());
        event(&mut p, 0, Phase::Start, [10.0, 10.0], n);
        assert_eq!(
            event(&mut p, 0, Phase::End, [10.0, 10.0], n),
            vec![Action::Button(0, true), Action::Button(0, false)]
        );
    }
    #[test]
    fn hold_once_and_cancel() {
        let n = Instant::now();
        let mut p = Pointer::default();
        event(&mut p, 1, Phase::Start, [10.0, 10.0], n);
        assert_eq!(
            p.tick(n + Duration::from_millis(501)),
            vec![Action::Button(1, true), Action::Button(1, false)]
        );
        assert!(
            event(
                &mut p,
                1,
                Phase::End,
                [10.0, 10.0],
                n + Duration::from_secs(1)
            )
            .is_empty()
        );
        event(&mut p, 1, Phase::Start, [10.0, 10.0], n);
        assert!(event(&mut p, 1, Phase::Cancel, [10.0, 10.0], n).is_empty());
    }
    #[test]
    fn two_fingers_scroll_without_clicking() {
        let n = Instant::now();
        let mut p = Pointer::default();
        event(&mut p, 1, Phase::Start, [10.0, 10.0], n);
        event(&mut p, 2, Phase::Start, [20.0, 20.0], n);
        assert_eq!(
            event(&mut p, 2, Phase::Move, [20.0, 38.0], n),
            vec![Action::Wheel(-2.0)]
        );
        assert!(event(&mut p, 2, Phase::End, [20.0, 38.0], n).is_empty());
        assert!(event(&mut p, 1, Phase::End, [10.0, 10.0], n).is_empty());
    }
    #[test]
    fn duplicate_button_contact_is_owned_without_early_release() {
        let now = Instant::now();
        let mut pointer = Pointer::default();
        let at = lmb_point(&pointer);
        event(&mut pointer, 1, Phase::Start, at, now);
        assert!(event(&mut pointer, 2, Phase::Start, at, now).is_empty());
        assert!(pointer.owns(2));
        assert!(event(&mut pointer, 2, Phase::End, at, now).is_empty());
        assert_eq!(
            event(&mut pointer, 1, Phase::End, at, now),
            vec![Action::Button(0, false)]
        );
    }
    #[test]
    fn explicit_button_releases_on_reset() {
        let n = Instant::now();
        let mut p = Pointer::default();
        let at = lmb_point(&p);
        assert_eq!(
            event(&mut p, 3, Phase::Start, at, n),
            vec![Action::Button(0, true)]
        );
        assert_eq!(p.reset(), vec![Action::Button(0, false)]);
        assert!(!p.active());
    }
    #[test]
    fn resting_on_the_grip_moves_the_pair_and_saves_where_it_was_left() {
        let n = Instant::now();
        let mut p = Pointer::default();
        let grip = grip_point(&p);
        let before = p.geometry([300.0, 200.0]).lmb;
        assert!(event(&mut p, 4, Phase::Start, grip, n).is_empty());
        let later = n + Duration::from_millis(450);
        let moved = [grip[0] - 40.0, grip[1] + 60.0];
        assert!(event(&mut p, 4, Phase::Move, moved, later).is_empty());
        let after = p.geometry([300.0, 200.0]).lmb;
        assert!(after[0] < before[0], "the pair followed the finger left");
        assert!(after[1] > before[1], "the pair followed the finger down");
        let saved = event(&mut p, 4, Phase::End, moved, later);
        assert_eq!(saved.len(), 1);
        match saved[0] {
            Action::Save([x, y]) => {
                assert!((x * 300.0 - after[0]).abs() < 0.5);
                assert!((y * 200.0 - after[1]).abs() < 0.5);
            }
            _ => panic!("the grip saves its place on release: {saved:?}"),
        }
        assert_eq!(p.offset(), Some([after[0] / 300.0, after[1] / 200.0]));
        assert!(!p.active());
    }
    #[test]
    fn tapping_or_sweeping_the_grip_moves_nothing() {
        let n = Instant::now();
        let mut p = Pointer::default();
        let grip = grip_point(&p);
        assert!(event(&mut p, 5, Phase::Start, grip, n).is_empty());
        assert!(event(&mut p, 5, Phase::End, grip, n).is_empty());
        assert_eq!(p.offset(), None);
        assert!(event(&mut p, 6, Phase::Start, grip, n).is_empty());
        let swept = [grip[0] - 20.0, grip[1]];
        assert!(event(&mut p, 6, Phase::Move, swept, n).is_empty());
        assert!(
            event(
                &mut p,
                6,
                Phase::Move,
                swept,
                n + Duration::from_millis(600)
            )
            .is_empty()
        );
        assert!(event(&mut p, 6, Phase::End, swept, n + Duration::from_secs(1)).is_empty());
        assert_eq!(p.offset(), None);
    }
    #[test]
    fn a_second_finger_on_the_grip_cannot_steal_it() {
        let n = Instant::now();
        let mut p = Pointer::default();
        let grip = grip_point(&p);
        assert!(event(&mut p, 1, Phase::Start, grip, n).is_empty());
        // Before the first finger rested, a second finger lands on the same strip.
        assert!(event(&mut p, 2, Phase::Start, grip, n).is_empty());
        assert!(p.owns(2));
        let later = n + Duration::from_millis(450);
        let first = [grip[0] - 30.0, grip[1] + 20.0];
        assert!(event(&mut p, 1, Phase::Move, first, later).is_empty());
        let placed = p.geometry([300.0, 200.0]).lmb;
        // The second finger moves and breaks away: it moves nothing and saves nothing.
        let elsewhere = [grip[0] + 80.0, grip[1] + 90.0];
        assert!(event(&mut p, 2, Phase::Move, elsewhere, later).is_empty());
        assert_eq!(p.geometry([300.0, 200.0]).lmb, placed);
        assert!(event(&mut p, 2, Phase::End, elsewhere, later).is_empty());
        assert_eq!(p.geometry([300.0, 200.0]).lmb, placed);
        // The gripping finger still owns the pair and saves its place.
        let saved = event(&mut p, 1, Phase::End, first, later);
        assert!(matches!(saved.as_slice(), [Action::Save(_)]));
        assert!(!p.active());
    }
    #[test]
    fn cancelling_the_grip_puts_the_pair_back() {
        let n = Instant::now();
        let mut p = Pointer::default();
        p.set_offset(Some([0.5, 0.6]));
        let placed = p.geometry([300.0, 200.0]).lmb;
        let grip = grip_point(&p);
        assert!(event(&mut p, 8, Phase::Start, grip, n).is_empty());
        let later = n + Duration::from_millis(450);
        let dragged = [grip[0] - 60.0, grip[1] + 40.0];
        assert!(event(&mut p, 8, Phase::Move, dragged, later).is_empty());
        assert_ne!(p.geometry([300.0, 200.0]).lmb, placed);
        assert!(event(&mut p, 8, Phase::Cancel, dragged, later).is_empty());
        assert_eq!(p.geometry([300.0, 200.0]).lmb, placed);
        assert_eq!(p.offset(), Some([0.5, 0.6]));
        assert!(!p.active());
    }
    #[test]
    fn a_screen_change_keeps_the_place_the_pair_was_left() {
        let n = Instant::now();
        let mut p = Pointer::default();
        p.set_offset(Some([0.25, 0.5]));
        let at = lmb_point(&p);
        event(&mut p, 7, Phase::Start, at, n);
        assert_eq!(p.reset(), vec![Action::Button(0, false)]);
        assert_eq!(p.offset(), Some([0.25, 0.5]));
        assert!(!p.active());
    }
    #[test]
    fn hidden_buttons_and_grip_leave_taps_to_the_cursor() {
        let mut p = Pointer::default();
        p.buttons_hidden = true;
        let now = Instant::now();
        for (id, point) in [(1, grip_point(&p)), (2, lmb_point(&p))] {
            assert!(event(&mut p, id, Phase::Start, point, now).is_empty());
            assert_eq!(event(&mut p, id, Phase::End, point, now),
                [Action::Button(0, true), Action::Button(0, false)]);
        }
    }

    #[test]
    fn resetting_mid_drag_restores_the_saved_position() {
        let now = Instant::now();
        let mut p = Pointer::with_offset(Some([0.5, 0.4]));
        let grip = grip_point(&p);
        let saved = p.offset();
        event(&mut p, 1, Phase::Start, grip, now);
        event(&mut p, 1, Phase::Move, [grip[0] - 30.0, grip[1]], now + GRIP_HOLD);
        assert_ne!(p.offset(), saved);
        assert!(p.reset().is_empty());
        assert_eq!(p.offset(), saved);
        assert!(!p.active());
    }

    #[test]
    fn independently_placed_buttons_have_no_invisible_grip() {
        let mut p = Pointer::default();
        p.set_centres([Some([0.2, 0.3]), None]);
        let geometry = p.geometry([300.0, 200.0]);
        assert_eq!(geometry.grip, [0.0; 4]);
        assert!(!Pointer::contains(geometry.grip, [0.0; 2]));
    }

    #[test]
    fn a_saved_place_keeps_the_pair_on_screen() {
        let mut p = Pointer::default();
        p.set_offset(Some([9.0, -9.0]));
        let geometry = p.geometry([300.0, 200.0]);
        assert!(geometry.lmb[0] >= 0.0 && geometry.lmb[1] >= 0.0);
        assert!(geometry.rmb[0] + geometry.rmb[2] <= 300.0);
        assert!(geometry.lmb[1] + geometry.lmb[3] <= 200.0);
        assert!(geometry.grip[1] >= 0.0);
    }
}

#[cfg(test)]
mod gesture_tests {
    use super::*;
    fn send(p: &mut Pointer, id: u64, phase: Phase, x: f32, t: Instant) -> Vec<Action> {
        p.event(id, phase, [x, 10.], [50., 50.], [300., 200.], 1., t)
    }
    #[test]
    fn jitter_does_not_shift_click_and_double_hold_releases() {
        let n = Instant::now();
        let mut p = Pointer::default();
        send(&mut p, 1, Phase::Start, 10., n);
        assert!(send(&mut p, 1, Phase::Move, 11., n).is_empty());
        assert_eq!(send(&mut p, 1, Phase::End, 11., n), [Action::Button(0,true),Action::Button(0,false)]);
        assert!(send(&mut p, 2, Phase::Start, 10., n).is_empty());
        assert!(p.tick(n + Duration::from_millis(119)).is_empty());
        assert_eq!(p.tick(n + Duration::from_millis(120)), [Action::Button(0, true)]);
        assert_eq!(send(&mut p, 2, Phase::Move, 11., n), [Action::Cursor([51.,50.])]);
        assert!(p.tick(n + Duration::from_secs(1)).is_empty());
        assert_eq!(send(&mut p, 2, Phase::Cancel, 11., n), [Action::Button(0,false)]);
        assert!(p.reset().is_empty());
    }
    #[test]
    fn either_scroll_finger_can_continue_without_a_click() {
        for lifted in [1,2] {
            let n = Instant::now();
            let mut p = Pointer::default();
            for id in [1,2] { send(&mut p,id,Phase::Start,10.,n); }
            send(&mut p,lifted,Phase::End,10.,n);
            assert_eq!(send(&mut p,3-lifted,Phase::Move,12.,n),[Action::Cursor([52.,50.])]);
            assert!(send(&mut p,3-lifted,Phase::End,12.,n).is_empty());
        }
    }
    #[test]
    fn reset_releases_hold_and_timeout_does_not_drag() {
        let n = Instant::now();
        let mut p = Pointer::default();
        send(&mut p,1,Phase::Start,10.,n);
        send(&mut p,1,Phase::End,10.,n);
        let later=n+Duration::from_millis(400);
        assert!(send(&mut p,2,Phase::Start,10.,later).is_empty());
        send(&mut p,2,Phase::End,10.,later);
        send(&mut p,3,Phase::Start,10.,later);
        assert_eq!(p.tick(later + Duration::from_millis(150)), [Action::Button(0, true)]);
        assert_eq!(p.reset(),[Action::Button(0,false)]);
    }

    #[test]
    fn final_swipe_is_motion_not_a_click() {
        let n = Instant::now();
        let mut p = Pointer::default();
        send(&mut p, 1, Phase::Start, 10., n);
        assert_eq!(send(&mut p, 1, Phase::End, 18., n), [Action::Cursor([58., 50.])]);
        send(&mut p, 2, Phase::Start, 10., n);
        assert!(send(&mut p, 2, Phase::Cancel, 40., n + Duration::from_secs(1)).is_empty());
        assert!(!p.active());
    }

    #[test]
    fn last_drag_sample_precedes_release() {
        let n = Instant::now();
        let mut p = Pointer::default();
        send(&mut p, 1, Phase::Start, 10., n);
        send(&mut p, 1, Phase::End, 10., n);
        send(&mut p, 2, Phase::Start, 10., n);
        assert_eq!(p.tick(n + Duration::from_millis(150)), [Action::Button(0, true)]);
        assert_eq!(send(&mut p, 2, Phase::End, 13., n + Duration::from_millis(160)),
            [Action::Cursor([53., 50.]), Action::Button(0, false)]);
    }

    #[test]
    fn either_finger_can_scroll_without_double_counting() {
        let mut p = Pointer::default();
        for leader in [1, 2] {
            let mut touch = |id, phase, y| {
                p.event(id, phase, [10., y], [50., 50.], [300., 200.], 1., Instant::now())
            };
            for id in [1, 2] {
                touch(id, Phase::Start, 10.);
            }
            assert!(touch(3 - leader, Phase::Move, 11.).is_empty());
            assert_eq!(touch(leader, Phase::Move, 19.), [Action::Wheel(-1.)]);
            assert!(touch(3 - leader, Phase::Move, 19.).is_empty());
            assert!(touch(leader, Phase::End, 19.).is_empty());
            assert!(touch(3 - leader, Phase::End, 19.).is_empty());
        }
    }

    #[test]
    fn tap_then_swipe_never_presses_left() {
        for end_only in [false, true] {
            let n = Instant::now();
            let mut p = Pointer::default();
            send(&mut p, 1, Phase::Start, 10., n);
            send(&mut p, 1, Phase::End, 10., n);
            assert!(send(&mut p, 2, Phase::Start, 10., n).is_empty());
            let phase = if end_only { Phase::End } else { Phase::Move };
            assert_eq!(send(&mut p, 2, phase, 11.25, n), [Action::Cursor([51.25, 50.])]);
            assert!(p.tick(n + Duration::from_secs(1)).is_empty());
            assert!(send(&mut p, 2, Phase::End, 11.25, n).is_empty());
            assert!(p.reset().is_empty());
        }
    }

    #[test]
    fn quick_double_tap_clicks_twice_but_cancel_does_not_click() {
        let n = Instant::now();
        let mut p = Pointer::default();
        for id in 1..=3 {
            assert!(send(&mut p, id, Phase::Start, 10., n).is_empty());
            assert_eq!(send(&mut p, id, Phase::End, 10., n),
                [Action::Button(0, true), Action::Button(0, false)]);
        }
        assert!(send(&mut p, 4, Phase::Start, 10., n).is_empty());
        assert!(send(&mut p, 4, Phase::Cancel, 10., n).is_empty());
        assert!(p.reset().is_empty());
    }
}
