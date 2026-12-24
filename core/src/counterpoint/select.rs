//! Scoring, ordering and selection: the order scores, the turn's anti-air and indirect targets,
//! each plan's weighted build order, the strategic holds, the pick per plan, the phase
//! preparation (`_preparePlans`) and the build scan (`buildUnitSimpleProductionSystem`), which
//! yields the build.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 5961-7589
//! (`_countCompletedBuilds` and `_turnSaturatedSkipped` are in `budget`).
//!
//! Upstream prepares the day's plans once (`prepareProduction`, `onNewBuildQueue`), saves them
//! in a game variable and walks them on every build call. A bot here keeps nothing between
//! decisions, so each decision prepares both phases from the board and then runs the scan once;
//! the first build the scan would execute is the decision. The state's persistence (saving,
//! loading, the serialized-length checks of `_plannerSelectionFits`) is dropped; the scan's
//! "did the state change" test compares the state itself.

use super::budget::*;
use super::combat::*;
use super::context::{admit_transports, planning_context, PlanningInputs};
use super::deployment::{estimate_candidate_deployment, DeploymentSystem};
use super::marginal::*;
use super::plans::*;
use super::tunables::Tunables;
use super::types::*;
use super::{clamp, finite_number, js_round, whole_count, AA_TARGET_RATIO_FLOOR, PLANNER_VALUE_MAX};
use crate::board::IslandMaps;
use alloc::vec::Vec;
use core::cmp::Ordering;
use libaw::actions::Pos;
use libaw::data::UnitType;
use libaw::{PlayerId, State, Unit};

// ----- scoring -----

/// `_setCandidateStaticScore(candidate, context)` (`_setCandidateOrderScore` before
/// TheMasterCreed's f8855346, which dropped the order score): the candidate's static combat
/// evaluation, its score and components (`baseCombatScore`, `staticDefenseScore`,
/// `staticRawDefenseScore`, `staticCombatFactor`), its offense and coverage profiles and its
/// anti-air coverage.
pub fn set_candidate_static_score(t: &Tunables, candidate: &mut Candidate, context: &PlanningContext) {
    let score_context = context.score_context();
    // `_evaluateStaticCombat(undefined, ...)` is empty (every scored candidate has its snapshot).
    let evaluation = match candidate.score_data.as_ref() {
        Some(data) => evaluate_static_combat(t, data, &context.enemy_composition, &score_context),
        None => StaticEvaluation::default(),
    };
    candidate.base_combat_score = clamp(finite_number(evaluation.base_combat_score, 0.0), -PLANNER_VALUE_MAX, PLANNER_VALUE_MAX);
    candidate.static_defense_score = clamp(finite_number(evaluation.static_defense_score, 0.0), 0.0, PLANNER_VALUE_MAX);
    candidate.static_raw_defense_score = clamp(finite_number(evaluation.static_raw_defense_score, 0.0), 0.0, PLANNER_VALUE_MAX);
    candidate.static_combat_factor = t.safe_factor(evaluation.static_combat_factor);
    candidate.offense_profile = compact_offense_profile(t, &evaluation, &context.static_threat_indexes);
    candidate.coverage_profile = compact_coverage_profile(t, &evaluation, &context.static_threat_indexes);
    candidate.air_coverage_delta = clamp(finite_number(evaluation.air_coverage_delta, 0.0), 0.0, PLANNER_VALUE_MAX);
}

/// `_scorePlanCandidates(plans, context, turn, projected)`: sets the context's mobility reference
/// (the median movement of every candidate's snapshot, TheMasterCreed's 681d94ff); marks each
/// live candidate's anti-air roles, indirects, tank ferries and island ground ferries with their
/// capacity, day 1's priority cappers and urgent ferry hulls (e7ace903), indirect stacking and
/// intrinsic mobility; sets its static score (day 1's cappers excepted) and estimates its
/// deployment time (29a2ba88; `deployment` is upstream's `deploymentSystem`). If the deployment
/// query budget ran out, no candidate keeps an estimate (f8855346), so every candidate is valued
/// alike; then each gets its marginal purchase utility against the turn's projection.
pub fn score_plan_candidates(t: &Tunables, plans: &mut [Plan], context: &mut PlanningContext, turn: i64, projected: &ProjectedTurn, deployment: Option<&DeploymentSystem>) {
    let scoring: Vec<&UnitSnapshot> = plans.iter().flat_map(|p| p.candidates.iter()).filter_map(|c| c.score_data.as_ref()).collect();
    context.mobility_reference = median_movement(&scoring);
    context.deployment_budget_exhausted = false;
    let mut evaluated: Vec<(usize, usize)> = Vec::new();
    for plan_index in 0..plans.len() {
        let ferry_dock = context.ferry.urgent && context.ferry.plans.contains(&plans[plan_index].key);
        for index in 0..plans[plan_index].candidates.len() {
            if candidate_rejected(&plans[plan_index], index) {
                continue;
            }
            let candidate = &mut plans[plan_index].candidates[index];
            let data = candidate.score_data.as_ref();
            candidate.is_aa_specialist = data.is_some_and(|d| is_aa_specialist(t, d));
            candidate.counts_toward_aa_target = data.is_some_and(|d| counts_as_anti_air(t, d));
            candidate.is_indirect = data.is_some_and(is_pure_indirect);
            candidate.can_transport_tank = data.is_some_and(is_tank_capable_transport);
            candidate.is_ground_ferry = data.is_some() && context.island_mode && candidate.is_transporter && read_flag(&context.ground_carriers, candidate.id);
            candidate.ferry_capacity = match data {
                Some(d) if candidate.is_ground_ferry && candidate.can_transport_tank => whole_count(d.loading_place).max(1.0),
                _ => 0.0,
            };
            candidate.turn_one_priority = turn <= 1 && t.turn1_force_cappers && candidate.can_capture;
            candidate.urgent_ferry = ferry_dock && candidate.is_transporter && context.ferry.needed.get(candidate.domain) && read_flag(&context.ground_carriers, candidate.id);
            let movement = data.map_or(0.0, |d| d.movement.max(0.0));
            candidate.indirect_stacked = candidate.is_indirect && context.indirect_range_deltas[candidate.id as usize] < 1.0;
            let mobility_movement = if candidate.domain == Domain::Air { movement * t.mobility_air_reach_bonus } else { movement };
            candidate.intrinsic_mobility_factor = intrinsic_mobility_factor(t, mobility_movement, context.mobility_reference);
            if !(turn <= 1 && candidate.can_capture) {
                set_candidate_static_score(t, candidate, context);
            }
            let factory = (plans[plan_index].x, plans[plan_index].y);
            estimate_candidate_deployment(t, deployment, &mut plans[plan_index].candidates[index], factory, context);
            evaluated.push((plan_index, index));
        }
    }
    if context.deployment_budget_exhausted {
        for &(plan_index, index) in &evaluated {
            let candidate = &mut plans[plan_index].candidates[index];
            candidate.deployment_turns = 0.0;
            candidate.deployment_known = false;
            candidate.deployment_unreachable = false;
        }
    }
    for &(plan_index, index) in &evaluated {
        let candidate = &plans[plan_index].candidates[index];
        let marginal = evaluate_marginal_purchase(t, candidate, Some(&plans[plan_index]), projected, candidate.transaction_cost as f64);
        plans[plan_index].candidates[index].purchase_utility = clamp(finite_number(marginal.purchase_utility, 0.0), -PLANNER_VALUE_MAX, PLANNER_VALUE_MAX);
    }
}

