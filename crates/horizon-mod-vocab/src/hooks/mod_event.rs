//! The `mod_event` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

// Keep this additive hook after the existing unnumbered declarations so retained wire records stay stable.
// catalog-order: append

pub trait Hooks {
    /// A cross-mod client event emitted by `ClientHost::emit_mod_event(name, payload)`.
    /// `name` is an event id such as `appleskin:food_values`, `appleskin:hud_overlay` or
    /// `appleskin:tooltip_overlay`, and `payload` is a JSON object describing the event.
    /// Every mod listening to `mod_event` receives it in mod order and may append a JSON
    /// object to `response` — typically `{"cancel": true}` to suppress the draw, or changed
    /// numeric fields such as `{"nutrition": 6, "saturation_increment": 3.0}` to override
    /// a food value. Responses are merged in order by the emitter, later keys winning;
    /// non-JSON writes are ignored. Listeners should check `name` first and leave `response`
    /// untouched for events they do not handle. Client-side.
    #[hook(side = "client", contract = "listen")]
    fn mod_event(name: &str, payload: &str, response: &mut String);
}
