//! Budgets: spreading money over plans, capturer floors, value targets, blocked factories, the
//! spendable treasury, saving for a ferry or a counter, the phase allocation (floors, the
//! surplus order, random surplus funding, skips) and borrowing between plans.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 4277-4500
//! and 4931-5960 (the roster and phantoms of 4501-4930 are in `plans` and `snapshots`), plus
//! `_countCompletedBuilds` and `_turnSaturatedSkipped` (6083-6115), which
//! `_cheapestBuildableCandidate` needs.
//!
//! Upstream keeps a planner state for the day (`COUNTERPOINT_STATE`). Here it lives for one
//! decision only ([`PlannerState`]), and the random stream is a separate [`PlannerRng`] that
//! every draw goes through, in upstream's order. Upstream's `paidPlans` lists (references into
//! the plan batch) are index lists into the batch here. Money is whole numbers (`i64`).

use super::marginal::{candidate_utility, projected_with_candidate, ProjectedTurn};
use super::plans::{candidate_rejected, has_build_action, is_known_domain, plan_by_key, plan_index_by_key, production_action_data, plan_key, reject_candidate, PlannerRng, ProductionActionData};
use super::snapshots::can_capture;
use super::tunables::Tunables;
use super::types::*;
use super::{clamp, finite_number, js_round, whole_count, PLANNER_VALUE_MAX};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::UnitType;
use libaw::{PlayerId, State};

// ----- the planner state -----

/// `state.turnTargets` (`_computeTurnTargets`): how many anti-air and indirect builds the turn
/// still wants; negative means uncapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnTargets {
    pub aa_per_turn: f64,
    pub indirect_remaining: f64,
}

impl Default for TurnTargets {
    /// `_newPlannerState`'s `{ aaPerTurn : -1, indirectRemaining : -1 }`.
    fn default() -> Self {
        TurnTargets { aa_per_turn: -1.0, indirect_remaining: -1.0 }
    }
}

/// Upstream's planner state (`_newPlannerState`), for one decision: the fields the budget,
/// saving and selection functions read and write. The seed and draw counter are the
/// [`PlannerRng`]; the persistence fields (schema, versions, player, generation) are dropped.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannerState {
    /// `day`: the current day.
    pub day: i64,
    /// `heldFunds`: money saving keeps back this turn.
    pub held_funds: i64,
    pub special_prepared: bool,
    pub ordinary_prepared: bool,
    /// `specialRandomFundingJitter` / `ordinaryRandomFundingJitter`; upstream's `null` is `None`.
    pub special_random_funding_jitter: Option<i64>,
    pub ordinary_random_funding_jitter: Option<i64>,
    pub turn_targets: TurnTargets,
    /// `dynamicBaseline` (TheMasterCreed's 681d94ff): set by the day's first preparation.
    pub dynamic_baseline: Option<DynamicBaseline>,
    /// `plans`: the plans prepared so far (earlier phases and batches), sorted by key.
    pub plans: Vec<Plan>,
}

impl PlannerState {
    /// `_newPlannerState` for `day`.
    pub fn new(day: i64) -> PlannerState {
        PlannerState {
            day,
            held_funds: 0,
            special_prepared: false,
            ordinary_prepared: false,
            special_random_funding_jitter: None,
            ordinary_random_funding_jitter: None,
            turn_targets: TurnTargets::default(),
            dynamic_baseline: None,
            plans: Vec::new(),
        }
    }
}

// ----- spreading money -----

/// `_spreadBudget(targets, amount)`: equal shares, the remainder one each from the front.
pub fn spread_budget(plans: &mut [Plan], targets: &[usize], amount: i64) {
    let value = amount.max(0);
    if value == 0 || targets.is_empty() {
        return;
    }
    let n = targets.len() as i64;
    let per_plan = value / n;
    let mut remainder = value - per_plan * n;
    for &index in targets {
        plans[index].reserved_budget += per_plan;
        if remainder > 0 {
            plans[index].reserved_budget += 1;
            remainder -= 1;
        }
    }
}

/// `_spreadBudgetWithinCap(targets, amount, cap)`: equal shares up to `cap` per plan, rounds
/// until the money or the room runs out; returns what is left.
pub fn spread_budget_within_cap(plans: &mut [Plan], targets: &[usize], amount: i64, cap: i64) -> i64 {
    let mut remaining = amount.max(0);
    let mut active: Vec<usize> = targets.iter().copied().filter(|&i| plans[i].reserved_budget < cap).collect();
    while remaining > 0 && !active.is_empty() {
        let n = active.len() as i64;
        let per_plan = remaining / n;
        let extra = remaining - per_plan * n;
        let mut next = Vec::new();
        let mut allocated = 0;
        for (index, &plan) in active.iter().enumerate() {
            let share = per_plan + if (index as i64) < extra { 1 } else { 0 };
            let capacity = (cap - plans[plan].reserved_budget).max(0);
            let addition = share.min(capacity);
            plans[plan].reserved_budget += addition;
            remaining -= addition;
            allocated += addition;
            if capacity > addition {
                next.push(plan);
            }
        }
        if allocated == 0 {
            break;
        }
        active = next;
    }
    remaining
}

/// `_remainingBudgetPlans(plans, planIndex)`: the other live paid plans of the same phase (with
/// random surplus funding, only the funded ones).
pub fn remaining_budget_plans(t: &Tunables, plans: &[Plan], plan_index: usize) -> Vec<usize> {
    let source = &plans[plan_index];
    let mut targets = Vec::new();
    for (index, candidate) in plans.iter().enumerate() {
        if index == plan_index {
            continue;
        }
        if candidate.phase == source.phase && candidate.has_paid && !candidate.complete && !candidate.skipped && (!t.random_surplus_funding || candidate.random_surplus_funded) {
            targets.push(index);
        }
    }
    targets
}

// ----- floors and value targets -----

/// `_planFloor(plan)`: what a factory that can build a ground capturer must keep, the cheapest
/// such capturer (else the cheapest ground unit), at least `FACTORY_FLOOR`; 0 when it has none.
/// Transports never set it; other domains only with `FLOOR_ALL_DOMAINS`. Not gated on
/// `enabled`, which tracks today's funds.
pub fn plan_floor(t: &Tunables, plan: &Plan) -> i64 {
    let all_domains = t.floor_all_domains;
    let mut best_capper: i64 = -1;
    let mut best_unit: i64 = -1;
    for (index, candidate) in plan.candidates.iter().enumerate() {
        if !is_known_domain(candidate.domain) || (!all_domains && candidate.domain != Domain::Ground) || candidate.is_transporter || candidate.transaction_cost < 0 || candidate_rejected(plan, index) {
            continue;
        }
        if best_unit < 0 || candidate.transaction_cost < best_unit {
            best_unit = candidate.transaction_cost;
        }
        if candidate.can_capture && (best_capper < 0 || candidate.transaction_cost < best_capper) {
            best_capper = candidate.transaction_cost;
        }
    }
    let floor = if best_capper >= 0 { best_capper } else { best_unit };
    if floor < 0 {
        return 0;
    }
    floor.max(whole_count(t.factory_floor) as i64)
}