/// `_enemyAirThreatCount(enemyComposition)`.
pub fn enemy_air_threat_count(enemy_composition: &[CompositionEntry]) -> f64 {
    enemy_composition.iter().filter(|e| is_air_threat(*e)).map(|e| e.count.max(0.0)).sum()
}

/// `_ownGroundAACount(ownComposition)`.
pub fn own_ground_aa_count(t: &Tunables, own_composition: &[CompositionEntry]) -> f64 {
    own_composition.iter().filter(|o| counts_as_anti_air(t, *o)).map(|o| o.count.max(0.0)).sum()
}

/// `_computeTurnTargets(context)`: anti-air still wanted against the enemy's air (net of what is
/// fielded; -1 = uncapped when the enemy has none) and indirects left under `MAX_INDIRECT_UNITS`.
pub fn compute_turn_targets(t: &Tunables, context: &PlanningContext) -> TurnTargets {
    let air_units = enemy_air_threat_count(&context.enemy_composition);
    let ratio = AA_TARGET_RATIO_FLOOR.max(t.aa_enemy_air_per_unit);
    let mut aa_per_turn = -1.0;
    if air_units > 0.0 {
        aa_per_turn = (1.0f64.max(js_round(air_units / ratio)) - own_ground_aa_count(t, &context.own_composition)).max(0.0);
    }
    let cap = t.max_indirect_units;
    let indirect_exempt = t.max_indirect_ignore_indirect_co && context.indirect_co;
    let indirect_remaining = if !(cap >= 0.0) || indirect_exempt { -1.0 } else { (cap - context.fielded_indirects).max(0.0) };
    TurnTargets { aa_per_turn, indirect_remaining }
}

// ----- ordering -----

/// `ORDER_MODE_*`: how `_weightedCandidateOrder` weighs a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderMode {
    /// `ORDER_MODE_INVERSE`: cheap first (`_inverseCostWeights`).
    Inverse,
    /// `ORDER_MODE_DAMAGE`: by net damage (`_netDamageWeights`).
    Damage,
    /// Any other mode: by cost (`_costWeights`).
    Cost,
}

/// `_weightedCandidateOrder(candidates, mode, state, context, turn)`: draws the pool (candidate
/// indexes into `plan.candidates`) one by one, each by weighted odds over what is left.
pub fn weighted_candidate_order(t: &Tunables, plan: &Plan, candidates: &[usize], mode: OrderMode, rng: &mut PlannerRng, context: &PlanningContext, turn: i64) -> Vec<usize> {
    let mut remaining: Vec<usize> = candidates.to_vec();
    let mut order: Vec<usize> = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let score_candidates: Vec<&UnitSnapshot> = remaining.iter().map(|&i| plan.candidates[i].score_data.as_ref().expect("pooled candidates are enriched")).collect();
        let normalized = match mode {
            OrderMode::Inverse => inverse_cost_weights(t, &score_candidates, turn as f64),
            // The plan candidates themselves since TheMasterCreed's 047e10cd: their order scores.
            OrderMode::Damage => {
                let remaining_candidates: Vec<&Candidate> = remaining.iter().map(|&i| &plan.candidates[i]).collect();
                net_damage_weights(t, &remaining_candidates, &context.enemy_composition, &mut context.score_context())
            }
            OrderMode::Cost => cost_weights(t, &score_candidates),
        };
        let roll = rng.next_planner_roll(t, normalized.total as f64);
        let pick = match pick_weighted_index(t, &normalized, roll as f64) {
            Some(i) if i < remaining.len() => i,
            _ => 0,
        };
        order.push(remaining.remove(pick));
    }
    order
}

/// `_appendCandidateIndexes(target, seen, candidates)`: appends each candidate's `planIndex` once.
pub fn append_candidate_indexes(target: &mut Vec<usize>, seen: &mut Vec<bool>, candidates: &[usize]) {
    for &index in candidates {
        if !seen[index] {
            seen[index] = true;
            target.push(index);
        }
    }
}

/// `_candidateValueSort(left, right)`: by strategic value, then id (upstream's id strings), then
/// ordinal.
pub fn candidate_value_sort(left: &Candidate, right: &Candidate) -> Ordering {
    if left.strategic_value != right.strategic_value {
        return left.strategic_value.cmp(&right.strategic_value);
    }
    if left.id != right.id {
        return cw_id(left.id).cmp(cw_id(right.id));
    }
    left.ordinal.cmp(&right.ordinal)
}

/// `_openingCandidatePool(candidates, context, turn)`: on day 1 (with `TURN1_FORCE_CAPPERS` and
/// capper builds allowed) only cappers and, on island maps, ferries; the whole pool if none.
pub fn opening_candidate_pool(t: &Tunables, plan: &Plan, candidates: Vec<usize>, context: &PlanningContext, turn: i64) -> Vec<usize> {
    if turn > 1 || !t.turn1_force_cappers || !t.capper_builds_allowed() {
        return candidates;
    }
    let opening: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&i| {
            let c = &plan.candidates[i];
            c.can_capture || (context.island_mode && c.is_transporter && read_flag(&context.ground_carriers, c.id))
        })
        .collect();
    if opening.is_empty() { candidates } else { opening }
}

const ORDER_DOMAINS: [Domain; 4] = [Domain::Ground, Domain::Air, Domain::Naval, Domain::Hover];

