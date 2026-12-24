//! The marginal purchase utility (TheMasterCreed's 681d94ff): the day's baseline of the fielded
//! army and the threats, the turn's projection of what is bought, and what one more unit of a
//! candidate adds.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, fork commits 681d94ff to f8855346),
//! from `_roleCounts` to `_evaluateMarginalPurchase`.

use super::budget::PlannerState;
use super::combat::*;
use super::tunables::Tunables;
use super::types::*;
use super::{clamp, finite_number, whole_count, AA_SHARE_FLOOR, PLANNER_VALUE_MAX};
use alloc::vec::Vec;
use libaw::data::UnitType;

fn pow(a: f64, b: f64) -> f64 {
    libm::pow(a, b)
}

/// `_roleCounts(composition)`: pure indirects (the only role counted since TheMasterCreed's
/// f8855346), at most `PLANNER_VALUE_MAX`.
pub fn role_counts(composition: &[CompositionEntry]) -> RoleCounts {
    let mut roles = RoleCounts::default();
    for unit in composition {
        if is_pure_indirect(unit) {
            roles.indirect += whole_count(unit.count);
        }
    }
    roles.indirect = PLANNER_VALUE_MAX.min(roles.indirect);
    roles
}

/// `_fieldedCountRecords(composition)`: own units per type, sorted by id, at most
/// `MAX_DYNAMIC_BASELINE_COUNTS`.
pub fn fielded_count_records(t: &Tunables, composition: &[CompositionEntry]) -> Vec<(UnitType, f64)> {
    let mut records: Vec<(UnitType, f64)> = Vec::new();
    for unit in composition {
        let count = whole_count(unit.count);
        match records.iter_mut().find(|r| r.0 == unit.id) {
            Some(r) => r.1 += count,
            None => records.push((unit.id, count)),
        }
    }
    for r in records.iter_mut() {
        r.1 = PLANNER_VALUE_MAX.min(r.1);
    }
    records.sort_by(|l, r| threat_key_cmp(l.0, r.0));
    records.truncate(t.dynamic_baseline_counts_limit());
    records
}

/// `_airThreatNeed(enemyComposition)`: the HP of the enemy's air threats (capturers soft-capped)
/// times `COVERAGE_DAMAGE_SCALE`.
pub fn air_threat_need(t: &Tunables, enemy_composition: &[CompositionEntry]) -> f64 {
    let mut need = 0.0;
    for enemy in enemy_composition {
        if !is_air_threat(enemy) {
            continue;
        }
        let mut hp = enemy.hp_sum.max(0.0);
        if enemy.can_capture {
            hp = softcap_capper_hp(t, hp);
        }
        need += hp * t.coverage_damage_scale;
    }
    need
}

/// `_ensureDynamicBaseline(state, context)`: the day's first context sets the baseline.
pub fn ensure_dynamic_baseline(t: &Tunables, state: &mut PlannerState, context: &PlanningContext) {
    if state.dynamic_baseline.is_some() {
        return;
    }
    let threats = context
        .static_threats
        .iter()
        .map(|threat| StaticThreatRecord {
            id: threat.id,
            need: clamp(finite_number(threat.need, 0.0), 0.0, PLANNER_VALUE_MAX),
            base_coverage: clamp(finite_number(threat.base_coverage, 0.0), 0.0, PLANNER_VALUE_MAX),
            is_air_threat: threat.is_air_threat,
        })
        .collect();
    state.dynamic_baseline = Some(DynamicBaseline {
        fielded_counts: fielded_count_records(t, &context.own_composition),
        fielded_roles: role_counts(&context.own_composition),
        threats,
        base_air_coverage: clamp(finite_number(context.own_air_coverage, 0.0), 0.0, PLANNER_VALUE_MAX),
        air_need: clamp(air_threat_need(t, &context.enemy_composition), 0.0, PLANNER_VALUE_MAX),
        attack_air_share: clamp(context.threat_profile.attack_air_share, 0.0, 1.0),
        tank_ferry_tanks: PLANNER_VALUE_MAX.min(whole_count(context.tank_ferry_stats.tanks)),
        tank_ferry_capacity: PLANNER_VALUE_MAX.min(whole_count(context.tank_ferry_stats.capacity)),
    });
}

/// `_projectedTurnContext`'s object: the baseline plus the turn's executed builds.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTurn<'a> {
    pub baseline: &'a DynamicBaseline,
    pub counts_by_id: UnitTable,
    pub built_this_turn_by_id: UnitTable,
    pub role_counts: RoleCounts,
    /// `completedBuildCounts`: anti-air and indirects bought this turn (f8855346).
    pub completed_build_counts: CompletedBuildCounts,
    pub coverage_by_threat: Vec<f64>,
    pub air_coverage: f64,
    /// `tankFerryCapacity`: the baseline's plus the tank ferries bought.
    pub tank_ferry_capacity: f64,
}

/// `completedBuildCounts`' `{ groundAA, indirect }`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CompletedBuildCounts {
    pub ground_aa: f64,
    pub indirect: f64,
}