/// `_planValueReach(ai, roster, funds)`: the most a saving target may cost, this turn's spare
/// money plus `VALUE_TARGET_MAX_TURNS` turns of spare income. `income` is `calcIncome()`.
pub fn plan_value_reach(t: &Tunables, roster: &Roster, funds: i64, income: i64) -> i64 {
    let spare = spare_this_turn(roster, funds, income);
    let horizon = libm::floor(finite_number(t.value_target_max_turns, 0.0)).max(0.0) as i64;
    spare.surplus.max(0) + spare.per_turn.max(0) * horizon
}

/// `_planValueTarget`'s `{ value, target }`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlanValue {
    /// The best purchase utility among the candidates within reach (TheMasterCreed's e7ace903;
    /// the order score before).
    pub value: f64,
    /// Its cost (the cheaper one on a tie).
    pub target: i64,
}

/// `_planValueTarget(plan, reach)`: the non-transport candidate with the best purchase utility costing at most
/// `reach` (negative: no limit), and its cost; zeros without one or when `DYNAMIC_FLOOR` is off.
pub fn plan_value_target(t: &Tunables, plan: &Plan, reach: i64) -> PlanValue {
    if !t.dynamic_floor {
        return PlanValue::default();
    }
    let affordable = reach;
    let mut valued_cost: i64 = -1;
    let mut valued_score = 0.0;
    for (index, candidate) in plan.candidates.iter().enumerate() {
        if candidate.is_transporter || candidate.transaction_cost < 0 || (affordable >= 0 && candidate.transaction_cost > affordable) || candidate_rejected(plan, index) {
            continue;
        }
        let score = finite_number(candidate.purchase_utility, 0.0);
        if score > 0.0 && (score > valued_score || (score == valued_score && candidate.transaction_cost < valued_cost)) {
            valued_score = score;
            valued_cost = candidate.transaction_cost;
        }
    }
    if valued_cost >= 0 {
        PlanValue { value: valued_score, target: valued_cost }
    } else {
        PlanValue::default()
    }
}

/// `_isGroundFactoryPlan(plan)`: the plan offers a ground unit that is not a transport.
pub fn is_ground_factory_plan(plan: &Plan) -> bool {
    plan.candidates.iter().any(|c| c.domain == Domain::Ground && !c.is_transporter)
}

/// `_countCompletedBuilds(plans, flag)`: plans whose confirmed build (`executed`) has the flag
/// (`countsTowardAATarget` or `isIndirect`).
pub fn count_completed_builds(plans: &[Plan], flag: fn(&Candidate) -> bool) -> f64 {
    plans
        .iter()
        .filter(|p| p.executed && p.selected.is_some_and(|i| p.candidates.get(i).is_some_and(flag)))
        .count() as f64
}

/// `_turnSaturatedSkipped(candidate, plans, turnTargets)`: the turn already built its anti-air
/// or indirect allowance. `None` is upstream's missing `turnTargets`.
pub fn turn_saturated_skipped(candidate: &Candidate, plans: &[Plan], turn_targets: Option<&TurnTargets>) -> bool {
    let Some(targets) = turn_targets else { return false };
    if candidate.counts_toward_aa_target && targets.aa_per_turn >= 0.0 && count_completed_builds(plans, |c| c.counts_toward_aa_target) >= targets.aa_per_turn {
        return true;
    }
    if candidate.is_indirect && targets.indirect_remaining >= 0.0 && count_completed_builds(plans, |c| c.is_indirect) >= targets.indirect_remaining {
        return true;
    }
    false
}

/// `_cheapestBuildableCandidate(plan, plans, turnTargets)`: the cheapest enabled ground
/// non-transport candidate the turn targets allow (a rescue that spares sibling budgets);
/// upstream's -1 is `None`.
pub fn cheapest_buildable_candidate(plan: &Plan, plans: &[Plan], turn_targets: Option<&TurnTargets>) -> Option<usize> {
    let mut best = None;
    let mut best_cost: i64 = -1;
    for (index, candidate) in plan.candidates.iter().enumerate() {
        if candidate_rejected(plan, index) {
            continue;
        }
        if !candidate.enabled || candidate.domain != Domain::Ground || candidate.is_transporter || candidate.transaction_cost < 0 || turn_saturated_skipped(candidate, plans, turn_targets) {
            continue;
        }
        if best.is_none() || candidate.transaction_cost < best_cost {
            best = Some(index);
            best_cost = candidate.transaction_cost;
        }
    }
    best
}

/// `_hasPlanKey(plans, key)`.
pub fn has_plan_key(plans: &[Plan], key: PlanKey) -> bool {
    plan_by_key(plans, key).is_some()
}

/// `_cheapestGroundCapperCost(system, data)`: the cheapest ground capturer the factory lists
/// (affordable or not), 0 without one.
pub fn cheapest_ground_capper_cost(data: &ProductionActionData) -> i64 {
    let mut best: i64 = -1;
    for (index, &id) in data.unit_ids.iter().enumerate() {
        let Some(&cost) = data.transaction_costs.get(index) else { continue };
        if cost < 0 || (best >= 0 && cost >= best) {
            continue;
        }
        if !can_capture(id) || Domain::of(id) != Domain::Ground {
            continue;
        }
        best = cost;
    }
    best.max(0)
}

// ----- blocked factories and the spendable treasury -----

/// `_blockedProductionStatus`'s `{ count, capperReserve }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockedStatus {
    /// Own factories with a unit on them and no plan.
    pub count: i64,
    /// Their cheapest ground capturers, kept back (`RESERVE_BLOCKED_FACTORIES`).
    pub capper_reserve: i64,
}

/// `_blockedProductionStatus(system, ai, buildings, state, pendingPlans)`: `me`'s factories among
/// `buildings` with a unit standing on them that neither `held` (`state.plans`) nor `pending`
/// plans for.
pub fn blocked_production_status(t: &Tunables, s: &State, me: PlayerId, buildings: &[Pos], held: &[Plan], pending: &[Plan]) -> BlockedStatus {
    let mut status = BlockedStatus::default();
    for &at in buildings {
        if !s.buildings.get(&at).is_some_and(|b| b.owner == Some(me)) || !has_build_action(s, at) || s.unit_at(at.0, at.1).is_none() {
            continue;
        }
        let key = plan_key(at.0, at.1);
        if has_plan_key(held, key) || has_plan_key(pending, key) {
            continue;
        }
        status.count += 1;
        let Some(data) = production_action_data(s, me, at) else { continue };
        if !t.reserve_blocked_factories {
            continue;
        }
        status.capper_reserve += cheapest_ground_capper_cost(&data);
    }
    status
}

/// `_spendableFunds(state, ai)`: `funds` (`getFunds()`) less the held money and strategic holds.
pub fn spendable_funds(state: &PlannerState, funds: i64) -> i64 {
    let funds = funds.max(0);
    let held = state.held_funds.max(0) + strategic_held_funds(&state.plans);
    (funds - funds.min(held)).max(0)
}

/// `_strategicHeldFunds(plans)`: what completed strategic holds keep.
pub fn strategic_held_funds(plans: &[Plan]) -> i64 {
    plans.iter().filter(|p| p.complete && p.strategic_hold).map(|p| p.reserved_budget.max(0)).sum()
}

