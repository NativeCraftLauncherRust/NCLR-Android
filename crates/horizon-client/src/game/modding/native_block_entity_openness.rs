//! Chest and shulker-box lid openness for a mod drawing those block entities (issue #38).

use super::Game;

impl Game<'_> {
    /// For a client mod: how far the chest or shulker box at `pos` is open this frame,
    /// interpolated to `partial`, or none for any other block.
    pub(super) fn block_entity_openness(&self, pos: [i32; 3], partial: f32) -> Option<f32> {
        let partial = if partial.is_finite() {
            partial.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let name = &self.res.facts().get(self.world.block(pos[0], pos[1], pos[2])).name;
        match openness_kind(name)? {
            Openness::Chest => Some(self.chest_lid(pos, partial)),
            Openness::Shulker => {
                let (progress, old) = self.block_anim(pos, partial).shulker;
                Some(old + partial * (progress - old))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Openness {
    Chest,
    Shulker,
}

/// The lid a block's name animates, if any: chests (trapped, ender and copper too)
/// share the chest controller, and every shulker box has its own progress.
fn openness_kind(name: &str) -> Option<Openness> {
    let path = name.split_once(':').map_or(name, |(_, path)| path);
    if path == "chest" || path.ends_with("_chest") {
        Some(Openness::Chest)
    } else if path == "shulker_box" || path.ends_with("_shulker_box") {
        Some(Openness::Shulker)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chests_and_shulker_boxes_are_told_apart() {
        assert_eq!(openness_kind("minecraft:chest"), Some(Openness::Chest));
        assert_eq!(openness_kind("minecraft:trapped_chest"), Some(Openness::Chest));
        assert_eq!(openness_kind("minecraft:ender_chest"), Some(Openness::Chest));
        assert_eq!(openness_kind("minecraft:copper_chest"), Some(Openness::Chest));
        assert_eq!(openness_kind("minecraft:shulker_box"), Some(Openness::Shulker));
        assert_eq!(
            openness_kind("minecraft:red_shulker_box"),
            Some(Openness::Shulker)
        );
        assert_eq!(openness_kind("minecraft:stone"), None);
        assert_eq!(openness_kind("mymod:chest"), Some(Openness::Chest));
        assert_eq!(openness_kind("mymod:shulker_box"), Some(Openness::Shulker));
    }
}
