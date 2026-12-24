//! Counterpoint: a production planner for Commander Wars' Normal AI that scores every buildable
//! unit against the enemy army (damage dealt and taken, coverage gaps, phantom next-turn buys,
//! mobility, island transport needs) and draws the build from weighted odds.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace).
//!
//! Modules: [`tunables`] (upstream's tunables file), [`types`] (snapshots, candidates, plans,
//! contexts), [`combat`] (helpers, composition, enemy analysis, damage channels, coverage, unit
//! classes, transport chances, the score and the weights), [`plans`] (the random stream, factory
//! build lists, plans, discovery, the roster, rejection, enrichment), [`snapshots`] (probes,
//! damage profiles, unit snapshots, phantom threats), [`context`] (the planning context, islands,
//! the ferry context, transport admission, capture targets), [`budget`] (floors, saving, the phase
//! allocation, borrowing), [`marginal`] (the day's baseline, the turn's projection and the
//! marginal purchase utility, TheMasterCreed's), [`select`] (scoring, ordering, selection, the phase preparation and
//! the build scan). [`choose`] is the entry point. Upstream function names are kept in
//! snake case and named in each doc comment.

pub mod budget;
pub mod combat;
pub mod context;
pub mod deployment;
pub mod marginal;
pub mod plans;
pub mod select;
pub mod snapshots;
pub mod tunables;
pub mod types;

pub use tunables::Tunables;

use crate::board::{on_map, IslandMaps};
use alloc::vec::Vec;
use libaw::actions::{is_legal, Action, Pos};
use libaw::data::UnitType;
use libaw::{PlayerId, State, Unit};

// Upstream's compiled constants that the tunables file does not set (the `X_DEFAULT` fallbacks
// are not repeated: they equal the file's values, see `tunables`).

/// `AA_TARGET_RATIO_FLOOR`.
pub const AA_TARGET_RATIO_FLOOR: f64 = 0.001;
/// `AA_SHARE_FLOOR`.
pub const AA_SHARE_FLOOR: f64 = 0.1;
/// `SURFACE_PRODUCTION_MIN_ISLAND_SHARE`.
pub const SURFACE_PRODUCTION_MIN_ISLAND_SHARE: f64 = 0.025;
/// `SURFACE_PRODUCTION_MIN_ISLAND_SIZE`.
pub const SURFACE_PRODUCTION_MIN_ISLAND_SIZE: f64 = 2.0;
/// `PHANTOM_RETAL_HP`: a phantom threat represents a fresh unit.
pub const PHANTOM_RETAL_HP: f64 = 10.0;
/// `PHANTOM_PRESENT_MIN_HP`: a dying fielded unit must not suppress its replacement threat.
pub const PHANTOM_PRESENT_MIN_HP: f64 = 5.0;
/// `GROUND_TRANSPORT_MIN_CAPPERS`: compiled, not tunable; below this the ground transport ramp
/// cannot pay for itself.
pub const GROUND_TRANSPORT_MIN_CAPPERS: f64 = 2.0;
/// `RNG_COUNTER_MULTIPLIER`.
pub const RNG_COUNTER_MULTIPLIER: u32 = 1_831_565_813;
/// `RNG_UNBIASED_ATTEMPTS`: eight redraws keep modulo bias below 1e-5.
pub const RNG_UNBIASED_ATTEMPTS: u32 = 8;
/// `RNG_LEFT_SHIFT_A`, `RNG_RIGHT_SHIFT`, `RNG_LEFT_SHIFT_B`.
pub const RNG_LEFT_SHIFT_A: u32 = 13;
pub const RNG_RIGHT_SHIFT: u32 = 17;
pub const RNG_LEFT_SHIFT_B: u32 = 5;
/// `PLANNER_UINT32_MAX`.
pub const PLANNER_UINT32_MAX: f64 = 4_294_967_295.0;
/// `PLANNER_VALUE_MAX`.
pub const PLANNER_VALUE_MAX: f64 = 2_147_483_647.0;
/// `RNG_ALGORITHM_VERSION`: rejection sampling changes every seeded sequence.
pub const RNG_ALGORITHM_VERSION: u32 = 2;