// ----- saving -----

/// `_savingHold(surplus, perTurn, cost, turns)`: what to hold back this turn toward `cost`:
/// nothing when the spare money already covers it or `turns` turns cannot reach it, else what
/// must survive the turn (`cost - perTurn`), at most the surplus.
pub fn saving_hold(surplus: i64, per_turn: i64, cost: i64, turns: f64) -> i64 {
    let horizon = libm::floor(finite_number(turns, 1.0)).max(1.0) as i64;
    if surplus <= 0 || cost <= 0 || surplus >= cost || per_turn <= 0 || surplus + per_turn * horizon < cost {
        return 0;
    }
    let needed = cost - per_turn;
    if needed <= 0 { 0 } else { surplus.min(needed) }
}

/// `_spareThisTurn`'s `{ surplus, perTurn }`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spare {
    pub surplus: i64,
    pub per_turn: i64,
}

/// `_spareThisTurn(ai, roster, funds)`: funds and income (`calcIncome()`) above every facility's
/// capturer floor (`roster.floorTotal`).
pub fn spare_this_turn(roster: &Roster, funds: i64, income: i64) -> Spare {
    let floors = roster.floor_total.max(0);
    Spare { surplus: funds.max(0) - floors, per_turn: income - floors }
}

/// `_ferrySaving(ai, roster, ferry, funds)`: the hold toward an urgent ferry hull.
pub fn ferry_saving(t: &Tunables, roster: &Roster, ferry: &FerryContext, funds: i64, income: i64) -> i64 {
    if !t.save_for_ferry || !ferry.urgent || ferry.cost <= 0 {
        return 0;
    }
    let spare = spare_this_turn(roster, funds, income);
    saving_hold(spare.surplus, spare.per_turn, ferry.cost, t.ferry_save_max_turns)
}

/// `_candidateCoverageDelta(candidate, threatIndex)`: the coverage the candidate's profile adds
/// against the threat, 0 if the profile does not name it.
pub fn candidate_coverage_delta(candidate: &Candidate, threat_index: usize) -> f64 {
    candidate.coverage_profile.iter().find(|e| e.threat_index == threat_index).map_or(0.0, |e| finite_number(e.coverage_delta, 0.0).max(0.0))
}

/// `_counterTurnSaturated(candidate, projected, turnTargets)` (TheMasterCreed's f8855346): the
/// projection already holds the turn's anti-air or indirect allowance. `None` is upstream's
/// missing `turnTargets`.
pub fn counter_turn_saturated(candidate: &Candidate, projected: &ProjectedTurn, turn_targets: Option<&TurnTargets>) -> bool {
    let Some(targets) = turn_targets else { return false };
    let completed = projected.completed_build_counts;
    if candidate.counts_toward_aa_target && targets.aa_per_turn >= 0.0 && completed.ground_aa >= targets.aa_per_turn {
        return true;
    }
    candidate.is_indirect && targets.indirect_remaining >= 0.0 && completed.indirect >= targets.indirect_remaining
}

/// `_counterCandidateLegal(context, plan, candidateIndex, currentAffordability)`: a priced,
/// unrejected candidate, no capper while capper builds are off, no pure indirect while indirects
/// are banned, and enabled (buildable with today's money) or, for a future purchase, legal
/// ignoring funds.
pub fn counter_candidate_legal(t: &Tunables, ctx: &PlanningContext, plan: &Plan, candidate_index: usize, current_affordability: bool) -> bool {
    let Some(candidate) = plan.candidates.get(candidate_index) else { return false };
    candidate.transaction_cost >= 0
        && !candidate_rejected(plan, candidate_index)
        && (t.capper_builds_allowed() || !candidate.can_capture)
        && (!ctx.ban_indirects || !candidate.is_indirect)
        && if current_affordability { candidate.enabled } else { candidate.legal_ignoring_funds }
}

/// `_counterCandidateAllowed(context, plan, candidateIndex, budget, currentAffordability,
/// projected, turnTargets)`: legal, within `budget` and not saturated.
#[allow(clippy::too_many_arguments)]
pub fn counter_candidate_allowed(t: &Tunables, ctx: &PlanningContext, plan: &Plan, candidate_index: usize, budget: i64, current_affordability: bool, projected: &ProjectedTurn, turn_targets: Option<&TurnTargets>) -> bool {
    counter_candidate_legal(t, ctx, plan, candidate_index, current_affordability)
        && plan.candidates[candidate_index].transaction_cost <= budget
        && !counter_turn_saturated(&plan.candidates[candidate_index], projected, turn_targets)
}

/// `_counterPaidPlanIndexes(context)`: the live paid plans of the batch.
pub fn counter_paid_plan_indexes(plans: &[Plan]) -> Vec<usize> {
    (0..plans.len()).filter(|&i| plans[i].has_paid && !plans[i].complete && !plans[i].skipped).collect()
}

/// `_counterBestPlanCandidate`'s result (`candidateIndex` -1 is `None`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CounterPick {
    pub candidate_index: Option<usize>,
    pub utility: f64,
    pub cost: i64,
    pub order_position: usize,
}

/// `_counterBestPlanCandidate(context, plan, budget, projected, currentAffordability,
/// turnTargets)`: the allowed candidate with the best utility; ties go to the cheaper
/// (TheMasterCreed's 52760f83), then the earlier in the plan's order (unordered ones after the
/// order, by index), then the lower index.
pub fn counter_best_plan_candidate(t: &Tunables, ctx: &PlanningContext, plan: &Plan, budget: i64, projected: &ProjectedTurn, current_affordability: bool, turn_targets: Option<&TurnTargets>) -> CounterPick {
    let mut best = CounterPick { candidate_index: None, utility: 0.0, cost: PLANNER_VALUE_MAX as i64, order_position: PLANNER_VALUE_MAX as usize };
    for candidate_index in 0..plan.candidates.len() {
        if !counter_candidate_allowed(t, ctx, plan, candidate_index, budget, current_affordability, projected, turn_targets) {
            continue;
        }
        let candidate = &plan.candidates[candidate_index];
        let utility = candidate_utility(t, candidate, Some(plan), projected, candidate.transaction_cost as f64);
        let order_position = plan.order.iter().position(|&i| i == candidate_index).unwrap_or(plan.candidates.len() + candidate_index);
        let earlier_index = best.candidate_index.is_some_and(|b| candidate_index < b);
        if utility > best.utility
            || (utility == best.utility
                && (candidate.transaction_cost < best.cost || (candidate.transaction_cost == best.cost && (order_position < best.order_position || (order_position == best.order_position && earlier_index)))))
        {
            best = CounterPick { candidate_index: Some(candidate_index), utility, cost: candidate.transaction_cost, order_position };
        }
    }
    best
}

/// `_counterLineupOpportunity`'s `{ totalUtility, coverageGain, totalSpent, feasible, lineup }`
/// (`lineup`: plan key and unit, sorted by upstream's key strings).
#[derive(Clone, Debug, PartialEq)]
pub struct CounterOpportunity {
    pub total_utility: f64,
    pub coverage_gain: f64,
    pub total_spent: i64,
    pub feasible: bool,
    pub lineup: Vec<(PlanKey, UnitType)>,
}

