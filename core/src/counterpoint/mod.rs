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
//! allocation, borrowing). Upstream function names are kept in
//! snake case and named in each doc comment.

pub mod budget;
pub mod combat;
pub mod context;
pub mod plans;
pub mod snapshots;
pub mod tunables;
pub mod types;

pub use tunables::Tunables;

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

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_b;
#[cfg(test)]
mod tests_c1;
