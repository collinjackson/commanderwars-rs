//! Plans: the planner's random stream, plan keys and order, what a factory offers
//! (`ProductionActionData`), candidates and plans, plan discovery, the production roster,
//! candidate rejection, enrichment, and the trapped-surface filter.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 2622-2949,
//! 3480-3597 and 4768-4930.
//!
//! Upstream asks the engine (`SimpleProductionSystem::getProductionActionData`, which runs the
//! factory action's `getStepData` script) for what each factory can build. Here the answer is
//! libaw's build menu for the building (AWBW's Base, Airport and Port lists, bans, lab units,
//! and the owner's CO price), in the order of Commander Wars' construction lists.

use super::snapshots::{movement_type, snapshot_unit, transport_units};
use super::tunables::Tunables;
use super::types::*;
use super::{finite_number, whole_count, PLANNER_UINT32_MAX, RNG_COUNTER_MULTIPLIER, RNG_LEFT_SHIFT_A, RNG_LEFT_SHIFT_B, RNG_RIGHT_SHIFT, RNG_UNBIASED_ATTEMPTS, SURFACE_PRODUCTION_MIN_ISLAND_SHARE, SURFACE_PRODUCTION_MIN_ISLAND_SIZE};
use crate::board::{IslandMaps, Islands};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::actions::{build_menu, Pos};
use libaw::data::{tables, MoveType, UnitType as U};
use libaw::{PlayerId, State};

// ----- the random stream -----

/// Upstream's planner state as far as `_nextPlannerRoll` reads it: the seed and how many draws
/// were taken.
///
/// Upstream seeds from `SimpleProductionSystem::deriveCounterpointSeed` (SHA-256 of the game's
/// map hash, the player and the day) and keeps the draw counter in its saved state for the day.
/// A bot here keeps nothing between decisions, so the seed is a hash of what the view shows that
/// stays fixed through the day (the day, the player to move, the map's size and terrain; see
/// [`PlannerRng::from_state`]) and each decision starts at draw 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannerRng {
    pub seed: u32,
    pub draw_counter: u32,
}

impl PlannerRng {
    pub fn new(seed: u32) -> PlannerRng {
        PlannerRng { seed, draw_counter: 0 }
    }

    /// The seed for the player to move today: 32-bit FNV-1a over the day, the player, the map's
    /// width and height and every tile's terrain id.
    pub fn from_state(s: &State) -> PlannerRng {
        let mut h: u32 = 0x811c_9dc5;
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u32;
                h = h.wrapping_mul(0x0100_0193);
            }
        };
        mix(&s.day.to_le_bytes());
        mix(&s.current.to_le_bytes());
        mix(&s.width.to_le_bytes());
        mix(&s.height.to_le_bytes());
        for &t in &s.terrain {
            mix(&t.to_le_bytes());
        }
        PlannerRng::new(h)
    }

    /// `_nextPlannerRoll(state, upperExclusive)`: a uniform whole number in 0..upper (0 when
    /// upper is at most 1, without drawing), upper capped at `MAX_RANDOM_WEIGHT`. Counter-mode
    /// xorshift; a draw in the biased tail is redrawn, up to `RNG_UNBIASED_ATTEMPTS` times.
    pub fn next_planner_roll(&mut self, t: &Tunables, upper_exclusive: f64) -> u64 {
        let upper = libm::floor(finite_number(upper_exclusive, 0.0));
        if upper <= 1.0 {
            return 0;
        }
        let upper = upper.min(t.random_weight_limit()) as u64;
        let span = PLANNER_UINT32_MAX as u64 + 1;
        let limit = span / upper * upper;
        let mut value: u32 = 0;
        for _ in 0..RNG_UNBIASED_ATTEMPTS {
            let counter = self.draw_counter;
            value = self.seed ^ counter.wrapping_add(1).wrapping_mul(RNG_COUNTER_MULTIPLIER);
            value ^= value << RNG_LEFT_SHIFT_A;
            value ^= value >> RNG_RIGHT_SHIFT;
            value ^= value << RNG_LEFT_SHIFT_B;
            self.draw_counter = self.draw_counter.wrapping_add(1);
            if (value as u64) < limit {
                break;
            }
        }
        value as u64 % upper
    }
}