/// `_applyCandidateProjection(projected, candidate)`: counts one more of the candidate (as an
/// indirect and toward the anti-air target where it counts), its coverage of each threat of its
/// profile, its anti-air coverage, and a tank ferry's capacity.
pub fn apply_candidate_projection(projected: &mut ProjectedTurn, candidate: &Candidate) {
    let id = candidate.id as usize;
    projected.counts_by_id[id] += 1.0;
    projected.built_this_turn_by_id[id] += 1.0;
    if candidate.is_indirect {
        projected.role_counts.indirect += 1.0;
        projected.completed_build_counts.indirect += 1.0;
    }
    if candidate.counts_toward_aa_target {
        projected.completed_build_counts.ground_aa += 1.0;
    }
    for coverage in &candidate.coverage_profile {
        if coverage.threat_index < projected.coverage_by_threat.len() {
            projected.coverage_by_threat[coverage.threat_index] += coverage.coverage_delta;
        }
    }
    projected.air_coverage += candidate.air_coverage_delta;
    if candidate.is_ground_ferry && candidate.can_transport_tank {
        projected.tank_ferry_capacity = PLANNER_VALUE_MAX.min(projected.tank_ferry_capacity + candidate.ferry_capacity);
    }
}

/// `_projectedTurnContext(state)`: the baseline with every executed build of the day applied.
pub fn projected_turn_context<'a>(baseline: &'a DynamicBaseline, plans: &[Plan]) -> ProjectedTurn<'a> {
    let mut counts_by_id = ZERO_TABLE;
    for &(id, count) in &baseline.fielded_counts {
        counts_by_id[id as usize] = count;
    }
    let mut projected = ProjectedTurn {
        baseline,
        counts_by_id,
        built_this_turn_by_id: ZERO_TABLE,
        role_counts: baseline.fielded_roles,
        completed_build_counts: CompletedBuildCounts::default(),
        coverage_by_threat: baseline.threats.iter().map(|t| t.base_coverage).collect(),
        air_coverage: baseline.base_air_coverage,
        tank_ferry_capacity: baseline.tank_ferry_capacity,
    };
    for plan in plans {
        let Some(selected) = plan.selected.filter(|&s| plan.executed && s < plan.candidates.len()) else { continue };
        apply_candidate_projection(&mut projected, &plan.candidates[selected]);
    }
    projected
}

/// `_projectedWithCandidate(projected, candidate)`: a copy with the candidate applied.
pub fn projected_with_candidate<'a>(projected: &ProjectedTurn<'a>, candidate: &Candidate) -> ProjectedTurn<'a> {
    let mut copy = projected.clone();
    apply_candidate_projection(&mut copy, candidate);
    copy
}

/// `_projectedCombatScore(candidate, projected)` (TheMasterCreed's f8855346): the candidate's
/// static score rebuilt from its offense profile, each contribution scaled by the coverage gap
/// factor of its threat against the projected coverage (phantoms count once, the best of them),
/// summed by `TOP_N_WEIGHTS`, less the static defense, through the static factor; the base combat
/// score when the profile has nothing.
pub fn projected_combat_score(t: &Tunables, candidate: &Candidate, projected: &ProjectedTurn) -> f64 {
    let baseline = projected.baseline;
    let mut offense_contributions: Vec<f64> = Vec::new();
    let mut best_phantom_contribution: f64 = 0.0;
    for profile in &candidate.offense_profile {
        if profile.threat_index >= baseline.threats.len() {
            continue;
        }
        let contribution = profile.offensive_contribution.max(0.0) * coverage_gap_factor(t, projected.coverage_by_threat[profile.threat_index], baseline.threats[profile.threat_index].need, candidate.strategic_value as f64);
        if profile.phantom {
            best_phantom_contribution = best_phantom_contribution.max(contribution);
        } else {
            offense_contributions.push(contribution);
        }
    }
    if best_phantom_contribution > 0.0 {
        offense_contributions.push(best_phantom_contribution);
    }
    if offense_contributions.is_empty() {
        return finite_number(candidate.base_combat_score, 0.0);
    }
    let offense_score = sum_top_n(&offense_contributions, &t.top_n_weights);
    t.flip_factor(combat_score_from_components(offense_score, candidate.static_defense_score, candidate.static_raw_defense_score), candidate.static_combat_factor)
}

/// `_purchaseUtility(adjustedCombatScore, liveCost, candidate)`: a score that is not positive is
/// its own utility (TheMasterCreed's f8855346); else its efficiency per value unit (live cost,
/// else the candidate's cost, else its value) to `SCORE_EFFICIENCY_EXPONENT`, times value units
/// to `SCORE_VALUE_EXPONENT`, at most `PLANNER_VALUE_MAX`.
pub fn purchase_utility(t: &Tunables, adjusted_combat_score: f64, live_cost: f64, candidate: &Candidate) -> f64 {
    let score = finite_number(adjusted_combat_score, 0.0);
    if score <= 0.0 {
        return score;
    }
    let mut transaction_cost = finite_number(live_cost, -1.0);
    if transaction_cost < 0.0 {
        transaction_cost = candidate.transaction_cost as f64;
    }
    if transaction_cost < 0.0 {
        transaction_cost = strategic_value(candidate);
    }
    utility_for_cost(t, score, transaction_cost)
}

