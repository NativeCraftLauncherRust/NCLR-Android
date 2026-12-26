//! Separate cancellation from the ABI 1 packet observer.

pub trait Hooks {
    /// Cancel an incoming play packet after observers and before body listeners.

    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        cancellable = true,
        neoforge = "none (NeoForge has no raw play-packet receive event)"
    )]
    fn client_packet_filter();
}