// ----- plan keys -----

/// `_planKey(x, y, actionId)`.
pub fn plan_key(x: u16, y: u16) -> PlanKey {
    (x, y)
}

/// `_planIndexByKey(plans, key)`; upstream's -1 is `None`.
pub fn plan_index_by_key(plans: &[Plan], key: PlanKey) -> Option<usize> {
    plans.iter().position(|p| p.key == key)
}

/// `_planByKey(plans, key)`.
pub fn plan_by_key(plans: &[Plan], key: PlanKey) -> Option<&Plan> {
    plan_index_by_key(plans, key).map(|i| &plans[i])
}

/// `_findPlan(state, x, y, actionId)`.
pub fn find_plan(plans: &[Plan], x: u16, y: u16) -> Option<&Plan> {
    plan_by_key(plans, plan_key(x, y))
}

/// `_sortPlans(plans)`: by x, then y, then action id (one action here). Stable, as V8's sort.
pub fn sort_plans(plans: &mut [Plan]) {
    plans.sort_by_key(|p| (p.x, p.y));
}

/// `_isKnownDomain(domain)`.
pub fn is_known_domain(domain: Domain) -> bool {
    domain != Domain::Unknown
}

// ----- what a factory offers -----

/// The AWBW units in the order of Commander Wars' construction lists (`FACTORY.constructionList`,
/// `AIRPORT.constructionList`, `HARBOUR.constructionList` in resources/scripts/building), which
/// is the order `ACTION_BUILD_UNITS.getStepData` lists them for an AI player. Commander Wars units
/// AWBW lacks are left out (Motorbike, Sniper, Flare, Anti-Tank Cannon, Duster, Transport Plane,
/// Gunboat, Cannonboat, Torpedo Boat, Frigate, Destroyer, Battlecruiser).
pub const CONSTRUCTION_ORDER: [U; 25] = [
    // FACTORY: INFANTRY, MECH, RECON, APC, ARTILLERY, LIGHT_TANK, FLAK, HEAVY_TANK, NEOTANK,
    // MISSILE, ROCKETTHROWER, MEGATANK, PIPERUNNER
    U::Infantry, U::Mech, U::Recon, U::APC, U::Artillery, U::Tank, U::AntiAir, U::MdTank, U::Neotank, U::Missile, U::Rocket, U::MegaTank, U::Piperunner,
    // AIRPORT: T_HELI, K_HELI, BOMBER, FIGHTER, STEALTHBOMBER, BLACK_BOMB
    U::TCopter, U::BCopter, U::Bomber, U::Fighter, U::Stealth, U::BlackBomb,
    // HARBOUR: BLACK_BOAT, LANDER, CRUISER, SUBMARINE, BATTLESHIP, AIRCRAFTCARRIER
    U::BlackBoat, U::Lander, U::Cruiser, U::Sub, U::Battleship, U::Carrier,
];

/// The Commander Wars unit id (`Unit::getUnitID`) of an AWBW unit, for the places upstream
/// compares id strings.
pub fn cw_id(kind: U) -> &'static str {
    match kind {
        U::Infantry => "INFANTRY",
        U::Mech => "MECH",
        U::Recon => "RECON",
        U::APC => "APC",
        U::Artillery => "ARTILLERY",
        U::Tank => "LIGHT_TANK",
        U::AntiAir => "FLAK",
        U::MdTank => "HEAVY_TANK",
        U::Neotank => "NEOTANK",
        U::Missile => "MISSILE",
        U::Rocket => "ROCKETTHROWER",
        U::MegaTank => "MEGATANK",
        U::Piperunner => "PIPERUNNER",
        U::TCopter => "T_HELI",
        U::BCopter => "K_HELI",
        U::Bomber => "BOMBER",
        U::Fighter => "FIGHTER",
        U::Stealth => "STEALTHBOMBER",
        U::BlackBomb => "BLACK_BOMB",
        U::BlackBoat => "BLACK_BOAT",
        U::Lander => "LANDER",
        U::Cruiser => "CRUISER",
        U::Sub => "SUBMARINE",
        U::Battleship => "BATTLESHIP",
        U::Carrier => "AIRCRAFTCARRIER",
    }
}

