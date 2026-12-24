//! The marginal purchase utility (TheMasterCreed's 681d94ff): the day's baseline of the fielded
//! army and the threats, the turn's projection of what is bought, and what one more unit of a
//! candidate adds.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, fork commit 681d94ff), from
//! `_roleCounts` to `_evaluateMarginalPurchase`.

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

/// `_roleCounts(composition)`: units per role, each at most `PLANNER_VALUE_MAX`.
pub fn role_counts(t: &Tunables, composition: &[CompositionEntry]) -> RoleCounts {
    let mut roles = RoleCounts::default();
    for unit in composition {
        let count = whole_count(unit.count);
        if is_pure_indirect(unit) {
            roles.indirect += count;
        }
        if counts_as_anti_air(t, unit) {
            roles.anti_air += count;
        }
        if has_direct_channel(unit) && has_attack_capability(unit) {
            roles.direct_combat += count;
        }
        if unit.can_capture {
            roles.capture += count;
        }
        if unit.is_transporter {
            roles.transport += count;
        }
    }
    for role in [&mut roles.indirect, &mut roles.anti_air, &mut roles.direct_combat, &mut roles.capture, &mut roles.transport] {
        *role = PLANNER_VALUE_MAX.min(*role);
    }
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
        fielded_roles: role_counts(t, &context.own_composition),
        threats,
        base_air_coverage: clamp(finite_number(context.own_air_coverage, 0.0), 0.0, PLANNER_VALUE_MAX),
        air_need: clamp(air_threat_need(t, &context.enemy_composition), 0.0, PLANNER_VALUE_MAX),
        attack_air_share: clamp(context.threat_profile.attack_air_share, 0.0, 1.0),
    });
}

/// `_projectedTurnContext`'s object: the baseline plus the turn's executed builds.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTurn<'a> {
    pub baseline: &'a DynamicBaseline,
    pub counts_by_id: UnitTable,
    pub built_this_turn_by_id: UnitTable,
    pub role_counts: RoleCounts,
    pub built_roles_this_turn: RoleCounts,
    pub coverage_by_threat: Vec<f64>,
    pub air_coverage: f64,
}