/// `_planCandidateOrder(plan, state, context, turn)`: rejects unscored candidates (and pure
/// indirects when indirects are banned or capped), pools the rest by domain (ferries apart,
/// admitted by `_admitTransports`), rolls whether cappers go first, and orders the
/// plan: the first pool by weighted odds, then the second, then cappers and the rest cheapest
/// first. A wanted ferry is moved to the front (`_ferryFirstOrder`).
pub fn plan_candidate_order(t: &Tunables, plan: &mut Plan, rng: &mut PlannerRng, context: &PlanningContext, turn: i64) {
    let mut combat: [Vec<usize>; 4] = Default::default();
    let mut transport: [Vec<usize>; 4] = Default::default();
    let mut fallback_pool: Vec<usize> = Vec::new();
    let indirects_blocked = context.ban_indirects || indirect_cap_blocks(t, context);
    for candidate_index in 0..plan.candidates.len() {
        if candidate_rejected(plan, candidate_index) {
            continue;
        }
        let candidate = &plan.candidates[candidate_index];
        let unusable = match candidate.score_data.as_ref() {
            None => true,
            Some(data) => indirects_blocked && is_pure_indirect(data),
        };
        if unusable {
            reject_candidate(t, plan, candidate_index);
            continue;
        }
        let Some(pool) = ORDER_DOMAINS.iter().position(|&d| d == candidate.domain) else {
            fallback_pool.push(candidate_index);
            continue;
        };
        // Only ferries belong in the transport pool; any other transporter is a warship here.
        if candidate.is_transporter && read_flag(&context.ground_carriers, candidate.id) {
            transport[pool].push(candidate_index);
        } else {
            combat[pool].push(candidate_index);
        }
    }

    let mut available = opening_candidate_pool(t, plan, fallback_pool, context, turn);
    for (pool, &domain) in ORDER_DOMAINS.iter().enumerate() {
        let mut domain_pool = combat[pool].clone();
        if !transport[pool].is_empty() && admit_transports(t, context, rng, domain, turn as f64) {
            domain_pool.extend_from_slice(&transport[pool]);
        }
        let domain_pool = opening_candidate_pool(t, plan, domain_pool, context, turn);
        available.extend(domain_pool);
    }

    let mut cappers: Vec<usize> = Vec::new();
    let mut non_cappers: Vec<usize> = Vec::new();
    for &entry in &available {
        let candidate = &plan.candidates[entry];
        if candidate.can_capture {
            cappers.push(entry);
        } else if candidate.is_transporter
            || candidate.score_data.as_ref().is_some_and(|d| unit_has_offense_vs(d, &context.enemy_composition, context.ban_indirects))
        {
            non_cappers.push(entry);
        }
    }

    let affordable_cappers: Vec<usize> = cappers.iter().copied().filter(|&i| plan.candidates[i].transaction_cost <= plan.reserved_budget).collect();
    let borrow_enabled = t.recycle_unused_budget && t.capper_borrow_from_reserve;
    let capper_roll_pool = if borrow_enabled { cappers.clone() } else { affordable_cappers };
    let capper_roll_hit = !capper_roll_pool.is_empty()
        && plan.reserved_budget as f64 <= t.cap_roll_max_budget
        && (rng.next_planner_roll(t, t.percent_max) as f64) < t.capture_base_chance();
    plan.allow_capper_borrow = capper_roll_hit && borrow_enabled;

    let (first_pool, second_pool, second_is_cappers) =
        if capper_roll_hit { (capper_roll_pool, non_cappers.clone(), false) } else { (non_cappers.clone(), cappers.clone(), true) };
    let (first_mode, second_mode) = if capper_roll_hit { (OrderMode::Inverse, OrderMode::Damage) } else { (OrderMode::Damage, OrderMode::Inverse) };
    let mut ordered: Vec<usize> = Vec::new();
    let mut seen: Vec<bool> = alloc::vec![false; plan.candidates.len()];
    let first = weighted_candidate_order(t, plan, &first_pool, first_mode, rng, context, turn);
    append_candidate_indexes(&mut ordered, &mut seen, &first);
    if !(second_is_cappers && !t.capper_builds_allowed()) {
        let second = weighted_candidate_order(t, plan, &second_pool, second_mode, rng, context, turn);
        append_candidate_indexes(&mut ordered, &mut seen, &second);
    }

    let mut cheap_cappers = cappers;
    cheap_cappers.sort_by(|&l, &r| candidate_value_sort(&plan.candidates[l], &plan.candidates[r]));
    if t.capper_builds_allowed() {
        append_candidate_indexes(&mut ordered, &mut seen, &cheap_cappers);
    }
    let mut cheap_non_cappers = non_cappers;
    cheap_non_cappers.sort_by(|&l, &r| candidate_value_sort(&plan.candidates[l], &plan.candidates[r]));
    append_candidate_indexes(&mut ordered, &mut seen, &cheap_non_cappers);
    if t.capper_builds_allowed() {
        append_candidate_indexes(&mut ordered, &mut seen, &cheap_cappers);
    }
    plan.order = ordered;
    ferry_first_order(plan, context);
}

/// `_ferryFirstOrder(plan, context)`: on an island map with an urgent ferry this plan can deliver,
/// wanted ferries go to the front of the order.
pub fn ferry_first_order(plan: &mut Plan, context: &PlanningContext) {
    let ferry = &context.ferry;
    if !context.island_mode || !ferry.urgent || !ferry.plans.contains(&plan.key) {
        return;
    }
    let (front, rest): (Vec<usize>, Vec<usize>) = plan.order.iter().copied().partition(|&i| {
        let c = &plan.candidates[i];
        c.is_transporter && ferry.needed.get(c.domain) && read_flag(&context.ground_carriers, c.id)
    });
    plan.order = front;
    plan.order.extend(rest);
}

// ----- selection helpers -----

/// `_canUseUnreservedFunds(plan, transactionCost, funds)`: with `AVOID_BUDGET_BASE_SKIPS`, a plan
/// may spend unreserved treasury on a candidate its budget misses.
pub fn can_use_unreserved_funds(t: &Tunables, plan: &Plan, transaction_cost: i64, funds: i64) -> bool {
    let safe_funds = whole_count(funds as f64) as i64;
    t.avoid_budget_base_skips
        && (!t.random_surplus_funding || plan.random_surplus_funded)
        && plan.reserved_budget < safe_funds
        && transaction_cost <= safe_funds
}

/// `_scoredCombatCandidate(candidate)`: combat score does not gate cappers or ferries (every
/// candidate carries a purchase utility since TheMasterCreed's e7ace903).
pub fn scored_combat_candidate(candidate: &Candidate) -> bool {
    !candidate.can_capture && !candidate.is_transporter
}

/// `_negativeScorerSkipped(candidate, affordableAlternative)`: a combat candidate with negative
/// purchase utility while something else is affordable.
pub fn negative_scorer_skipped(t: &Tunables, candidate: &Candidate, affordable_alternative: bool) -> bool {
    if !t.skip_negative_scorers {
        return false;
    }
    affordable_alternative && scored_combat_candidate(candidate) && candidate.purchase_utility < 0.0
}

