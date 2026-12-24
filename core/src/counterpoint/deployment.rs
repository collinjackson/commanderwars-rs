//! Deployment time (TheMasterCreed's 29a2ba88): how many turns a candidate built at a factory
//! needs to bring the nearest enemy of each threat it answers into its firing band, which the
//! marginal purchase utility uses in place of intrinsic mobility once known.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, `_deploymentTarget` to
//! `_estimateCandidateDeployment`, and the engine side,
//! `SimpleProductionSystem::estimateCounterpointDeploymentTurns` in
//! ai/productionSystem/simpleproductionsystem.cpp, LGPL-3.0, fork branch
//! `ai/counterpoint-improvements`). The path search runs over libaw's movement costs (weather and
//! CO included, units ignored, as upstream's `getMovementCosts`).

use super::combat::has_indirect_channel;
use super::tunables::Tunables;
use super::types::*;
use super::{clamp, finite_number, PLANNER_VALUE_MAX};
use alloc::collections::BinaryHeap;
use alloc::vec::Vec;
use core::cmp::Reverse;
use libaw::actions::Pos;
use libaw::data::{tables, UnitType};
use libaw::rules::{is_indirect, movement_range, step_cost};
use libaw::{Hp, PlayerId, State, Unit};

/// `COUNTERPOINT_DEPLOYMENT_UNKNOWN` / `DEPLOYMENT_UNKNOWN`.
pub const DEPLOYMENT_UNKNOWN: i64 = -1;
/// `COUNTERPOINT_DEPLOYMENT_UNREACHABLE` / `DEPLOYMENT_UNREACHABLE`.
pub const DEPLOYMENT_UNREACHABLE: i64 = -2;

/// The engine side upstream's context reaches through `deploymentSystem` (the production
/// system, with `getDummyUnit` and the path query): the board and the player building.
#[derive(Clone, Copy)]
pub struct DeploymentSystem<'a> {
    pub s: &'a State,
    pub me: PlayerId,
}

/// `deploymentCache`'s key: unit, factory, target, firing band, indirect, node limit (upstream's
/// also names the movement type, which the unit fixes).
pub type DeploymentKey = (UnitType, Pos, Pos, i64, i64, bool, usize);

/// A fresh unit of the kind for the player at the tile (`getCounterpointUnit` placed on the start).
pub(crate) fn dummy_unit(me: PlayerId, kind: UnitType, at: Pos) -> Unit {
    let info = tables().unit(kind);
    Unit {
        id: u32::MAX,
        owner: me,
        kind,
        x: at.0,
        y: at.1,
        hp: Hp::exact(100),
        fuel: info.fuel as i32,
        ammo: info.ammo as i32,
        moved: false,
        stunned: false,
        carried_by: None,
        cargo: Vec::new(),
        dived: false,
    }
}