impl Default for CounterOpportunity {
    fn default() -> Self {
        CounterOpportunity { total_utility: 0.0, coverage_gain: 0.0, total_spent: 0, feasible: true, lineup: Vec::new() }
    }
}

/// `_counterLineupOpportunity(context, surplus, projected, threatIndex, forcedAnswer, turnTargets)`
/// (TheMasterCreed's f8855346): the lineup the live paid plans buy from their floors plus the
/// surplus. A forced answer is bought first on its plan (from what the other plans' floors leave;
/// legal ignoring funds; the lineup is infeasible if it is not allowed or has no utility); then,
/// while plans are left, the plan whose best candidate (within what the other unfilled floors
/// leave) has the best utility buys it (ties: the cheaper since 52760f83, order position,
/// upstream's plan key string, candidate index),
/// each counted against the projection with the earlier picks. Today's lineup (no forced answer)
/// needs enabled candidates; a future one, legal ones.
pub fn counter_lineup_opportunity(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], surplus: i64, projected: &ProjectedTurn, threat_index: usize, forced_answer: Option<&CounterAnswer>, turn_targets: Option<&TurnTargets>) -> CounterOpportunity {
    let paid = counter_paid_plan_indexes(plans);
    let mut opportunity = CounterOpportunity::default();
    if paid.is_empty() {
        return opportunity;
    }
    let mut floors: BTreeMap<usize, i64> = BTreeMap::new();
    let mut remaining_funds = surplus.max(0);
    for &plan_index in &paid {
        let floor = plan_floor(t, &plans[plan_index]);
        floors.insert(plan_index, floor);
        remaining_funds += floor;
    }
    let mut hypothetical = projected.clone();
    let mut forced_plan_index: Option<usize> = None;
    if let Some(answer) = forced_answer {
        forced_plan_index = Some(answer.plan_index);
        let sibling_floors: i64 = paid.iter().filter(|&&p| p != answer.plan_index).map(|p| floors[p]).sum();
        let forced_budget = (remaining_funds - sibling_floors).max(0);
        let Some(forced_plan) = plans.get(answer.plan_index) else {
            opportunity.feasible = false;
            return opportunity;
        };
        if !counter_candidate_allowed(t, ctx, forced_plan, answer.candidate_index, forced_budget, false, &hypothetical, turn_targets) {
            opportunity.feasible = false;
            return opportunity;
        }
        let forced_candidate = &forced_plan.candidates[answer.candidate_index];
        let forced_utility = candidate_utility(t, forced_candidate, Some(forced_plan), &hypothetical, forced_candidate.transaction_cost as f64);
        if forced_utility <= 0.0 {
            opportunity.feasible = false;
            return opportunity;
        }
        opportunity.total_utility += forced_utility;
        opportunity.coverage_gain += candidate_coverage_delta(forced_candidate, threat_index);
        opportunity.total_spent += forced_candidate.transaction_cost;
        opportunity.lineup.push((forced_plan.key, forced_candidate.id));
        remaining_funds -= forced_candidate.transaction_cost;
        hypothetical = projected_with_candidate(&hypothetical, forced_candidate);
    }
    let mut unfilled: Vec<usize> = paid.iter().copied().filter(|&p| Some(p) != forced_plan_index).collect();
    while !unfilled.is_empty() {
        let unfilled_floors: i64 = unfilled.iter().map(|p| floors[p]).sum();
        // (index into unfilled, plan index, pick)
        let mut global_best: Option<(usize, usize, CounterPick)> = None;
        for (unfilled_index, &plan_index) in unfilled.iter().enumerate() {
            let plan = &plans[plan_index];
            let budget = (remaining_funds - (unfilled_floors - floors[&plan_index])).max(0);
            let selected = counter_best_plan_candidate(t, ctx, plan, budget, &hypothetical, forced_answer.is_none(), turn_targets);
            if selected.candidate_index.is_none() || selected.utility <= 0.0 {
                continue;
            }
            let better = match &global_best {
                None => true,
                Some((_, best_plan, best)) => {
                    let key_order = plan_key_string_cmp(plan.key, plans[*best_plan].key);
                    let earlier_index = matches!((selected.candidate_index, best.candidate_index), (Some(s), Some(b)) if s < b);
                    selected.utility > best.utility
                        || (selected.utility == best.utility
                            && (selected.cost < best.cost
                                || (selected.cost == best.cost
                                    && (selected.order_position < best.order_position
                                        || (selected.order_position == best.order_position
                                            && (key_order == core::cmp::Ordering::Less || (key_order == core::cmp::Ordering::Equal && earlier_index)))))))
                }
            };
            if better {
                global_best = Some((unfilled_index, plan_index, selected));
            }
        }
        let Some((unfilled_index, plan_index, selected)) = global_best else { break };
        unfilled.remove(unfilled_index);
        let plan = &plans[plan_index];
        let candidate = &plan.candidates[selected.candidate_index.expect("a pick")];
        opportunity.total_utility += selected.utility;
        opportunity.coverage_gain += candidate_coverage_delta(candidate, threat_index);
        opportunity.total_spent += candidate.transaction_cost;
        opportunity.lineup.push((plan.key, candidate.id));
        remaining_funds -= candidate.transaction_cost;
        hypothetical = projected_with_candidate(&hypothetical, candidate);
    }
    opportunity.lineup.sort_by(|l, r| plan_key_string_cmp(l.0, r.0).then_with(|| threat_key_cmp(l.1, r.1)));
    opportunity
}

/// One `_futureCounterAnswers` entry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CounterAnswer {
    pub plan_index: usize,
    pub candidate_index: usize,
    pub cost: i64,
    pub coverage_gain: f64,
    pub turns_needed: f64,
    pub utility: f64,
}

/// `_futureCounterAnswers(context, threatIndex, surplus, reach, projected, perTurn, turns,
/// remainingNeed, turnTargets)`: candidates of live paid plans, legal ignoring funds, costing more
/// than the surplus and at most `reach` and not saturated, that add meaningful coverage of the
/// threat (`COVERAGE_QUALITY_DAMAGE`, or what it still needs), are affordable within `turns` and
/// have positive utility.
#[allow(clippy::too_many_arguments)]
pub fn future_counter_answers(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], threat_index: usize, surplus: i64, reach: i64, projected: &ProjectedTurn, per_turn: i64, turns: f64, remaining_need: f64, turn_targets: Option<&TurnTargets>) -> Vec<CounterAnswer> {
    let mut answers = Vec::new();
    let meaningful_coverage = remaining_need.min(t.coverage_quality_damage.max(1.0));
    for (plan_index, plan) in plans.iter().enumerate() {
        if !plan.has_paid || plan.complete || plan.skipped {
            continue;
        }
        for candidate_index in 0..plan.candidates.len() {
            let candidate = &plan.candidates[candidate_index];
            let cost = candidate.transaction_cost;
            if !counter_candidate_allowed(t, ctx, plan, candidate_index, reach, false, projected, turn_targets) || cost <= surplus {
                continue;
            }
            let coverage_gain = candidate_coverage_delta(candidate, threat_index);
            let turns_needed = libm::ceil((cost - surplus) as f64 / (per_turn.max(1) as f64)).max(1.0);
            let utility = candidate_utility(t, candidate, Some(plan), projected, cost as f64);
            if coverage_gain >= meaningful_coverage && turns_needed <= turns && utility > 0.0 {
                answers.push(CounterAnswer { plan_index, candidate_index, cost, coverage_gain, turns_needed, utility });
            }
        }
    }
    answers
}

