//! Commander Wars' Normal AI (by Robosturm, LGPL-3.0) with its standard production, ported to
//! Rust as a libaw-arena bot. Every rule it judges by (damage, luck, movement, CO powers) is
//! libaw's AWBW rules; only the decision logic is upstream's. Each decision depends only on the
//! position: nothing is kept between calls. The repo's README.md lists what changed from upstream.

extern crate alloc;

pub mod normal;

use libaw::actions::Action;

/// Not an index into any legal list: the referee counts it as a strike, so a view this bot
/// can't read shows up in the game's record instead of passing for a bot ending its turn.
pub const CANT_READ_VIEW: i32 = i32::MAX;

/// The Normal AI's next action for the player to move.
pub fn choose(s: &libaw::State) -> Action {
    normal::NormalAi::new(s).choose()
}

/// The index of the choice in libaw's legal list for this view, or -1 to end the turn.
pub fn pick_index(s: &libaw::State) -> i32 {
    let a = choose(s);
    if a == Action::EndTurn {
        return -1;
    }
    // The host's legal list is libaw's legal_actions on the same view, so the index matches.
    libaw::actions::legal_actions(s).iter().position(|l| *l == a).map_or(-1, |i| i as i32)
}

#[cfg(all(target_arch = "wasm32", feature = "export"))]
fn pick(_seat: u32) -> i32 {
    let Ok(s) = postcard::from_bytes::<libaw::State>(&arena_bot::view_bytes()) else {
        return CANT_READ_VIEW;
    };
    pick_index(&s)
}
#[cfg(all(target_arch = "wasm32", feature = "export"))]
arena_bot::bot!(pick);
