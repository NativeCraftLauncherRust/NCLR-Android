//! The `crafting_result` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The crafting grid `grid_items`/`grid_counts` would make, asked once after the grid's
    /// contents change and before the result slot is written. Cells are row-major, 4 for an
    /// inventory's grid and 9 for a crafting table's, with `None` for an empty cell; a count
    /// belongs to a filled cell. `vanilla_recipe` is the recipe the engine matched, or empty.
    ///
    /// A mod answers with `answer_recipe` (empty keeps the engine's own answer), the result's
    /// item id in `answer_item` with its `answer_count`. The engine builds the stack and
    /// consumes the grid itself, one from every filled cell, as vanilla's crafting table does;
    /// consuming only some cells needs the take path to change and is not part of this hook
    /// yet. When two mods answer, the later one replaces the earlier one's and sees what it
    /// wrote.
    ///
    /// Server-side, and asked on no client: a client's prediction stays the engine's until the
    /// server's slot reaches it. Never asked for a grid that is not a crafting grid, and not at
    /// all when no part listens.
    #[hook(
        side = "server",
        contract = "listen",
        host = "read",
        neoforge = "none (vanilla CraftingMenu.slotChangedCraftingGrid)"
    )]
    fn crafting_result(
        player: u128,
        window: Option<i32>,
        grid_items: &mut Vec<Option<String>>,
        grid_counts: &mut Vec<u32>,
        vanilla_recipe: Option<String>,
        answer_recipe: &mut String,
        answer_item: &mut Option<String>,
        answer_count: &mut u32,
    );
}