/// `_unwantedTransporterSkipped(candidate, affordableAlternative)`: a transport with negative
/// purchase utility while something else is affordable.
pub fn unwanted_transporter_skipped(t: &Tunables, candidate: &Candidate, affordable_alternative: bool) -> bool {
    if !t.skip_unwanted_transporters {
        return false;
    }
    affordable_alternative && candidate.is_transporter && candidate.purchase_utility < 0.0
}

/// `_holdForBetterCandidate(candidate, bestMissedUtility)`: a combat candidate whose utility is
/// under `HOLD_FOR_BETTER_RATIO` of the best one the budget missed is worth holding money back for.
pub fn hold_for_better_candidate(t: &Tunables, candidate: &Candidate, best_missed_utility: f64) -> bool {
    let ratio = t.hold_for_better_ratio;
    if !(ratio > 0.0) || best_missed_utility <= 0.0 || !scored_combat_candidate(candidate) {
        return false;
    }
    candidate.purchase_utility < best_missed_utility * ratio
}

/// `_planOrderPosition(plan, candidateIndex)`: the candidate's place in the plan's order,
/// `PLANNER_VALUE_MAX` if it has none.
pub fn plan_order_position(plan: &Plan, candidate_index: usize) -> usize {
    plan.order.iter().position(|&i| i == candidate_index).unwrap_or(PLANNER_VALUE_MAX as usize)
}

/// `_bestPlanOpportunity`'s `{ utility, candidateIndex }` (-1 is `None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanOpportunity {
    pub utility: f64,
    pub candidate_index: Option<usize>,
}

/// `_bestPlanOpportunity(plan, budget, projected, plans, turnTargets)`: in order, the first live
/// policy-priority candidate the budget covers (urgent ferry, day 1 capper, borrowing capper), else
/// the one with the best utility against the projection.
pub fn best_plan_opportunity(t: &Tunables, plan: &Plan, budget: i64, projected: &ProjectedTurn, plans: &[Plan], turn_targets: Option<&TurnTargets>) -> PlanOpportunity {
    let mut best = PlanOpportunity { utility: 0.0, candidate_index: None };
    for &candidate_index in &plan.order {
        if candidate_rejected(plan, candidate_index) {
            continue;
        }
        let candidate = &plan.candidates[candidate_index];
        if candidate.enabled && candidate.transaction_cost >= 0 && candidate.transaction_cost <= budget && !turn_saturated_skipped(candidate, plans, turn_targets) {
            let utility = candidate_utility(t, candidate, Some(plan), projected, candidate.transaction_cost as f64);
            if candidate.urgent_ferry || candidate.turn_one_priority || (plan.allow_capper_borrow && candidate.can_capture) {
                return PlanOpportunity { utility: utility.max(0.0), candidate_index: Some(candidate_index) };
            }
            if utility > best.utility {
                best = PlanOpportunity { utility, candidate_index: Some(candidate_index) };
            }
        }
    }
    best
}

// Upstream's `_bestPlanOpportunityScore` has no caller since e7ace903, so it is not ported.

/// `_productionLineupScore(state, planIndex, candidateIndex, liveCost, projected, turnTargets)`:
/// the candidate's utility plus the best each other live plan could buy with its share of what
/// the candidate leaves of the budget, each counted with the earlier picks bought.
pub fn production_lineup_score(t: &Tunables, plans: &[Plan], plan_index: usize, candidate_index: usize, live_cost: i64, projected: &ProjectedTurn, turn_targets: Option<&TurnTargets>) -> f64 {
    let plan = &plans[plan_index];
    let candidate = &plan.candidates[candidate_index];
    let mut score = candidate_utility(t, candidate, Some(plan), projected, live_cost as f64).max(0.0);
    let targets = remaining_budget_plans(t, plans, plan_index);
    if targets.is_empty() {
        return score;
    }
    let mut hypothetical = projected_with_candidate(projected, candidate);
    let remainder = (plan.reserved_budget - live_cost).max(0);
    let n = targets.len() as i64;
    let per_plan = remainder / n;
    let extra = remainder - per_plan * n;
    for (target_index, &target) in targets.iter().enumerate() {
        let addition = per_plan + if (target_index as i64) < extra { 1 } else { 0 };
        let opportunity = best_plan_opportunity(t, &plans[target], plans[target].reserved_budget + addition, &hypothetical, plans, turn_targets);
        score += opportunity.utility;
        if let Some(index) = opportunity.candidate_index {
            hypothetical = projected_with_candidate(&hypothetical, &plans[target].candidates[index]);
        }
    }
    score
}

/// `_opportunityAwareCandidate(state, planIndex, candidateIndexes, projected, turnTargets)`: the
/// best of the candidates, by lineup score (an ordinary plan neither holding nor borrowing, with
/// `RECYCLE_UNUSED_BUDGET`) or else by purchase utility; ties go to the higher utility, then the
/// cheaper, then the earlier in the plan's order (TheMasterCreed's f8855346). `candidate_indexes`
/// is not empty.
pub fn opportunity_aware_candidate(t: &Tunables, plans: &[Plan], plan_index: usize, candidate_indexes: &[usize], projected: &ProjectedTurn, turn_targets: Option<&TurnTargets>) -> usize {
    let plan = &plans[plan_index];
    let compare_lineups = plan.phase == Phase::Ordinary && !plan.strategic_hold && !plan.allow_capper_borrow && t.recycle_unused_budget;
    let mut best_index: Option<usize> = None;
    let mut best_score = -PLANNER_VALUE_MAX;
    let mut best_utility = -PLANNER_VALUE_MAX;
    for &candidate_index in candidate_indexes {
        let candidate = &plan.candidates[candidate_index];
        let utility = finite_number(candidate.purchase_utility, 0.0);
        let score = if compare_lineups { production_lineup_score(t, plans, plan_index, candidate_index, candidate.transaction_cost, projected, turn_targets) } else { utility };
        let better = match best_index {
            None => true,
            Some(best) => {
                let best_cost = plan.candidates[best].transaction_cost;
                score > best_score
                    || (score == best_score
                        && (utility > best_utility
                            || (utility == best_utility && (candidate.transaction_cost < best_cost || (candidate.transaction_cost == best_cost && plan_order_position(plan, candidate_index) < plan_order_position(plan, best))))))
            }
        };
        if better {
            best_index = Some(candidate_index);
            best_score = score;
            best_utility = utility;
        }
    }
    best_index.expect("opportunity_aware_candidate needs a candidate")
}