fn construction_rank(kind: U) -> usize {
    CONSTRUCTION_ORDER.iter().position(|&k| k == kind).unwrap_or(CONSTRUCTION_ORDER.len())
}

/// `Building::getConstructionList()` with `Player::getCosts(id, position)`: what the building's
/// owner can build there (libaw's build menu: the building's classes, bans, lab units) and at
/// what price, in construction-list order. Empty for a building that builds nothing.
pub fn construction_list(s: &State, at: Pos) -> Vec<(U, i64)> {
    let mut list = build_menu(s, at);
    list.sort_by_key(|&(k, _)| construction_rank(k));
    list
}

/// `Building::getActionList().contains(ACTION_BUILD_UNITS)`: whether the building produces. Only
/// factories (and, under Hachi's super power, cities) have a build menu in AWBW; a factory whose
/// whole list is banned reports no valid production data upstream either, so it reads the same.
pub fn has_build_action(s: &State, at: Pos) -> bool {
    !build_menu(s, at).is_empty()
}

/// `Player::calcIncome()`: the funds the player's properties pay each day (libaw's turn-start
/// income: income properties times funds per property plus the CO's bonus, or a practice quota's
/// fixed income).
pub fn calc_income(s: &State, pid: PlayerId) -> i64 {
    let props = s.buildings.values().filter(|b| b.owner == Some(pid) && libaw::rules::is_income_property(b.terrain)).count() as i64;
    let co = s.player(pid).map(|p| p.co).unwrap_or(libaw::data::Co::NoCO);
    let fpp = if s.funds_per_property > 0 { s.funds_per_property + libaw::co::property_fund_increase(&co) } else { 0 };
    s.quotas.iter().find(|q| q.player == pid).and_then(|q| q.income).unwrap_or(props * fpp)
}

/// Upstream's `ProductionActionData` (ai/productionSystem/productionactiondata.cpp): one
/// factory's build list for its owner.
#[derive(Clone, Debug, PartialEq)]
pub struct ProductionActionData {
    pub x: u16,
    pub y: u16,
    pub action_id: &'static str,
    /// `getActionAvailable()`: `ACTION_BUILD_UNITS.canBePerformed` (no unit on the factory, the
    /// unit limit not reached, something affordable).
    pub action_available: bool,
    pub unit_ids: Vec<U>,
    /// What the owner pays (`Player::getCosts`).
    pub transaction_costs: Vec<i64>,
    /// The cost, or the base cost for a free unit.
    pub strategic_values: Vec<i64>,
    /// Affordable with the owner's funds.
    pub enabled_list: Vec<bool>,
    /// `getLegalIgnoringFundsList()` (TheMasterCreed's f8855346): buildable whatever the funds;
    /// his `ACTION_BUILD_UNITS` marks every listed unit so.
    pub legal_ignoring_funds_list: Vec<bool>,
}

/// `SimpleProductionSystem::getProductionActionData(building, ACTION_BUILD_UNITS)`: `None` unless
/// `me` owns the building and it builds something.
pub fn production_action_data(s: &State, me: PlayerId, at: Pos) -> Option<ProductionActionData> {
    let b = s.buildings.get(&at)?;
    if b.owner != Some(me) {
        return None;
    }
    let list = construction_list(s, at);
    if list.is_empty() {
        return None;
    }
    let funds = s.player(me).map_or(0, |p| p.funds);
    let unit_ids: Vec<U> = list.iter().map(|&(k, _)| k).collect();
    let transaction_costs: Vec<i64> = list.iter().map(|&(_, c)| c).collect();
    let strategic_values = list.iter().map(|&(k, c)| if c == 0 { tables().unit(k).cost as i64 } else { c }).collect();
    let enabled_list: Vec<bool> = transaction_costs.iter().map(|&c| c <= funds).collect();
    let action_available = s.unit_at(at.0, at.1).is_none() && !libaw::rules::at_unit_limit(s, me) && enabled_list.iter().any(|&e| e);
    let legal_ignoring_funds_list = alloc::vec![true; enabled_list.len()];
    Some(ProductionActionData { x: at.0, y: at.1, action_id: ACTION_BUILD_UNITS, action_available, unit_ids, transaction_costs, strategic_values, enabled_list, legal_ignoring_funds_list })
}