/// `_currentCounterOpportunity(context, threatIndex, surplus, projected, turnTargets)`: the lineup
/// this turn buys.
pub fn current_counter_opportunity(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], threat_index: usize, surplus: i64, projected: &ProjectedTurn, turn_targets: Option<&TurnTargets>) -> CounterOpportunity {
    counter_lineup_opportunity(t, ctx, plans, surplus, projected, threat_index, None, turn_targets)
}

/// `_counterUtilityWorthRatio`: `COUNTER_UTILITY_WORTH_RATIO`, else `COUNTER_WORTH_RATIO`.
pub fn counter_utility_worth_ratio(t: &Tunables) -> f64 {
    if t.counter_utility_worth_ratio.is_finite() { t.counter_utility_worth_ratio } else { t.counter_worth_ratio }
}

/// `_counterTarget(context, projected, surplus, perTurn, turns, turnTargets)`: for each
/// under-covered threat of the baseline the current lineup cannot cover, the future answer whose
/// feasible lineup (with the income of the turns it waits) covers more of it than today's and,
/// taxed by `SAVE_DELAY_UTILITY_TAX` per turn of waiting, beats today's utility times the worth
/// ratio by the most (the cheaper on a tie); its cost, 0 without one.
#[allow(clippy::too_many_arguments)]
pub fn counter_target(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], projected: &ProjectedTurn, surplus: i64, per_turn: i64, turns: f64, turn_targets: Option<&TurnTargets>) -> i64 {
    let baseline = projected.baseline;
    let reach = surplus + per_turn * libm::floor(turns).max(1.0) as i64;
    let gap_ratio = t.counter_gap_ratio;
    let worth_ratio = counter_utility_worth_ratio(t).max(1.0);
    let delay_tax = t.save_delay_utility_tax.max(0.0);
    let mut best_cost: i64 = 0;
    let mut best_gain = 0.0;
    for threat_index in 0..baseline.threats.len() {
        let threat_need = baseline.threats[threat_index].need;
        if threat_need <= 0.0 {
            continue;
        }
        let coverage = projected.coverage_by_threat[threat_index];
        if coverage / threat_need >= gap_ratio {
            continue;
        }
        let remaining_need = (threat_need - coverage).max(0.0);
        let current = current_counter_opportunity(t, ctx, plans, threat_index, surplus, projected, turn_targets);
        if current.coverage_gain >= remaining_need {
            continue;
        }
        let answers = future_counter_answers(t, ctx, plans, threat_index, surplus, reach, projected, per_turn, turns, remaining_need, turn_targets);
        for answer in &answers {
            let future = counter_lineup_opportunity(t, ctx, plans, surplus + per_turn * answer.turns_needed as i64, projected, threat_index, Some(answer), turn_targets);
            let delayed_utility = future.total_utility / (1.0 + delay_tax * answer.turns_needed);
            let required_utility = current.total_utility * worth_ratio;
            let gain = delayed_utility - required_utility;
            if future.feasible && future.coverage_gain > current.coverage_gain && gain > 0.0 && (best_cost <= 0 || gain > best_gain || (gain == best_gain && answer.cost < best_cost)) {
                best_cost = answer.cost;
                best_gain = gain;
            }
        }
    }
    best_cost
}

/// `_savingDecision(system, ai, context, projected, funds, day, blockedCount, turnTargets)`: the
/// money to hold this turn. An urgent ferry outranks a counter; an affordable urgent ferry holds
/// nothing; a turn with blocked factories never saves for a counter. `plans` is `context.plans`;
/// `income` is `calcIncome()`.
#[allow(clippy::too_many_arguments)]
pub fn saving_decision(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], projected: &ProjectedTurn, funds: i64, income: i64, day: i64, blocked_count: i64, turn_targets: Option<&TurnTargets>) -> i64 {
    let ferry = &ctx.ferry;
    let held = ferry_saving(t, &ctx.roster, ferry, funds, income);
    if held > 0 {
        return held;
    }
    if ferry.urgent && ferry.cost > 0 && spare_this_turn(&ctx.roster, funds, income).surplus >= ferry.cost {
        return 0;
    }
    if blocked_count > 0 {
        return 0;
    }
    counter_saving(t, ctx, plans, projected, funds, income, day, turn_targets)
}

/// `_counterSaving(system, ai, context, projected, funds, day, turnTargets)`: the hold toward a
/// counter, from `COUNTER_SAVE_MIN_DAY` on.
#[allow(clippy::too_many_arguments)]
pub fn counter_saving(t: &Tunables, ctx: &PlanningContext, plans: &[Plan], projected: &ProjectedTurn, funds: i64, income: i64, day: i64, turn_targets: Option<&TurnTargets>) -> i64 {
    if !t.save_for_counters || (day as f64) < libm::floor(t.counter_save_min_day).max(1.0) {
        return 0;
    }
    let spare = spare_this_turn(&ctx.roster, funds, income);
    if spare.surplus <= 0 || spare.per_turn <= 0 {
        return 0;
    }
    let turns = libm::floor(t.counter_save_max_turns).max(1.0);
    saving_hold(spare.surplus, spare.per_turn, counter_target(t, ctx, plans, projected, spare.surplus, spare.per_turn, turns, turn_targets), turns)
}

// ----- the phase allocation -----

/// `_fundCheapestFloorsFirst(paidPlans, floors, safeFunds)`: short of every floor, fund whole
/// floors cheapest first; what is left goes to the cheapest.
pub fn fund_cheapest_floors_first(plans: &mut [Plan], paid: &[usize], floors: &[i64], safe_funds: i64) {
    let mut order: Vec<usize> = Vec::with_capacity(paid.len());
    for (index, &plan) in paid.iter().enumerate() {
        plans[plan].reserved_budget = 0;
        order.push(index);
    }
    order.sort_by(|&l, &r| floors[l].cmp(&floors[r]).then(l.cmp(&r)));
    let mut remaining = safe_funds;
    for &plan_index in &order {
        if floors[plan_index] > 0 && floors[plan_index] <= remaining {
            plans[paid[plan_index]].reserved_budget = floors[plan_index];
            remaining -= floors[plan_index];
        }
    }
    if remaining > 0 {
        plans[paid[order[0]]].reserved_budget += remaining;
    }
}

/// `_threatDistance(plan)`: `enemyDistance`, `PLANNER_VALUE_MAX` while unset.
pub fn threat_distance(plan: &Plan) -> f64 {
    plan.enemy_distance.map_or(PLANNER_VALUE_MAX, |d| d as f64).max(0.0)
}

