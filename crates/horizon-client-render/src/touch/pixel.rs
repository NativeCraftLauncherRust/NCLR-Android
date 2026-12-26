//! Movement and player-state icons used by the Bedrock texture mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Forward,
    Back,
    Left,
    Right,
    ForwardLeft,
    ForwardRight,
    BackLeft,
    BackRight,
    Jump,
    Sneak,
    Sneaking,
    Stand,
    FlyUp,
    FlyDown,
    SwimUp,
    SwimDown,
    Sprint,
}