// ----- candidates and plans -----

/// `_copyProductionCandidates(data)`.
pub fn copy_production_candidates(t: &Tunables, data: &ProductionActionData) -> Vec<Candidate> {
    let length = data.unit_ids.len().min(data.transaction_costs.len()).min(data.strategic_values.len()).min(data.enabled_list.len()).min(t.plan_candidate_limit());
    let mut ordinals = [0usize; U::COUNT];
    let mut candidates = Vec::with_capacity(length);
    for index in 0..length {
        let id = data.unit_ids[index];
        let ordinal = ordinals[id as usize];
        ordinals[id as usize] = ordinal + 1;
        candidates.push(Candidate {
            id,
            ordinal,
            transaction_cost: data.transaction_costs[index],
            strategic_value: data.strategic_values[index].max(1),
            enabled: data.enabled_list[index],
            legal_ignoring_funds: data.legal_ignoring_funds_list.get(index).copied().unwrap_or(data.enabled_list[index]),
            domain: Domain::Unknown,
            can_capture: false,
            is_transporter: false,
            is_aa_specialist: false,
            counts_toward_aa_target: false,
            is_indirect: false,
            can_transport_tank: false,
            is_ground_ferry: false,
            ferry_capacity: 0.0,
            indirect_stacked: false,
            intrinsic_mobility_factor: 1.0,
            base_combat_score: 0.0,
            static_defense_score: 0.0,
            static_raw_defense_score: 0.0,
            static_combat_factor: 1.0,
            offense_profile: Vec::new(),
            coverage_profile: Vec::new(),
            air_coverage_delta: 0.0,
            deployment_turns: 0.0,
            deployment_known: false,
            deployment_unreachable: false,
            purchase_utility: 0.0,
            turn_one_priority: false,
            urgent_ferry: false,
            score_data: None,
            plan_index: None,
        });
    }
    candidates
}

/// `_planCostKinds(candidates)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CostKinds {
    pub has_paid: bool,
    pub has_free: bool,
    pub free_only: bool,
}

/// `_planCostKinds(candidates)`: whether the plan has paid and free candidates (unknown costs
/// skipped).
pub fn plan_cost_kinds(candidates: &[Candidate]) -> CostKinds {
    let mut has_paid = false;
    let mut has_free = false;
    for candidate in candidates {
        if candidate.transaction_cost < 0 {
            continue;
        }
        if candidate.transaction_cost == 0 {
            has_free = true;
        } else {
            has_paid = true;
        }
    }
    CostKinds { has_paid, has_free, free_only: has_free && !has_paid }
}

/// `_refreshPlanCostKinds(plan)`.
pub fn refresh_plan_cost_kinds(plan: &mut Plan) {
    let k = plan_cost_kinds(&plan.candidates);
    plan.has_paid = k.has_paid;
    plan.has_free = k.has_free;
    plan.free_only = k.free_only;
}

/// `_newPlan(data, phase)`.
pub fn new_plan(t: &Tunables, data: &ProductionActionData, phase: Phase) -> Plan {
    let candidates = copy_production_candidates(t, data);
    let rejected = candidates.iter().enumerate().filter(|(_, c)| c.transaction_cost < 0).map(|(i, _)| i).collect();
    let mut plan = Plan {
        key: plan_key(data.x, data.y),
        x: data.x,
        y: data.y,
        action_id: data.action_id,
        phase,
        reserved_budget: 0,
        free_only: false,
        has_paid: false,
        has_free: false,
        skipped: false,
        strategic_hold_eligible: false,
        strategic_hold: false,
        forced_build: false,
        random_surplus_funded: false,
        value_reach: 0,
        available: data.action_available,
        allow_capper_borrow: false,
        borrowed: Vec::new(),
        candidates,
        order: Vec::new(),
        rejected,
        selected: None,
        executed: false,
        complete: false,
        enemy_distance: None,
    };
    refresh_plan_cost_kinds(&mut plan);
    plan
}