/// `SimpleProductionSystem::estimateCounterpointDeploymentTurns(startX, startY, unitId, targetX,
/// targetY, effectiveMinRange, effectiveMaxRange, pureIndirect, maxExpandedNodes)`: Dijkstra from
/// the factory over the unit's movement costs, expanding at most `max_expanded_nodes` tiles, to
/// the first tile whose distance to the target is within the band; the turns that path takes.
/// Since TheMasterCreed's f8855346 the search counts whole turns: a cost is `turn * (movement +
/// 1) + spent`, a step that does not fit in this turn's movement starts the next, and a tile
/// costing more than the movement is impassable. An indirect that cannot move and fire (every
/// AWBW indirect) takes one more turn unless it fires from the factory. 1 when the start is in band; `DEPLOYMENT_UNKNOWN`
/// when the search hits its limit or the input is bad; `DEPLOYMENT_UNREACHABLE` when no tile in
/// band can be reached.
#[allow(clippy::too_many_arguments)]
pub fn estimate_counterpoint_deployment_turns(s: &State, me: PlayerId, start: Pos, unit_id: UnitType, target: Pos, effective_min_range: i64, effective_max_range: i64, pure_indirect: bool, max_expanded_nodes: usize) -> i64 {
    let (width, height) = (s.width as i64, s.height as i64);
    let on_map = |x: i64, y: i64| x >= 0 && y >= 0 && x < width && y < height;
    if max_expanded_nodes == 0 {
        return DEPLOYMENT_UNKNOWN;
    }
    if !on_map(start.0 as i64, start.1 as i64) || !on_map(target.0 as i64, target.1 as i64) || effective_min_range < 1 || effective_max_range < effective_min_range {
        return DEPLOYMENT_UNKNOWN;
    }
    let in_firing_band = |x: i64, y: i64| {
        let distance = (x - target.0 as i64).abs() + (y - target.1 as i64).abs();
        distance >= effective_min_range && distance <= effective_max_range
    };
    if in_firing_band(start.0 as i64, start.1 as i64) {
        return 1;
    }
    let unit = dummy_unit(me, unit_id, start);
    let movement_points = movement_range(s, &unit) as i64;
    let can_move_and_fire = !is_indirect(unit_id);
    if movement_points <= 0 {
        return DEPLOYMENT_UNKNOWN;
    }
    let tile_count = (width * height) as usize;
    if width <= 0 || height <= 0 {
        return DEPLOYMENT_UNKNOWN;
    }
    let node_limit = max_expanded_nodes.min(tile_count);
    let movement_span = movement_points + 1;
    let mut distances = alloc::vec![i64::MAX; tile_count];
    // Lowest cost first, then the lowest index, as upstream's priority queue.
    let mut pending: BinaryHeap<Reverse<(i64, usize)>> = BinaryHeap::new();
    let start_index = (start.1 as i64 * width + start.0 as i64) as usize;
    distances[start_index] = 0;
    pending.push(Reverse((0, start_index)));
    let mut expanded = 0usize;
    const DIRECTIONS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    while let Some(Reverse((cost, index))) = pending.pop() {
        if cost != distances[index] {
            continue;
        }
        if expanded >= node_limit {
            return DEPLOYMENT_UNKNOWN;
        }
        expanded += 1;
        let x = index as i64 % width;
        let y = index as i64 / width;
        if in_firing_band(x, y) {
            let mut turns = cost / movement_span + 1;
            if pure_indirect && index != start_index && !can_move_and_fire {
                turns += 1;
            }
            return turns.min(i32::MAX as i64);
        }
        for (dx, dy) in DIRECTIONS {
            let (next_x, next_y) = (x + dx, y + dy);
            if !on_map(next_x, next_y) {
                continue;
            }
            let Some(movement_cost) = step_cost(s, &unit, s.terrain_at(next_x as u16, next_y as u16)) else { continue };
            let movement_cost = movement_cost as i64;
            if movement_cost > movement_points {
                continue;
            }
            let current_turn = cost / movement_span;
            let movement_spent = cost % movement_span;
            let next_cost = if movement_spent + movement_cost <= movement_points { current_turn * movement_span + movement_spent + movement_cost } else { (current_turn + 1) * movement_span + movement_cost };
            let next_index = (next_y * width + next_x) as usize;
            if next_cost < distances[next_index] {
                distances[next_index] = next_cost;
                pending.push(Reverse((next_cost, next_index)));
            }
        }
    }
    DEPLOYMENT_UNREACHABLE
}

/// `_deploymentTarget(context, plan, unitId)` (`plan`: the factory's position): the enemy unit of the type nearest the factory
/// (Manhattan; ties to the lower x, then y), cached per factory and type.
pub fn deployment_target(context: &mut PlanningContext, plan: Pos, unit_id: UnitType) -> Option<Pos> {
    let key = (plan, unit_id);
    if let Some(&cached) = context.deployment_target_cache.get(&key) {
        return cached;
    }
    let mut best: Option<Pos> = None;
    let mut best_distance = PLANNER_VALUE_MAX as i64;
    for &(id, x, y) in &context.deployment_enemies {
        if id != unit_id {
            continue;
        }
        let distance = (plan.0 as i64 - x as i64).abs() + (plan.1 as i64 - y as i64).abs();
        let better = match best {
            None => true,
            Some(b) => distance < best_distance || (distance == best_distance && (x < b.0 || (x == b.0 && y < b.1))),
        };
        if better {
            best = Some((x, y));
            best_distance = distance;
        }
    }
    context.deployment_target_cache.insert(key, best);
    best
}

/// `_deploymentNodeLimit(context)`: the map's tile count, at most `MAX_DEPLOYMENT_PATH_NODES`.
pub fn deployment_node_limit(t: &Tunables, context: &PlanningContext) -> usize {
    context.deployment_tiles.min(t.deployment_path_nodes_limit())
}

