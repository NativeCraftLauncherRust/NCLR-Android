//! The `chat_history_persistence` hook: persistent chat history enablement.

pub trait Hooks {
    /// Asked once at client startup, before joining a world or server. Set `persist` to
    /// `true` to persist the local chat history across restarts in the game folder and load
    /// the previous session's messages when the client starts. Persistence keeps the text of
    /// each chat line (capped to the configured chat history capacity); command history is
    /// already persisted separately.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla ChatComponent history)"
    )]
    fn chat_history_persistence();
}