/// `_discoverPlans(system, ai, buildings, phase, knownKeys)`: a plan per available factory of
/// `me` among `buildings` (factories by x then y), not already among `known_keys`, at most
/// `MAX_PLAN_COUNT`. Every AWBW production action is `ACTION_BUILD_UNITS`, so the special phase
/// finds nothing.
pub fn discover_plans(t: &Tunables, s: &State, me: PlayerId, buildings: &[Pos], phase: Phase, known_keys: &[PlanKey]) -> Vec<Plan> {
    let mut records: Vec<Pos> = buildings.iter().copied().filter(|p| s.buildings.get(p).is_some_and(|b| b.owner == Some(me))).collect();
    records.sort_by(|l, r| if l.0 != r.0 { l.0.cmp(&r.0) } else { l.1.cmp(&r.1) });
    let mut plans: Vec<Plan> = Vec::new();
    let mut seen: Vec<PlanKey> = known_keys.to_vec();
    let plan_limit = t.plan_count_limit();
    for at in records {
        if plans.len() >= plan_limit {
            break;
        }
        // The building's action list: `ACTION_BUILD_UNITS` for a factory, nothing else.
        if !has_build_action(s, at) {
            continue;
        }
        let is_ordinary = true;
        if (phase == Phase::Ordinary) != is_ordinary {
            continue;
        }
        let key = plan_key(at.0, at.1);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let Some(data) = production_action_data(s, me, at) else { continue };
        if !data.action_available {
            continue;
        }
        let plan = new_plan(t, &data, phase);
        if !plan.candidates.is_empty() {
            plans.push(plan);
        }
    }
    sort_plans(&mut plans);
    plans
}

/// `_matchUnitIds(map, fallback)`: every unit type some player of the match may build (each
/// player's build list: AWBW's units minus the game's bans), sorted; `fallback` if none.
pub fn match_unit_ids(s: &State, fallback: &[U]) -> Vec<U> {
    let ids: Vec<U> = if s.players.is_empty() { Vec::new() } else { U::ALL.iter().copied().filter(|k| !s.banned.contains(k)).collect() };
    if ids.is_empty() {
        return fallback.to_vec();
    }
    ids
}

// ----- the production roster -----

/// `_productionRoster(system, ai, buildings)`: everything `me`'s factories among `buildings` can
/// build (affordable or not), read factory by factory in the given order.
pub fn production_roster(t: &Tunables, s: &State, me: PlayerId, buildings: &[Pos]) -> Roster {
    let mut roster = Roster::default();
    let floor = whole_count(t.factory_floor) as i64;
    let mut seen = NO_FLAGS;
    for &at in buildings {
        if !s.buildings.get(&at).is_some_and(|b| b.owner == Some(me)) || !has_build_action(s, at) {
            continue;
        }
        let Some(data) = production_action_data(s, me, at) else { continue };
        let mut facility_capper: i64 = -1;
        for (index, &id) in data.unit_ids.iter().enumerate() {
            let cost = data.transaction_costs[index];
            if cost < 0 {
                continue;
            }
            let domain = Domain::of(id);
            let capture = super::snapshots::can_capture(id);
            let transporter = super::snapshots::is_transporter(id);
            if !seen[id as usize] {
                seen[id as usize] = true;
                roster.unit_ids.push(id);
            }
            if roster.cheapest_cost[id as usize].is_none_or(|c| cost < c) {
                roster.cheapest_cost[id as usize] = Some(cost);
            }
            roster.domains.set(domain, true);
            // Every dock that can build a hull, whether or not the engine will let it today.
            if transporter {
                roster.transports.push(RosterTransport {
                    id,
                    cost,
                    domain,
                    move_type: movement_type(id),
                    cargo_ids: transport_units(id),
                    x: at.0,
                    y: at.1,
                    key: plan_key(at.0, at.1),
                });
            }
            if domain != Domain::Ground {
                continue;
            }
            roster.ground_ids[id as usize] = true;
            if !capture {
                continue;
            }
            roster.capper_ids[id as usize] = true;
            if facility_capper < 0 || cost < facility_capper {
                facility_capper = cost;
            }
            if roster.capper.is_none_or(|(_, c)| cost < c) {
                roster.capper = Some((id, cost));
            }
        }
        if facility_capper >= 0 {
            roster.homes.push(at);
            roster.floor_total += facility_capper.max(floor);
        }
    }
    // A hull is only a ferry relative to the full ground roster.
    for transport in &roster.transports {
        if super::combat::carries_any_of(&transport.cargo_ids, &roster.ground_ids) {
            roster.carriers[transport.id as usize] = true;
        }
    }
    roster
}