/// `_finiteNumber(value, fallback)` for a value that is already a number.
pub fn finite_number(value: f64, fallback: f64) -> f64 {
    if value.is_finite() { value } else { fallback }
}

/// `_clamp`: `Math.max(minimum, Math.min(maximum, value))`, NaN passing through as in JavaScript.
pub fn clamp(value: f64, minimum: f64, maximum: f64) -> f64 {
    if value.is_nan() || minimum.is_nan() || maximum.is_nan() {
        return f64::NAN;
    }
    minimum.max(maximum.min(value))
}

/// `_wholeCount`: a whole number at or above zero.
pub fn whole_count(value: f64) -> f64 {
    libm::floor(finite_number(value, 0.0)).max(0.0)
}

/// JavaScript's `Math.round`: halves round toward positive infinity (Rust's `round` rounds them
/// away from zero).
pub fn js_round(value: f64) -> f64 {
    let r = libm::floor(value);
    if value - r >= 0.5 { r + 1.0 } else { r }
}

/// Counterpoint's build for `me`, the player to move, as the Normal AI's `buildUnits` asks for
/// it: the first build `buildUnitSimpleProductionSystem` would execute after the day's
/// `prepareProduction` and `onNewBuildQueue`, or `None` (upstream's `false`: no build).
/// `pruned_enemies` is the enemy list after `pruneEnemies` (it orders the factories,
/// `sortClosestToEnemy`), `all_enemies` every enemy unit the view shows (`getEnemyUnits`) and
/// `enemy_buildings` the Normal AI's enemy and neutral buildings of the current pass. The
/// special phase reads every enemy and neutral building (`getSpEnemyBuildings`).
pub fn choose(s: &State, me: PlayerId, pruned_enemies: &[&Unit], all_enemies: &[&Unit], enemy_buildings: &[Pos], islands: &mut IslandMaps) -> Option<(Pos, UnitType)> {
    let t = Tunables::default();
    let row = |v: &mut Vec<Pos>| v.sort_by_key(|p| (p.1, p.0));
    let mut units: Vec<&Unit> = on_map(s).filter(|u| u.owner == me).collect();
    units.sort_by_key(|u| (u.y, u.x));
    let mut enemies: Vec<&Unit> = all_enemies.to_vec();
    enemies.sort_by_key(|u| (u.y, u.x));
    // `getSpBuildings`, row by row (upstream then shuffles it; see the README).
    let mut special_buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(me)).map(|(&p, _)| p).collect();
    row(&mut special_buildings);
    // `sortClosestToEnemy`, from the same order as the standard production system's.
    let mut buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(me)).map(|(&p, _)| p).collect();
    buildings.sort_by_key(|&p| pruned_enemies.iter().map(|e| libaw::rules::dist(p, (e.x, e.y))).min().unwrap_or(u32::MAX));
    let mut all_enemy_buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner.is_none_or(|o| !s.allied(o, me))).map(|(&p, _)| p).collect();
    row(&mut all_enemy_buildings);
    let special = select::PhaseInputs { s, me, buildings: &special_buildings, units: &units, enemy_units: &enemies, enemy_buildings: &all_enemy_buildings };
    let ordinary = select::PhaseInputs { s, me, buildings: &buildings, units: &units, enemy_units: &enemies, enemy_buildings };
    // `executeCounterpointBuild`: the build must be legal for libaw (`is_legal` answers as
    // `legal_actions(s).contains` does).
    let mut execute = |at: Pos, kind: UnitType, _cost: i64| is_legal(s, &Action::Build { at, kind });
    select::decide(&t, &special, &ordinary, islands, plans::PlannerRng::from_state(s), &mut execute).build
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_b;
#[cfg(test)]
mod tests_c1;
#[cfg(test)]
mod tests_c2;
#[cfg(test)]
mod tests_e;