/// `_rotateFrontSlots(order, day)`: the first `SURPLUS_ROTATION_SLOTS` entries take turns at the
/// head, by day.
pub fn rotate_front_slots(t: &Tunables, order: Vec<usize>, day: i64) -> Vec<usize> {
    let slots = (order.len() as f64).min(libm::floor(t.surplus_rotation_slots).max(1.0)) as usize;
    if slots < 2 {
        return order;
    }
    let offset = (day.max(0) as usize) % slots;
    let mut rotated = Vec::with_capacity(order.len());
    rotated.extend_from_slice(&order[offset..slots]);
    rotated.extend_from_slice(&order[..offset]);
    rotated.extend_from_slice(&order[slots..]);
    rotated
}

/// `_surplusOrder(paidPlans, ferry, values, day)`: indexes into `paid`, urgent ferry docks
/// first, then the rest by value (high first), threat distance (near first) and index, rotated,
/// then the strategic-hold candidates. `values` `None` leaves the rest in plan order.
pub fn surplus_order(t: &Tunables, plans: &[Plan], paid: &[usize], ferry: &FerryContext, values: Option<&[f64]>, day: i64) -> Vec<usize> {
    let mut first = Vec::new();
    let mut holders = Vec::new();
    let mut rest = Vec::new();
    let urgent = ferry.urgent;
    for (index, &plan) in paid.iter().enumerate() {
        if urgent && ferry.plans.contains(&plans[plan].key) {
            first.push(index);
        } else if plans[plan].strategic_hold_eligible {
            holders.push(index);
        } else {
            rest.push(index);
        }
    }
    if let Some(values) = values {
        rest.sort_by(|&l, &r| {
            if values[l] != values[r] {
                return values[r].partial_cmp(&values[l]).unwrap_or(core::cmp::Ordering::Equal);
            }
            let ld = threat_distance(&plans[paid[l]]);
            let rd = threat_distance(&plans[paid[r]]);
            if ld != rd {
                return ld.partial_cmp(&rd).unwrap_or(core::cmp::Ordering::Equal);
            }
            l.cmp(&r)
        });
        rest = rotate_front_slots(t, rest, day);
    }
    first.extend(rest);
    first.extend(holders);
    first
}

/// `_fundUrgentFerry(paidPlans, remaining, ferry)`: tops up the cheapest wanted hull at a ferry
/// dock from `remaining`; returns what is left.
pub fn fund_urgent_ferry(plans: &mut [Plan], paid: &[usize], remaining: i64, ferry: &FerryContext) -> i64 {
    if remaining <= 0 || !ferry.urgent || ferry.cost <= 0 {
        return remaining;
    }
    let mut best_plan: Option<usize> = None;
    let mut best_cost: i64 = -1;
    let mut best_needed: i64 = 0;
    for &plan_index in paid {
        let plan = &plans[plan_index];
        if plan.skipped || !plan.available || !ferry.plans.contains(&plan.key) {
            continue;
        }
        let known_units = ferry.units_by_plan.get(&plan.key);
        for (candidate_index, candidate) in plan.candidates.iter().enumerate() {
            if !candidate.enabled || !candidate.is_transporter || !ferry.needed.get(candidate.domain) || candidate.transaction_cost <= 0 || (known_units.is_none() && candidate.transaction_cost != ferry.cost) || known_units.is_some_and(|k| !k[candidate.id as usize]) || candidate_rejected(plan, candidate_index) {
                continue;
            }
            let needed = (candidate.transaction_cost - plan.reserved_budget).max(0);
            if needed <= remaining && (best_plan.is_none() || candidate.transaction_cost < best_cost) {
                best_plan = Some(plan_index);
                best_cost = candidate.transaction_cost;
                best_needed = needed;
            }
        }
    }
    if let Some(plan) = best_plan {
        plans[plan].reserved_budget += best_needed;
        return remaining - best_needed;
    }
    remaining
}

/// `_cheapestEnabledPlanCost(plan)`: -1 without an enabled candidate.
pub fn cheapest_enabled_plan_cost(plan: &Plan) -> i64 {
    let mut best: i64 = -1;
    for (index, candidate) in plan.candidates.iter().enumerate() {
        if !candidate.enabled || candidate.transaction_cost < 0 || candidate_rejected(plan, index) {
            continue;
        }
        if best < 0 || candidate.transaction_cost < best {
            best = candidate.transaction_cost;
        }
    }
    best
}

/// A `{ plan, needed }` funding request of `_fundRandomFactories` (`plan` indexes the batch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FundingRequest {
    pub plan: usize,
    pub needed: i64,
}

/// `_takeRandomFundingRequests(state, source, count, target)`: a partial Fisher-Yates shuffle of
/// `source`, appending the first `count` picks to `target`; returns how many.
pub fn take_random_funding_requests(t: &Tunables, rng: &mut PlannerRng, source: &mut [FundingRequest], count: i64, target: &mut Vec<FundingRequest>) -> usize {
    let take = (source.len() as i64).min(count.max(0)) as usize;
    for pick in 0..take {
        let swap = pick + rng.next_planner_roll(t, (source.len() - pick) as f64) as usize;
        source.swap(pick, swap);
        target.push(source[pick]);
    }
    take
}

/// `_minimumFundingRequestCost(source, start, count)`: the cheapest `count` requests from
/// `start` on, summed; -1 when there are fewer; 0 for no count.
pub fn minimum_funding_request_cost(source: &[FundingRequest], start: usize, count: i64) -> i64 {
    if count <= 0 {
        return 0;
    }
    let mut costs: Vec<i64> = source.iter().skip(start).map(|r| r.needed).collect();
    if (costs.len() as i64) < count {
        return -1;
    }
    costs.sort();
    costs.iter().take(count as usize).sum()
}

