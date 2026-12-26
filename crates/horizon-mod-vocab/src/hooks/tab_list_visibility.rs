//! The `tab_list_visibility` hook: player list visibility override.

pub trait Hooks {
    /// Before the player list (tab list) is drawn, once per frame while a world is shown.
    /// `hud_shown` is whether the HUD is visible, `key_down` whether the player is holding
    /// the Player List key, `singleplayer` whether the current world is local, `listed` the
    /// number of listed players, `objective` whether a scoreboard objective is present, and
    /// `visible` starts at vanilla's visibility decision. Set `visible` to `true` to keep
    /// the player list always shown (for example while `hud_shown` is true and the key is
    /// not held), or `false` to hide it. Called only while playing (not on title screens).
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla Gui.renderTabList)"
    )]
    fn tab_list_visibility();
}