/// `_purchaseUtility`'s formula for a positive score once the cost is known.
fn utility_for_cost(t: &Tunables, score: f64, transaction_cost: f64) -> f64 {
    let value_units = (transaction_cost / t.cost_scale).max(1.0);
    let magnitude = pow(score / value_units, t.score_efficiency_exponent) * pow(value_units, t.score_value_exponent);
    clamp(magnitude, 0.0, PLANNER_VALUE_MAX)
}

/// `_evaluateMarginalPurchase`'s result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarginalPurchase {
    pub adjusted_combat_score: f64,
    pub purchase_utility: f64,
}

/// `_evaluateMarginalPurchase(candidate, plan, projectedContext, liveCost)`: the candidate's
/// projected combat score (f8855346) adjusted, each through `_flipFactor`: a ground ferry by
/// `ISLAND_TANK_FERRY_DEMAND_BOOST` while tanks outnumber the projected ferry capacity and by
/// `ISLAND_TRANSPORT_DIVERSITY ^ copies`, anything else by `UNIT_DIVERSITY_FACTOR ^ fielded
/// copies`; copies bought this turn (`SAME_TURN_DUPLICATE_FACTOR ^ n`, not for day 1 cappers,
/// urgent ferries or a forced capper build), the anti-air shortfall (anti-air specialists),
/// indirect stacking and saturation, indirects past `INDIRECT_ROLE_FREE_COUNT` counting this one,
/// and deployment time (else intrinsic mobility); and its purchase utility.
pub fn evaluate_marginal_purchase(t: &Tunables, candidate: &Candidate, plan: Option<&Plan>, projected: &ProjectedTurn, live_cost: f64) -> MarginalPurchase {
    let baseline = projected.baseline;
    let built_copies = projected.built_this_turn_by_id[candidate.id as usize];
    let total_copies = projected.counts_by_id[candidate.id as usize];
    let fielded_copies = (total_copies - built_copies).max(0.0);
    let mut adjusted = projected_combat_score(t, candidate, projected);
    if candidate.is_ground_ferry {
        if candidate.can_transport_tank && baseline.tank_ferry_tanks > projected.tank_ferry_capacity {
            adjusted = t.flip_factor(adjusted, t.island_tank_ferry_demand_boost);
        }
        if total_copies > 0.0 {
            adjusted = t.flip_factor(adjusted, pow(t.island_transport_diversity, total_copies));
        }
    } else if fielded_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.unit_diversity_factor, fielded_copies));
    }
    let duplicate_exempt = candidate.turn_one_priority || candidate.urgent_ferry || (plan.is_some_and(|p| p.forced_build) && candidate.can_capture);
    if !duplicate_exempt && built_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.same_turn_duplicate_factor, built_copies));
    }
    if candidate.is_aa_specialist && baseline.air_need > 0.0 {
        let air_shortfall = clamp(1.0 - projected.air_coverage / baseline.air_need, 0.0, 1.0);
        if air_shortfall > 0.0 {
            adjusted = t.flip_factor(adjusted, t.aa_coverage_boost_max.min(1.0 + t.aa_coverage_urgency * air_shortfall / AA_SHARE_FLOOR.max(baseline.attack_air_share)));
        }
    }
    if candidate.indirect_stacked && total_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.indirect_stack_penalty, total_copies));
        let surplus_copies = total_copies - t.indirect_saturation_free_count;
        if surplus_copies > 0.0 {
            adjusted -= t.indirect_saturation_cost_weight * surplus_copies * (candidate.strategic_value as f64 / t.cost_scale).max(1.0);
        }
    }
    if candidate.is_indirect {
        let excess_indirects = (projected.role_counts.indirect + 1.0 - t.indirect_role_free_count).max(0.0);
        if excess_indirects > 0.0 {
            adjusted = t.flip_factor(adjusted, pow(t.indirect_role_stack_factor, excess_indirects));
        }
    }
    // Known deployment time replaces intrinsic mobility (TheMasterCreed's 29a2ba88).
    adjusted = t.flip_factor(adjusted, super::deployment::deployment_factor(t, candidate));
    adjusted = clamp(finite_number(adjusted, 0.0), -PLANNER_VALUE_MAX, PLANNER_VALUE_MAX);
    MarginalPurchase { adjusted_combat_score: adjusted, purchase_utility: purchase_utility(t, adjusted, live_cost, candidate) }
}

/// `_candidateUtility(candidate, plan, projected, liveCost)`: the marginal purchase utility,
/// clamped (TheMasterCreed's e7ace903).
pub fn candidate_utility(t: &Tunables, candidate: &Candidate, plan: Option<&Plan>, projected: &ProjectedTurn, live_cost: f64) -> f64 {
    let evaluated = evaluate_marginal_purchase(t, candidate, plan, projected, live_cost);
    clamp(finite_number(evaluated.purchase_utility, 0.0), -PLANNER_VALUE_MAX, PLANNER_VALUE_MAX)
}