/// `_deploymentQuery(candidate, plan, context, target, minRange, maxRange)`: the engine's estimate,
/// cached; `DEPLOYMENT_UNKNOWN` without the engine, past `MAX_DEPLOYMENT_PATH_QUERIES` fresh
/// queries, or for any answer that is neither positive nor unreachable.
pub fn deployment_query(t: &Tunables, system: Option<&DeploymentSystem>, candidate: &Candidate, plan: Pos, context: &mut PlanningContext, target: Pos, min_range: i64, max_range: i64) -> i64 {
    let Some(system) = system else { return DEPLOYMENT_UNKNOWN };
    let node_limit = deployment_node_limit(t, context);
    if node_limit == 0 {
        return DEPLOYMENT_UNKNOWN;
    }
    let key: DeploymentKey = (candidate.id, plan, target, min_range, max_range, candidate.is_indirect, node_limit);
    if let Some(&cached) = context.deployment_cache.get(&key) {
        return cached;
    }
    if context.deployment_queries >= t.deployment_path_queries_limit() {
        context.deployment_budget_exhausted = true;
        return DEPLOYMENT_UNKNOWN;
    }
    context.deployment_queries += 1;
    let mut result = estimate_counterpoint_deployment_turns(system.s, system.me, plan, candidate.id, target, min_range, max_range, candidate.is_indirect, node_limit);
    if result <= 0 && result != DEPLOYMENT_UNREACHABLE {
        result = DEPLOYMENT_UNKNOWN;
    }
    context.deployment_cache.insert(key, result);
    result
}

/// `_estimateCandidateDeployment(candidate, plan, context)`: samples up to
/// `DEPLOYMENT_TARGET_SAMPLE` threats of the candidate's coverage profile that have an enemy on
/// the board, and sets `deploymentTurns` to the static-weighted mean of the known answers (at
/// least 1); with none known and every sample unreachable, the candidate is known unreachable.
pub fn estimate_candidate_deployment(t: &Tunables, system: Option<&DeploymentSystem>, candidate: &mut Candidate, plan: Pos, context: &mut PlanningContext) {
    candidate.deployment_turns = 0.0;
    candidate.deployment_known = false;
    candidate.deployment_unreachable = false;
    if candidate.coverage_profile.is_empty() || context.static_threats.is_empty() {
        return;
    }
    let Some(data) = candidate.score_data.as_ref() else { return };
    if context.deployment_queries >= t.deployment_path_queries_limit() {
        context.deployment_budget_exhausted = true;
        return;
    }
    let min_range = (libm::floor(finite_number(data.min_range, 1.0)) as i64).max(1);
    let range_delta = if has_indirect_channel(data) { context.indirect_range_deltas[candidate.id as usize] } else { 0.0 };
    let max_range = min_range.max(libm::floor(finite_number(data.max_range, min_range as f64) + range_delta) as i64);
    let sample_limit = t.deployment_target_sample_limit();
    let mut sampled = 0usize;
    let mut unreachable = 0usize;
    let mut total_weight = 0.0;
    let mut weighted_turns = 0.0;
    let profile = candidate.coverage_profile.clone();
    for entry in &profile {
        if sampled >= sample_limit {
            break;
        }
        if entry.threat_index >= context.static_threats.len() {
            continue;
        }
        let threat_id = context.static_threats[entry.threat_index].id;
        let Some(target) = deployment_target(context, plan, threat_id) else { continue };
        sampled += 1;
        let result = deployment_query(t, system, candidate, plan, context, target, min_range, max_range);
        if result > 0 {
            let weight = finite_number(entry.static_weight, 0.0).max(0.0);
            weighted_turns += weight * result as f64;
            total_weight += weight;
        } else if result == DEPLOYMENT_UNREACHABLE {
            unreachable += 1;
        }
    }
    if total_weight > 0.0 {
        candidate.deployment_turns = clamp(weighted_turns / total_weight, 1.0, PLANNER_VALUE_MAX);
        candidate.deployment_known = true;
    } else if sampled > 0 && unreachable == sampled {
        candidate.deployment_known = true;
        candidate.deployment_unreachable = true;
    }
}

/// The marginal utility's mobility factor since 29a2ba88: intrinsic mobility while the deployment
/// is unknown; `DEPLOYMENT_UNREACHABLE_FACTOR` when known unreachable; else
/// `1 / (1 + DEPLOYMENT_TURN_WEIGHT * (turns - 1))`, at least `DEPLOYMENT_FACTOR_FLOOR`.
pub fn deployment_factor(t: &Tunables, candidate: &Candidate) -> f64 {
    if !candidate.deployment_known {
        return candidate.intrinsic_mobility_factor;
    }
    if candidate.deployment_unreachable {
        return clamp(t.deployment_unreachable_factor, 0.0, 1.0);
    }
    let floor = clamp(t.deployment_factor_floor, 0.0, 1.0);
    clamp(1.0 / (1.0 + t.deployment_turn_weight.max(0.0) * (candidate.deployment_turns - 1.0).max(0.0)), floor, 1.0)
}