/// `_nearestEnemyDistance(plan, enemyUnits)`: Manhattan distance to the nearest enemy unit,
/// `PLANNER_VALUE_MAX` if none.
pub fn nearest_enemy_distance(plan: &Plan, enemy_units: &[&Unit]) -> i64 {
    let mut nearest = PLANNER_VALUE_MAX as i64;
    for e in enemy_units {
        nearest = nearest.min((plan.x as i64 - e.x as i64).abs() + (plan.y as i64 - e.y as i64).abs());
    }
    nearest
}

/// `_designateStrategicHolders(plans, enemyUnits, blockedCount)`: measures each plan's enemy
/// distance and lets the `MAX_STRATEGIC_HOLDS_PER_TURN` farthest paid plans hold money for a
/// stronger unit (none while factories are blocked).
pub fn designate_strategic_holders(t: &Tunables, plans: &mut [Plan], enemy_units: &[&Unit], blocked_count: i64) {
    let mut indexes: Vec<usize> = Vec::new();
    for plan_index in 0..plans.len() {
        plans[plan_index].strategic_hold_eligible = false;
        plans[plan_index].enemy_distance = Some(nearest_enemy_distance(&plans[plan_index], enemy_units));
        if plans[plan_index].has_paid && !plans[plan_index].complete {
            indexes.push(plan_index);
        }
    }
    indexes.sort_by(|&l, &r| {
        let (left, right) = (&plans[l], &plans[r]);
        if left.enemy_distance != right.enemy_distance {
            return right.enemy_distance.cmp(&left.enemy_distance);
        }
        if left.x != right.x {
            return right.x.cmp(&left.x);
        }
        right.y.cmp(&left.y)
    });
    let mut limit = indexes.len().min(whole_count(t.max_strategic_holds_per_turn) as usize);
    if blocked_count > 0 {
        limit = 0;
    }
    for &index in indexes.iter().take(limit) {
        plans[index].strategic_hold_eligible = true;
    }
}

/// `_canStartStrategicHold(plans, planIndex)`.
pub fn can_start_strategic_hold(t: &Tunables, plans: &[Plan], plan_index: usize) -> bool {
    if plans[plan_index].strategic_hold {
        return true;
    }
    if !plans[plan_index].strategic_hold_eligible {
        return false;
    }
    let limit = whole_count(t.max_strategic_holds_per_turn) as usize;
    plans.iter().filter(|p| p.strategic_hold).count() < limit
}

/// `_selectPlanCandidate(state, planIndex, funds, turnTargets)` (TheMasterCreed's e7ace903):
/// refreshes the plan's purchase utilities against the turn's projection, then walks its order,
/// skipping saturated types and (unless a policy priority: urgent ferry, day 1 capper, borrowing
/// capper) negative-utility combat units and ferries while something better is affordable, and
/// candidates no budget, treasury or borrowing covers; a candidate worth holding for a stronger
/// unit is set aside. The first priority candidate that can be paid for wins; otherwise the
/// opportunity-aware best of the rest (the positive-utility ones if any); otherwise the cheapest
/// held candidate starts a hold; otherwise a deferred ground build is rescued, and failing that a
/// retry is reported (`false`) or the plan abandoned. `baseline` is the state's
/// `dynamicBaseline`.
pub fn select_plan_candidate(t: &Tunables, baseline: &DynamicBaseline, plans: &mut [Plan], plan_index: usize, funds: i64, turn_targets: Option<&TurnTargets>) -> bool {
    plans[plan_index].selected = None;
    // Reset forcedBuild so its reserve bypass cannot leak across retries.
    plans[plan_index].forced_build = false;
    let mut retryable = false;
    let projected = projected_turn_context(baseline, plans);
    let mut best_missed_utility = 0.0;
    let mut held_affordable = false;
    let mut held_candidate_index: Option<usize> = None;
    let can_start = can_start_strategic_hold(t, plans, plan_index);
    let safe_funds = whole_count(funds as f64) as i64;
    let mut affordable_alternative = false;
    let mut priority_candidate_indexes: Vec<usize> = Vec::new();
    let mut candidate_indexes: Vec<usize> = Vec::new();
    let order = plans[plan_index].order.clone();
    for &missed_index in &order {
        if candidate_rejected(&plans[plan_index], missed_index) {
            continue;
        }
        if plans[plan_index].candidates[missed_index].transaction_cost >= 0 {
            let plan = &plans[plan_index];
            let missed = &plan.candidates[missed_index];
            let utility = candidate_utility(t, missed, Some(plan), &projected, missed.transaction_cost as f64);
            plans[plan_index].candidates[missed_index].purchase_utility = utility;
        }
        let plan = &plans[plan_index];
        let missed = &plan.candidates[missed_index];
        if missed.enabled
            && missed.transaction_cost >= 0
            && (missed.transaction_cost <= plan.reserved_budget || can_use_unreserved_funds(t, plan, missed.transaction_cost, safe_funds))
            && !turn_saturated_skipped(missed, plans, turn_targets)
            && ((scored_combat_candidate(missed) && missed.purchase_utility >= 0.0) || missed.can_capture || missed.urgent_ferry)
        {
            affordable_alternative = true;
        }
        if missed.transaction_cost < 0 || missed.purchase_utility <= 0.0 {
            continue;
        }
        let missed_by_budget = missed.enabled && missed.transaction_cost > plan.reserved_budget && missed.transaction_cost <= plan.value_reach;
        if missed_by_budget && missed.purchase_utility > best_missed_utility {
            best_missed_utility = missed.purchase_utility;
        }
    }
    for &candidate_index in &order {
        let plan = &plans[plan_index];
        if candidate_rejected(plan, candidate_index) {
            continue;
        }
        let candidate = &plan.candidates[candidate_index];
        if !candidate.enabled || candidate.transaction_cost < 0 {
            retryable = true;
            continue;
        }
        let policy_priority = candidate.urgent_ferry || candidate.turn_one_priority || (plan.allow_capper_borrow && candidate.can_capture);
        if turn_saturated_skipped(candidate, plans, turn_targets)
            || (!policy_priority && (negative_scorer_skipped(t, candidate, affordable_alternative) || unwanted_transporter_skipped(t, candidate, affordable_alternative)))
        {
            continue;
        }
        let within_reserve = candidate.transaction_cost <= plan.reserved_budget;
        let unreserved = can_use_unreserved_funds(t, plan, candidate.transaction_cost, safe_funds);
        let borrowable = candidate.can_capture && plan.allow_capper_borrow;
        if !within_reserve && !unreserved && !borrowable {
            retryable = true;
            continue;
        }
        if can_start && hold_for_better_candidate(t, candidate, best_missed_utility) {
            held_affordable = true;
            if held_candidate_index.is_none_or(|h| candidate.transaction_cost < plan.candidates[h].transaction_cost) {
                held_candidate_index = Some(candidate_index);
            }
            continue;
        }
        if policy_priority {
            priority_candidate_indexes.push(candidate_index);
        } else {
            candidate_indexes.push(candidate_index);
        }
    }
    for &priority_index in &priority_candidate_indexes {
        let cost = plans[plan_index].candidates[priority_index].transaction_cost;
        if cost > plans[plan_index].reserved_budget && !can_use_unreserved_funds(t, &plans[plan_index], cost, safe_funds) && !borrow_for_candidate(t, plans, plan_index, cost) {
            retryable = true;
            continue;
        }
        if cost == 0 {
            restore_borrowed_budget(plans, plan_index);
        }
        plans[plan_index].selected = Some(priority_index);
        return true;
    }
    let positive: Vec<usize> = candidate_indexes.iter().copied().filter(|&i| plans[plan_index].candidates[i].purchase_utility > 0.0).collect();
    let selection_pool = if positive.is_empty() { &candidate_indexes } else { &positive };
    if !selection_pool.is_empty() {
        let selected = opportunity_aware_candidate(t, plans, plan_index, selection_pool, &projected, turn_targets);
        plans[plan_index].selected = Some(selected);
        if plans[plan_index].candidates[selected].transaction_cost == 0 {
            restore_borrowed_budget(plans, plan_index);
        }
        return true;
    }
    // Build cheaply while keeping the holder's surplus committed for the stronger unit.
    if held_affordable {
        plans[plan_index].strategic_hold = true;
        plans[plan_index].selected = held_candidate_index;
        return true;
    }
    // Rescue only policy-deferred ground builds; unavailable rosters still skip.
    let plan = &plans[plan_index];
    if !plan.skipped && plan.phase == Phase::Ordinary && is_ground_factory_plan(plan) {
        if let Some(rescue_index) = cheapest_buildable_candidate(plan, plans, turn_targets) {
            plans[plan_index].forced_build = true;
            let plan = &plans[plan_index];
            let rescue = &plan.candidates[rescue_index];
            let utility = candidate_utility(t, rescue, Some(plan), &projected, rescue.transaction_cost as f64);
            plans[plan_index].candidates[rescue_index].purchase_utility = utility;
            plans[plan_index].selected = Some(rescue_index);
            return true;
        }
    }
    if retryable {
        return false;
    }
    abandon_plan(t, plans, plan_index);
    false
}

