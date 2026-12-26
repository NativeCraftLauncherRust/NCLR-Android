//! Collect creative tab removals separately to preserve the ABI 1 additions event.

pub trait Hooks {
    /// After additions, push one matching stack per removal from this tab and search.
    #[hook(
        side = "client",
        contract = "collect",
        out = "remove",
        neoforge = "none (creative tab removals)"
    )]
    fn remove_creative_mode_tab_contents();
}
