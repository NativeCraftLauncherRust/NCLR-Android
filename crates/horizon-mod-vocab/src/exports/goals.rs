pub use entity::goals::{Goal, GoalContext, GoalFlags, GoalRegistrar, RegistrarMob};
/// Wasm mod custom mob goals and their guest registry.
pub use entity::goals::{WasmGoal, WasmGoalAnswer, WasmGoalCx, WasmGoalDecl, WasmGoalOp, WasmGoalWrite, dispatch_registered_wasm_goal, wasm_goal_register_factory};
#[doc(hidden)]
pub use crate::parts::wasm_goals_for;
// hidden: the game's goal plumbing, not part of the mod surface
#[doc(hidden)]
pub use entity::goals::{GoalCxBackend, GoalRegistrarBackend};