/// `_stripTransientPlanData(plans)`: drops the per-turn scratch upstream does not save (the enemy
/// distance, candidates' snapshots and plan indexes).
pub fn strip_transient_plan_data(plans: &mut [Plan]) {
    for plan in plans.iter_mut() {
        plan.enemy_distance = None;
        for candidate in plan.candidates.iter_mut() {
            candidate.score_data = None;
            candidate.plan_index = None;
        }
    }
}

// ----- preparing the plans -----

/// What the production calls are handed, by upstream's argument names: `buildings` (own, in the
/// AI's order), `units` (own, row by row), `enemyUnits` (`Player::getEnemyUnits`, row by row) and
/// `enemyBuildings`.
#[derive(Clone, Copy)]
pub struct PhaseInputs<'a> {
    pub s: &'a State,
    pub me: PlayerId,
    pub buildings: &'a [Pos],
    pub units: &'a [&'a Unit],
    pub enemy_units: &'a [&'a Unit],
    pub enemy_buildings: &'a [Pos],
}

impl<'a> PhaseInputs<'a> {
    fn planning(&self) -> PlanningInputs<'a> {
        PlanningInputs { s: self.s, me: self.me, buildings: self.buildings, units: self.units, enemy_units: self.enemy_units, enemy_buildings: self.enemy_buildings }
    }

    fn funds(&self) -> i64 {
        self.s.player(self.me).map_or(0, |p| p.funds as i64)
    }
}

/// `_preparePlanPhase(system, ai, buildings, units, enemyUnits, enemyBuildings, map, state, phase)`.
pub fn prepare_plan_phase(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, state: &mut PlannerState, rng: &mut PlannerRng, phase: Phase) {
    let keys: Vec<PlanKey> = state.plans.iter().map(|p| p.key).collect();
    let plans = discover_plans(t, inp.s, inp.me, inp.buildings, phase, &keys);
    prepare_plans(t, inp, islands, plans, state, rng, phase);
}

/// `_hasPendingOrdinaryPlan(state)`.
pub fn has_pending_ordinary_plan(state: &PlannerState) -> bool {
    state.plans.iter().any(|p| p.phase == Phase::Ordinary && !p.complete)
}

/// `_rescanFreedFactories(...)`: with `LATE_FACTORY_RESCAN`, plans factories not planned yet once
/// the planned ones are done.
pub fn rescan_freed_factories(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, state: &mut PlannerState, rng: &mut PlannerRng) -> bool {
    if !t.late_factory_rescan {
        return false;
    }
    let keys: Vec<PlanKey> = state.plans.iter().map(|p| p.key).collect();
    let plans = discover_plans(t, inp.s, inp.me, inp.buildings, Phase::Ordinary, &keys);
    if plans.is_empty() {
        return false;
    }
    prepare_plans(t, inp, islands, plans, state, rng, Phase::Ordinary);
    true
}