// ----- rejection and enrichment -----

/// `_candidateRejected(plan, candidateIndex)`.
pub fn candidate_rejected(plan: &Plan, candidate_index: usize) -> bool {
    plan.rejected.contains(&candidate_index)
}

/// `_rejectCandidate(plan, candidateIndex)`.
pub fn reject_candidate(t: &Tunables, plan: &mut Plan, candidate_index: usize) {
    if !candidate_rejected(plan, candidate_index) && plan.rejected.len() < t.plan_candidate_limit() {
        plan.rejected.push(candidate_index);
    }
    if plan.selected == Some(candidate_index) {
        plan.selected = None;
    }
}

/// `_enrichPlanCandidates(system, plans, enemyIds, armoredIds, airIds, damageCache)`: a snapshot
/// for every candidate not rejected, valued at its strategic value.
pub fn enrich_plan_candidates(t: &Tunables, plans: &mut [Plan], enemy_ids: &[U], armored_ids: &[U], air_ids: &[U]) {
    for plan in plans.iter_mut() {
        for candidate_index in 0..plan.candidates.len() {
            if candidate_rejected(plan, candidate_index) {
                continue;
            }
            let candidate = &mut plan.candidates[candidate_index];
            let snapshot = snapshot_unit(t, candidate.id, candidate.strategic_value as f64, enemy_ids, armored_ids, air_ids);
            candidate.domain = snapshot.domain;
            candidate.can_capture = snapshot.can_capture;
            candidate.is_transporter = snapshot.is_transporter;
            candidate.score_data = Some(snapshot);
            candidate.plan_index = Some(candidate_index);
        }
    }
}

/// `IslandMap::getIslandSize(getIsland(x, y))` as Commander Wars counts it: the tiles carrying the
/// same island number, which for an impassable tile (-1) is every impassable tile.
pub fn island_size(s: &State, islands: &Islands, p: Pos) -> f64 {
    let i = islands.get(s, p);
    if i < 0 {
        islands.id.iter().filter(|&&v| v == i).count() as f64
    } else {
        islands.size[i as usize] as f64
    }
}

/// `_filterTrappedSurfaceCandidates(system, ai, plans)`: rejects a ground or naval candidate whose
/// island at the factory is under `SURFACE_PRODUCTION_MIN_ISLAND_SIZE` tiles, or under
/// `SURFACE_PRODUCTION_MIN_ISLAND_SHARE` of the plan's average surface island.
pub fn filter_trapped_surface_candidates(t: &Tunables, s: &State, islands: &mut IslandMaps, plans: &mut [Plan]) {
    let mut island_sizes: BTreeMap<(MoveType, Pos), f64> = BTreeMap::new();
    for plan in plans.iter_mut() {
        let mut surface: Vec<(usize, f64)> = Vec::new();
        let mut total_island_size = 0.0;
        for candidate_index in 0..plan.candidates.len() {
            if candidate_rejected(plan, candidate_index) {
                continue;
            }
            let candidate = &plan.candidates[candidate_index];
            if !matches!(candidate.domain, Domain::Ground | Domain::Hover | Domain::Naval) {
                continue;
            }
            let mt = movement_type(candidate.id);
            let at = (plan.x, plan.y);
            let size = *island_sizes.entry((mt, at)).or_insert_with(|| island_size(s, islands.of(s, mt), at).max(0.0));
            surface.push((candidate_index, size));
            total_island_size += size;
        }
        if surface.is_empty() {
            continue;
        }
        let minimum_relative_size = total_island_size / surface.len() as f64 * SURFACE_PRODUCTION_MIN_ISLAND_SHARE;
        for (index, size) in surface {
            if size < SURFACE_PRODUCTION_MIN_ISLAND_SIZE || size < minimum_relative_size {
                reject_candidate(t, plan, index);
            }
        }
    }
}