/// `_fundRandomFactories(state, paidPlans, remaining, dynamicCap)` (`RANDOM_SURPLUS_FUNDING`):
/// funds a random subset of the factories (about a `SURPLUS_FUNDED_DIVISOR`th of them, with
/// jitter) up to their cheapest build, then spreads the rest over them within the cap.
pub fn fund_random_factories(t: &Tunables, state: &mut PlannerState, rng: &mut PlannerRng, plans: &mut [Plan], paid: &[usize], remaining: i64, dynamic_cap: i64) {
    if remaining <= 0 {
        return;
    }
    let eligible: Vec<usize> = paid.iter().copied().filter(|&i| !plans[i].skipped).collect();
    let owned = eligible.len() as i64;
    if owned == 0 {
        return;
    }
    let phase = plans[paid[0]].phase;
    let mut previous_eligible: i64 = 0;
    let mut previous_funded: i64 = 0;
    for previous in &state.plans {
        if previous.phase == phase && previous.has_paid && !previous.skipped && previous.available {
            previous_eligible += 1;
            if previous.random_surplus_funded {
                previous_funded += 1;
            }
        }
    }
    let divisor = t.surplus_funded_divisor.max(1.0);
    let minimum = libm::floor(t.surplus_funded_min).max(1.0);
    let total_owned = (previous_eligible + owned) as f64;
    let total_minimum = total_owned.min(minimum);
    let jitter_slot = if phase == Phase::Special { &mut state.special_random_funding_jitter } else { &mut state.ordinary_random_funding_jitter };
    let jitter = match *jitter_slot {
        Some(j) => j,
        None => {
            let jitter_limit = libm::floor((t.random_weight_limit() - 1.0) / 2.0);
            let jitter_max = jitter_limit.min(libm::floor(t.surplus_funded_jitter).max(0.0)) as i64;
            let j = if jitter_max > 0 { rng.next_planner_roll(t, (2 * jitter_max + 1) as f64) as i64 - jitter_max } else { 0 };
            *jitter_slot = Some(j);
            j
        }
    };
    let desired_funded = clamp(js_round(total_owned / divisor) + jitter as f64, total_minimum, total_owned) as i64;
    let funded = owned.min((desired_funded - previous_funded).max(0));
    if funded <= 0 {
        return;
    }
    let mut activatable: Vec<FundingRequest> = Vec::new();
    for &plan in &eligible {
        let target_cost = cheapest_enabled_plan_cost(&plans[plan]);
        let needed = if target_cost < 0 { -1 } else { (target_cost - plans[plan].reserved_budget).max(0) };
        if needed >= 0 && needed <= remaining {
            activatable.push(FundingRequest { plan, needed });
        }
    }
    if activatable.is_empty() {
        return;
    }
    // Size against all live factories; only actual activations consume cumulative slots.
    let mut activation_costs: Vec<i64> = activatable.iter().map(|r| r.needed).collect();
    activation_costs.sort();
    let mut activation_count: i64 = 0;
    let mut activation_cost: i64 = 0;
    while activation_count < funded && (activation_count as usize) < activation_costs.len() && activation_cost + activation_costs[activation_count as usize] <= remaining {
        activation_cost += activation_costs[activation_count as usize];
        activation_count += 1;
    }
    if activation_count == 0 {
        return;
    }
    let mut randomized = Vec::new();
    let n = activatable.len() as i64;
    take_random_funding_requests(t, rng, &mut activatable, n, &mut randomized);
    let mut viable: Vec<usize> = Vec::new();
    let mut allocation_remaining = remaining;
    for (random_index, request) in randomized.iter().enumerate() {
        let slots_after = activation_count - viable.len() as i64 - 1;
        let minimum_after = minimum_funding_request_cost(&randomized, random_index + 1, slots_after);
        if (viable.len() as i64) < activation_count && request.needed <= allocation_remaining && minimum_after >= 0 && minimum_after <= allocation_remaining - request.needed {
            plans[request.plan].reserved_budget += request.needed;
            allocation_remaining -= request.needed;
            viable.push(request.plan);
        }
    }
    for &plan in &viable {
        plans[plan].random_surplus_funded = true;
    }
    spread_budget_within_cap(plans, &viable, allocation_remaining, dynamic_cap);
}

/// `_completeUnfundedRandomPlans(paidPlans)`: closes the plans random funding left out, and
/// funded ones that still cannot afford their cheapest build.
pub fn complete_unfunded_random_plans(plans: &mut [Plan], paid: &[usize]) {
    for &index in paid {
        let plan = &plans[index];
        let cheapest = cheapest_enabled_plan_cost(plan);
        let outside_subset = !plan.random_surplus_funded && !plan.has_free && plan.reserved_budget == 0;
        let funded_but_unaffordable = plan.random_surplus_funded && (cheapest < 0 || cheapest > plan.reserved_budget);
        if !plan.skipped && (outside_subset || funded_but_unaffordable) {
            plans[index].executed = false;
            plans[index].complete = true;
        }
    }
}

/// `_allocatePhaseBudgets(state, plans, funds, ferry, reach)`: reserves the batch's budgets from
/// `funds`: skip rolls (`RANDOM_BASE_SKIP_CHANCE`), capturer floors (cheapest first when short),
/// then the surplus (random funding, or the urgent ferry, value targets and the cap passes in
/// surplus order), and finally spreads what skipped plans held over the survivors (an urgent
/// ferry dock's hull price is banked into `state.held_funds` instead). `plans` is the batch
/// being prepared (not yet in `state.plans`); `reach` is `_planValueReach`.
pub fn allocate_phase_budgets(t: &Tunables, state: &mut PlannerState, rng: &mut PlannerRng, plans: &mut [Plan], funds: i64, ferry: &FerryContext, reach: i64) {
    let mut paid: Vec<usize> = Vec::new();
    let safe_funds = funds.max(0);
    let skip_chance = clamp(finite_number(t.random_base_skip_chance, 0.0), 0.0, t.percent_max);
    let may_skip = state.day as f64 >= t.random_base_skip_min_day && safe_funds as f64 >= t.random_base_skip_min_funds;
    let mut dynamic_cap = t.factory_budget_cap_floor as i64;
    let value_reach = PLANNER_VALUE_MAX.min(whole_count(reach as f64)) as i64;
    for plan_index in 0..plans.len() {
        let plan = &mut plans[plan_index];
        plan.reserved_budget = 0;
        plan.value_reach = value_reach;
        if !plan.has_paid {
            continue;
        }
        if !plan.has_free && may_skip && skip_chance > 0.0 && (rng.next_planner_roll(t, t.percent_max) as f64) < skip_chance {
            plan.skipped = true;
        }
        paid.push(plan_index);
        for candidate in &plan.candidates {
            dynamic_cap = dynamic_cap.max(candidate.strategic_value).max(candidate.transaction_cost);
        }
    }
    if paid.is_empty() {
        return;
    }

    let mut floors: Vec<i64> = Vec::with_capacity(paid.len());
    let mut values: Vec<f64> = Vec::with_capacity(paid.len());
    let mut targets: Vec<i64> = Vec::with_capacity(paid.len());
    let mut total_floor: i64 = 0;
    for &plan in &paid {
        let floor = plan_floor(t, &plans[plan]);
        let value_target = plan_value_target(t, &plans[plan], reach);
        floors.push(floor);
        values.push(value_target.value);
        targets.push(value_target.target);
        total_floor += floor;
    }
    if safe_funds < total_floor {
        fund_cheapest_floors_first(plans, &paid, &floors, safe_funds);
    } else {
        for (index, &plan) in paid.iter().enumerate() {
            plans[plan].reserved_budget = floors[index];
        }
        let mut remaining = safe_funds - total_floor;
        if t.random_surplus_funding {
            fund_random_factories(t, state, rng, plans, &paid, remaining, dynamic_cap);
            complete_unfunded_random_plans(plans, &paid);
        } else {
            let order = surplus_order(t, plans, &paid, ferry, Some(&values), state.day);
            remaining = fund_urgent_ferry(plans, &paid, remaining, ferry);
            for &value_index in &order {
                if remaining <= 0 {
                    break;
                }
                if values[value_index] <= 0.0 {
                    continue;
                }
                let plan = paid[value_index];
                let reserved = plans[plan].reserved_budget;
                let mut wanted = targets[value_index];
                // Settle for the best pick the money covers rather than funding nothing at all.
                if wanted - reserved > remaining {
                    wanted = plan_value_target(t, &plans[plan], reserved + remaining).target;
                }
                let to_target = dynamic_cap.min((wanted - reserved).max(0));
                if to_target <= 0 || to_target > remaining {
                    continue;
                }
                plans[plan].reserved_budget += to_target;
                remaining -= to_target;
            }
            // Leftovers reach plans with something to spend them on first, then everyone else.
            let mut cap_pass = 0;
            while cap_pass < 2 && remaining > 0 {
                for &index in &order {
                    if remaining <= 0 {
                        break;
                    }
                    let plan = paid[index];
                    if cap_pass == 0 && (values[index] <= 0.0 || plans[plan].reserved_budget >= targets[index]) {
                        continue;
                    }
                    let capacity = (dynamic_cap - plans[plan].reserved_budget).max(0);
                    let addition = remaining.min(capacity);
                    plans[plan].reserved_budget += addition;
                    remaining -= addition;
                }
                cap_pass += 1;
            }
            if remaining > 0 {
                plans[paid[0]].reserved_budget += remaining;
            }
        }
    }

    let mut reclaimed: i64 = 0;
    let mut survivors: Vec<usize> = Vec::new();
    for &plan in &paid {
        if plans[plan].skipped {
            let mut freed = plans[plan].reserved_budget;
            // Skipping is banking: money funded for an urgently wanted hull stays banked (the
            // hull's price only); anything above it spreads as usual.
            if ferry.urgent && ferry.cost > 0 && ferry.plans.contains(&plans[plan].key) {
                let banked = freed.min(ferry.cost);
                state.held_funds = state.held_funds.max(0) + banked;
                freed -= banked;
            }
            reclaimed += freed;
            plans[plan].reserved_budget = 0;
            plans[plan].executed = false;
            plans[plan].complete = true;
        } else if !plans[plan].complete && (!t.random_surplus_funding || plans[plan].random_surplus_funded) {
            survivors.push(plan);
        }
    }
    if t.random_surplus_funding {
        spread_budget_within_cap(plans, &survivors, reclaimed, dynamic_cap);
    } else {
        spread_budget(plans, &survivors, reclaimed);
    }
}