/// `_preparePlans(system, ai, plans, buildings, units, enemyUnits, enemyBuildings, map, state,
/// phase)`: bounds the batch by `MAX_PLAN_COUNT` and `MAX_TOTAL_PLAN_CANDIDATES`, builds the
/// planning context, designates holders, sets the turn targets (first batch of the day), scores,
/// decides the saving hold against the turn's projection and targets (first ordinary batch),
/// allocates the budgets, orders each live plan and adds the batch to the state.
pub fn prepare_plans(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, plans: Vec<Plan>, state: &mut PlannerState, rng: &mut PlannerRng, phase: Phase) {
    let s = inp.s;
    let room = t.plan_count_limit().saturating_sub(state.plans.len());
    let mut plans = plans;
    plans.truncate(room);
    let mut candidate_room = Tunables::planner_limit(t.max_total_plan_candidates, 1.0, super::tunables::hard_limits::MAX_TOTAL_PLAN_CANDIDATES) as i64;
    for existing in &state.plans {
        candidate_room -= existing.candidates.len() as i64;
    }
    let mut bounded: Vec<Plan> = Vec::new();
    for plan in plans {
        if candidate_room <= 0 {
            break;
        }
        if plan.candidates.len() as i64 > candidate_room {
            continue;
        }
        candidate_room -= plan.candidates.len() as i64;
        bounded.push(plan);
    }
    let mut plans = bounded;
    let mut context = planning_context(t, &inp.planning(), islands, &mut plans);
    // The day's first context sets the baseline; every batch scores against its threats.
    ensure_dynamic_baseline(t, state, &context);
    context.static_threats = state.dynamic_baseline.as_ref().expect("the baseline is set").threats.clone();
    context.static_threat_indexes = static_threat_indexes(&context.static_threats);
    let blocked = blocked_production_status(t, s, inp.me, inp.buildings, &state.plans, &plans);
    let ordinary_phase = phase == Phase::Ordinary;
    let funds = inp.funds();
    let income = calc_income(s, inp.me);
    let available = (funds - blocked.capper_reserve - strategic_held_funds(&state.plans)).max(0);
    designate_strategic_holders(t, &mut plans, inp.enemy_units, if ordinary_phase { blocked.count } else { 0 });
    // Set before the scoring since TheMasterCreed's f8855346, so the saving decision reads them.
    if !state.special_prepared && !state.ordinary_prepared {
        state.turn_targets = compute_turn_targets(t, &context);
    }
    let day = s.day as i64;
    {
        let projected = projected_turn_context(state.dynamic_baseline.as_ref().expect("the baseline is set"), &state.plans);
        score_plan_candidates(t, &mut plans, &mut context, day, &projected, Some(&DeploymentSystem { s, me: inp.me }));
        // Preserve the first hold decision after spending changes the treasury.
        if ordinary_phase && !state.ordinary_prepared {
            // Raw funds: the roster's floor total already covers every facility's capturer bill.
            state.held_funds = saving_decision(t, &context, &plans, &projected, funds, income, state.day, blocked.count, Some(&state.turn_targets));
        }
    }
    let spendable = (available - finite_number(state.held_funds as f64, 0.0).max(0.0) as i64).max(0);
    let reach = plan_value_reach(t, &context.roster, spendable, income);
    allocate_phase_budgets(t, state, rng, &mut plans, spendable, &context.ferry, reach);
    for plan in plans.iter_mut() {
        if plan.complete {
            continue;
        }
        plan_candidate_order(t, plan, rng, &context, day);
    }
    strip_transient_plan_data(&mut plans);
    state.plans.extend(plans);
    sort_plans(&mut state.plans);
}

/// `prepareProduction(...)`: the special phase, once per day. AWBW has no special production, so
/// the batch is empty, but its preparation still sets the day's turn targets.
pub fn prepare_production(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, state: &mut PlannerState, rng: &mut PlannerRng) {
    if !state.special_prepared {
        prepare_plan_phase(t, inp, islands, state, rng, Phase::Special);
        state.special_prepared = true;
    }
}

/// `onNewBuildQueue(...)`: the ordinary phase, once per day (`resetForcedProduction` concerns the
/// standard system only). `inp.enemy_units` must be all enemy units (`_fullEnemyUnits`).
pub fn on_new_build_queue(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, state: &mut PlannerState, rng: &mut PlannerRng) {
    if !state.ordinary_prepared {
        prepare_plan_phase(t, inp, islands, state, rng, Phase::Ordinary);
        state.ordinary_prepared = true;
    }
}

// ----- the live build -----

/// `_matchingCandidateIndex(candidate, ids)`: the live list index of the candidate's id and ordinal.
pub fn matching_candidate_index(candidate: &Candidate, ids: &[UnitType]) -> Option<usize> {
    let mut ordinal = 0;
    for (index, &id) in ids.iter().enumerate() {
        if id != candidate.id {
            continue;
        }
        if ordinal == candidate.ordinal {
            return Some(index);
        }
        ordinal += 1;
    }
    None
}

/// `_updatePlanFromActionData(plan, data)`: refreshes the plan's availability and its
/// candidates' costs, values and enabled flags from the factory's live build list.
pub fn update_plan_from_action_data(t: &Tunables, plan: &mut Plan, data: Option<&ProductionActionData>) {
    plan.available = data.is_some_and(|d| d.action_available);
    let Some(data) = data else {
        for candidate in plan.candidates.iter_mut() {
            candidate.enabled = false;
            candidate.legal_ignoring_funds = false;
            candidate.transaction_cost = -1;
        }
        refresh_plan_cost_kinds(plan);
        return;
    };
    let live = copy_production_candidates(t, data);
    for candidate in plan.candidates.iter_mut() {
        match live.iter().find(|l| l.id == candidate.id && l.ordinal == candidate.ordinal) {
            None => {
                candidate.enabled = false;
                candidate.legal_ignoring_funds = false;
                candidate.transaction_cost = -1;
            }
            Some(l) => {
                candidate.transaction_cost = l.transaction_cost;
                candidate.strategic_value = l.strategic_value;
                candidate.enabled = l.enabled;
                candidate.legal_ignoring_funds = l.legal_ignoring_funds;
            }
        }
    }
    refresh_plan_cost_kinds(plan);
}

/// `_validateLiveCandidate`'s answer: the live index (`None` = -1) and cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveCandidate {
    pub index: Option<usize>,
    pub cost: i64,
}

/// `_validateLiveCandidate(candidate, ids, costs, enabled)`.
pub fn validate_live_candidate(candidate: &Candidate, data: &ProductionActionData) -> LiveCandidate {
    let live_index = matching_candidate_index(candidate, &data.unit_ids);
    let Some(index) = live_index.filter(|&i| i < data.transaction_costs.len() && i < data.enabled_list.len() && data.enabled_list[i]) else {
        return LiveCandidate { index: None, cost: -1 };
    };
    let cost = data.transaction_costs[index];
    if cost < 0 {
        return LiveCandidate { index: None, cost };
    }
    LiveCandidate { index: Some(index), cost }
}

/// `_resolveLivePlanCandidate`'s answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolved {
    pub candidate_index: usize,
    pub id: UnitType,
    pub ordinal: usize,
    pub index: usize,
    pub cost: i64,
}

/// `_updatePlanFromLiveLists(plan, ids, costs, enabled)` (TheMasterCreed's e7ace903): every
/// candidate's enabled flag and cost from the live lists (-1 when not live).
pub fn update_plan_from_live_lists(plan: &mut Plan, data: &ProductionActionData) {
    for candidate in plan.candidates.iter_mut() {
        let live = validate_live_candidate(candidate, data);
        candidate.enabled = live.index.is_some();
        candidate.transaction_cost = live.cost;
    }
    refresh_plan_cost_kinds(plan);
}