/// `_applyCandidateProjection(projected, candidate)`: counts one more of the candidate, its roles,
/// its coverage of each threat of its profile, and its anti-air coverage.
pub fn apply_candidate_projection(projected: &mut ProjectedTurn, candidate: &Candidate) {
    let id = candidate.id as usize;
    projected.counts_by_id[id] += 1.0;
    projected.built_this_turn_by_id[id] += 1.0;
    let (roles, built) = (&mut projected.role_counts, &mut projected.built_roles_this_turn);
    if candidate.is_indirect {
        roles.indirect += 1.0;
        built.indirect += 1.0;
    }
    if candidate.is_aa {
        roles.anti_air += 1.0;
        built.anti_air += 1.0;
    }
    if candidate.is_direct_combat {
        roles.direct_combat += 1.0;
        built.direct_combat += 1.0;
    }
    if candidate.can_capture {
        roles.capture += 1.0;
        built.capture += 1.0;
    }
    if candidate.is_transporter {
        roles.transport += 1.0;
        built.transport += 1.0;
    }
    for coverage in &candidate.coverage_profile {
        if coverage.threat_index < projected.coverage_by_threat.len() {
            projected.coverage_by_threat[coverage.threat_index] += coverage.coverage_delta;
        }
    }
    projected.air_coverage += candidate.air_coverage_delta;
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
        built_roles_this_turn: RoleCounts::default(),
        coverage_by_threat: baseline.threats.iter().map(|t| t.base_coverage).collect(),
        air_coverage: baseline.base_air_coverage,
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

/// `_baselineUnitCount(baseline, unitId)`.
pub fn baseline_unit_count(baseline: &DynamicBaseline, id: UnitType) -> f64 {
    baseline.fielded_counts.iter().find(|r| r.0 == id).map_or(0.0, |r| r.1)
}

/// `_projectedCoverageFactor(candidate, projected)`: the coverage gap factor of each threat of
/// the candidate's profile against the projected coverage, averaged by static weight; 1 without
/// any.
pub fn projected_coverage_factor(t: &Tunables, candidate: &Candidate, projected: &ProjectedTurn) -> f64 {
    let baseline = projected.baseline;
    let mut weighted = 0.0;
    let mut total_weight = 0.0;
    for profile in &candidate.coverage_profile {
        if profile.threat_index >= baseline.threats.len() {
            continue;
        }
        let weight = profile.static_weight.max(0.0);
        weighted += weight * coverage_gap_factor(t, projected.coverage_by_threat[profile.threat_index], baseline.threats[profile.threat_index].need, candidate.strategic_value as f64);
        total_weight += weight;
    }
    if total_weight > 0.0 { weighted / total_weight } else { 1.0 }
}

/// `_purchaseUtility(adjustedCombatScore, liveCost, candidate)`: the score's efficiency per value
/// unit (live cost, else the candidate's cost, else its value) to `SCORE_EFFICIENCY_EXPONENT`,
/// times value units to `SCORE_VALUE_EXPONENT`, with the score's sign; clamped.
pub fn purchase_utility(t: &Tunables, adjusted_combat_score: f64, live_cost: f64, candidate: &Candidate) -> f64 {
    let score = finite_number(adjusted_combat_score, 0.0);
    if score == 0.0 {
        return 0.0;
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

/// `_purchaseUtility`'s formula once the cost is known.
pub fn utility_for_cost(t: &Tunables, score: f64, transaction_cost: f64) -> f64 {
    if score == 0.0 {
        return 0.0;
    }
    let value_units = (transaction_cost / t.cost_scale).max(1.0);
    let magnitude = pow(score.abs() / value_units, t.score_efficiency_exponent) * pow(value_units, t.score_value_exponent);
    clamp(if score > 0.0 { magnitude } else { -magnitude }, -PLANNER_VALUE_MAX, PLANNER_VALUE_MAX)
}

/// `_evaluateMarginalPurchase`'s result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarginalPurchase {
    pub adjusted_combat_score: f64,
    pub purchase_utility: f64,
}

/// `_evaluateMarginalPurchase(candidate, plan, projectedContext, liveCost)`: the candidate's base
/// combat score adjusted, each through `_flipFactor`, for fielded copies
/// (`UNIT_DIVERSITY_FACTOR ^ n`), copies bought this turn (`SAME_TURN_DUPLICATE_FACTOR ^ n`, not
/// for a forced capper build), the projected coverage gap, the anti-air shortfall, indirect
/// stacking and saturation, indirects past `INDIRECT_ROLE_FREE_COUNT`, and deployment time (else intrinsic
/// mobility);
/// and its purchase utility.
pub fn evaluate_marginal_purchase(t: &Tunables, candidate: &Candidate, plan: Option<&Plan>, projected: &ProjectedTurn, live_cost: f64) -> MarginalPurchase {
    let baseline = projected.baseline;
    let fielded_copies = baseline_unit_count(baseline, candidate.id);
    let built_copies = projected.built_this_turn_by_id[candidate.id as usize];
    let mut adjusted = finite_number(candidate.base_combat_score, 0.0);
    if fielded_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.unit_diversity_factor, fielded_copies));
    }
    let duplicate_exempt = candidate.turn_one_priority || candidate.urgent_ferry || (plan.is_some_and(|p| p.forced_build) && candidate.can_capture);
    if !duplicate_exempt && built_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.same_turn_duplicate_factor, built_copies));
    }
    adjusted = t.flip_factor(adjusted, projected_coverage_factor(t, candidate, projected));
    if candidate.is_aa && baseline.air_need > 0.0 {
        let air_shortfall = clamp(1.0 - projected.air_coverage / baseline.air_need, 0.0, 1.0);
        if air_shortfall > 0.0 {
            adjusted = t.flip_factor(adjusted, t.aa_coverage_boost_max.min(1.0 + t.aa_coverage_urgency * air_shortfall / AA_SHARE_FLOOR.max(baseline.attack_air_share)));
        }
    }
    let total_copies = fielded_copies + built_copies;
    if candidate.indirect_stacked && total_copies > 0.0 {
        adjusted = t.flip_factor(adjusted, pow(t.indirect_stack_penalty, total_copies));
        let surplus_copies = total_copies - t.indirect_saturation_free_count;
        if surplus_copies > 0.0 {
            adjusted -= t.indirect_saturation_cost_weight * surplus_copies * (candidate.strategic_value as f64 / t.cost_scale).max(1.0);
        }
    }
    if candidate.is_indirect {
        let excess_indirects = (projected.role_counts.indirect - t.indirect_role_free_count).max(0.0);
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