// ----- borrowing and closing plans -----

/// `_borrowForCandidate(plans, planIndex, transactionCost)`: tops the plan up to `transaction_cost`
/// from live paid plans of its phase, each lending only what it holds above its own floor. On a
/// shortfall every loan is returned and the answer is false.
pub fn borrow_for_candidate(t: &Tunables, plans: &mut [Plan], plan_index: usize, transaction_cost: i64) -> bool {
    let mut needed = (transaction_cost - plans[plan_index].reserved_budget).max(0);
    if needed == 0 {
        return true;
    }
    let phase = plans[plan_index].phase;
    let mut borrowed: Vec<Borrow> = Vec::new();
    let mut index = 0;
    while index < plans.len() && needed > 0 {
        if index != plan_index {
            let donor = &plans[index];
            if !(donor.phase != phase || donor.complete || donor.skipped || !donor.has_paid) {
                // Lend only what the donor holds above its own capturer floor.
                let available = (donor.reserved_budget - plan_floor(t, donor)).max(0);
                let amount = needed.min(available);
                if amount > 0 {
                    let key = donor.key;
                    plans[index].reserved_budget -= amount;
                    plans[plan_index].reserved_budget += amount;
                    needed -= amount;
                    borrowed.push(Borrow { key, amount });
                }
            }
        }
        index += 1;
    }
    if needed > 0 {
        return_borrowed_budget(plans, plan_index, &borrowed);
        return false;
    }
    plans[plan_index].borrowed.extend(borrowed);
    true
}

/// `_returnBorrowedBudget(plans, plan, borrowed)`: hands each loan back to its donor (by key).
pub fn return_borrowed_budget(plans: &mut [Plan], plan_index: usize, borrowed: &[Borrow]) {
    for entry in borrowed {
        if let Some(donor) = plan_index_by_key(plans, entry.key) {
            plans[donor].reserved_budget += entry.amount;
        }
        let plan = &mut plans[plan_index];
        plan.reserved_budget = (plan.reserved_budget - entry.amount).max(0);
    }
}

/// `_restoreBorrowedBudget(plans, plan)`: returns every loan the plan holds.
pub fn restore_borrowed_budget(plans: &mut [Plan], plan_index: usize) {
    let borrowed = core::mem::take(&mut plans[plan_index].borrowed);
    return_borrowed_budget(plans, plan_index, &borrowed);
    plans[plan_index].borrowed = Vec::new();
}

/// `_releasePlanBudget(plans, planIndex, spent)`: keeps what was spent and (with
/// `RECYCLE_UNUSED_BUDGET`) spreads the rest over the other live plans of the phase.
pub fn release_plan_budget(t: &Tunables, plans: &mut [Plan], plan_index: usize, spent: i64) {
    let used = spent.max(0);
    let plan = &mut plans[plan_index];
    let remainder = (plan.reserved_budget - used).max(0);
    plan.reserved_budget = used;
    plan.borrowed = Vec::new();
    if t.recycle_unused_budget {
        let targets = remaining_budget_plans(t, plans, plan_index);
        spread_budget(plans, &targets, remainder);
    }
}

/// `_completePlan(plans, planIndex, spent)`: marks the plan done; a strategic hold returns its
/// loans and keeps the unspent rest, any other plan releases it.
pub fn complete_plan(t: &Tunables, plans: &mut [Plan], plan_index: usize, spent: i64) {
    plans[plan_index].complete = true;
    if plans[plan_index].strategic_hold {
        restore_borrowed_budget(plans, plan_index);
        let plan = &mut plans[plan_index];
        plan.reserved_budget = (plan.reserved_budget - spent.max(0)).max(0);
        plan.borrowed = Vec::new();
        return;
    }
    release_plan_budget(t, plans, plan_index, spent);
}

/// `_recordSuccessfulBuild(plans, planIndex, spent)`: marks the build confirmed and completes
/// the plan.
pub fn record_successful_build(t: &Tunables, plans: &mut [Plan], plan_index: usize, spent: i64) {
    plans[plan_index].executed = true;
    complete_plan(t, plans, plan_index, spent);
}

/// `_abandonPlan(plans, planIndex)`: returns the loans, clears the hold and selection flags and
/// completes the plan with nothing spent.
pub fn abandon_plan(t: &Tunables, plans: &mut [Plan], plan_index: usize) {
    restore_borrowed_budget(plans, plan_index);
    let plan = &mut plans[plan_index];
    plan.strategic_hold = false;
    plan.strategic_hold_eligible = false;
    plan.forced_build = false;
    plan.random_surplus_funded = false;
    plan.available = false;
    plan.selected = None;
    plan.executed = false;
    complete_plan(t, plans, plan_index, 0);
}

/// `_rejectPlanCandidate(plans, planIndex, candidateIndex)`: returns the loans and rejects the
/// candidate.
pub fn reject_plan_candidate(t: &Tunables, plans: &mut [Plan], plan_index: usize, candidate_index: usize) {
    restore_borrowed_budget(plans, plan_index);
    reject_candidate(t, &mut plans[plan_index], candidate_index);
}