/// `_resolveLivePlanCandidate(state, planIndex, ids, costs, enabled, funds, turnTargets)`: refreshes
/// the plan from the live lists, then selects until the pick is live, affordable and inside the plan's budget (or allowed past it).
pub fn resolve_live_plan_candidate(t: &Tunables, state: &mut PlannerState, plan_index: usize, data: &ProductionActionData, funds: i64, turn_targets: Option<&TurnTargets>) -> Option<Resolved> {
    let baseline = state.dynamic_baseline.as_ref().expect("the baseline is set");
    let plans = &mut state.plans;
    update_plan_from_live_lists(&mut plans[plan_index], data);
    while !plans[plan_index].complete {
        if plans[plan_index].selected.is_none() && !select_plan_candidate(t, baseline, plans, plan_index, funds, turn_targets) {
            return None;
        }
        let candidate_index = plans[plan_index].selected?;
        let live = validate_live_candidate(&plans[plan_index].candidates[candidate_index], data);
        let resolved = |plans: &[Plan], index: usize| {
            let c = &plans[plan_index].candidates[candidate_index];
            Resolved { candidate_index, id: c.id, ordinal: c.ordinal, index, cost: live.cost }
        };
        match live.index {
            Some(index) if live.cost <= funds => {
                let candidate = &mut plans[plan_index].candidates[candidate_index];
                candidate.transaction_cost = live.cost;
                candidate.enabled = true;
                refresh_plan_cost_kinds(&mut plans[plan_index]);
                if live.cost > plans[plan_index].reserved_budget {
                    if plans[plan_index].forced_build || can_use_unreserved_funds(t, &plans[plan_index], live.cost, funds) {
                        return Some(resolved(plans, index));
                    }
                    restore_borrowed_budget(plans, plan_index);
                    plans[plan_index].selected = None;
                    continue;
                }
                return Some(resolved(plans, index));
            }
            _ => {
                let candidate = &mut plans[plan_index].candidates[candidate_index];
                if live.index.is_none() {
                    candidate.enabled = false;
                } else {
                    candidate.transaction_cost = live.cost;
                    candidate.enabled = true;
                }
                reject_plan_candidate(t, plans, plan_index, candidate_index);
                refresh_plan_cost_kinds(&mut plans[plan_index]);
            }
        }
    }
    None
}

/// `buildUnitSimpleProductionSystem(system, ai, buildings, units, enemyUnits, enemyBuildings,
/// map)`'s plan scan: walks the ordinary plans (restarting after any plan changed the state, at
/// most once per candidate and plan), refreshes each from its factory, and returns the first build
/// `executeCounterpointBuild` accepts (`legal`: the build is in libaw's legal list). `None` is
/// upstream's `false`: no build. Rejected executions reject the candidate and the walk goes on.
pub fn build_unit_simple_production_system(t: &Tunables, inp: &PhaseInputs, islands: &mut IslandMaps, state: &mut PlannerState, rng: &mut PlannerRng, legal: &mut dyn FnMut(Pos, UnitType, i64) -> bool) -> Option<(Pos, UnitType)> {
    if !state.ordinary_prepared {
        return None;
    }
    if !has_pending_ordinary_plan(state) {
        rescan_freed_factories(t, inp, islands, state, rng);
    }
    let s = inp.s;
    let funds = inp.funds();
    let mut remaining_restarts: usize = state.plans.iter().filter(|p| p.phase == Phase::Ordinary && !p.complete).map(|p| p.candidates.len() + 1).sum();
    loop {
        let mut restart = false;
        for plan_index in 0..state.plans.len() {
            if state.plans[plan_index].phase != Phase::Ordinary || state.plans[plan_index].complete {
                continue;
            }
            let previous = state.plans.clone();
            let (x, y) = (state.plans[plan_index].x, state.plans[plan_index].y);
            let owned = s.buildings.get(&(x, y)).is_some_and(|b| b.owner == Some(inp.me));
            if !owned {
                abandon_plan(t, &mut state.plans, plan_index);
            } else {
                let data = production_action_data(s, inp.me, (x, y));
                update_plan_from_action_data(t, &mut state.plans[plan_index], data.as_ref());
                if !state.plans[plan_index].available {
                    abandon_plan(t, &mut state.plans, plan_index);
                } else {
                    let data = data.expect("an available plan has data");
                    let turn_targets = state.turn_targets;
                    while !state.plans[plan_index].complete {
                        let spendable = spendable_funds(state, funds);
                        let Some(resolved) = resolve_live_plan_candidate(t, state, plan_index, &data, spendable, Some(&turn_targets)) else {
                            break;
                        };
                        if legal((x, y), resolved.id, resolved.cost) {
                            record_successful_build(t, &mut state.plans, plan_index, resolved.cost);
                            return Some(((x, y), resolved.id));
                        }
                        reject_plan_candidate(t, &mut state.plans, plan_index, resolved.candidate_index);
                    }
                }
            }
            // `_savePlannerStateChange`: the scan restarts when this plan changed the state.
            if state.plans != previous && remaining_restarts > 0 {
                remaining_restarts -= 1;
                restart = true;
                break;
            }
        }
        if !restart {
            return None;
        }
    }
}

// ----- the decision -----

/// What one decision leaves: the day's plans as prepared (stripped, as upstream saves them), the
/// planner state after the scan, and the build.
#[derive(Clone, Debug)]
pub struct Decision {
    pub prepared: PlannerState,
    /// The random stream after the preparation.
    pub prepared_rng: PlannerRng,
    pub state: PlannerState,
    pub rng: PlannerRng,
    pub build: Option<(Pos, UnitType)>,
}

/// One decision, as upstream's calls run for an AI player whose state for the day is fresh:
/// `prepareProduction` (special phase: `special` inputs, the whole enemy army and every enemy
/// building), `onNewBuildQueue` (ordinary phase: `ordinary` inputs) and
/// `buildUnitSimpleProductionSystem` (the same inputs).
pub fn decide(t: &Tunables, special: &PhaseInputs, ordinary: &PhaseInputs, islands: &mut IslandMaps, mut rng: PlannerRng, legal: &mut dyn FnMut(Pos, UnitType, i64) -> bool) -> Decision {
    let mut state = PlannerState::new(ordinary.s.day as i64);
    prepare_production(t, special, islands, &mut state, &mut rng);
    on_new_build_queue(t, ordinary, islands, &mut state, &mut rng);
    let prepared = state.clone();
    let prepared_rng = rng;
    let build = build_unit_simple_production_system(t, ordinary, islands, &mut state, &mut rng, legal);
    Decision { prepared, prepared_rng, state, rng, build }
}
