//! The planning context: own counts, tank ferry stats, the COs' indirect range deltas, the map
//! context (shared islands, buildings on enemy islands), the transport context,
//! `_planningContext` itself, the ferry context (which hulls can deliver a capturer to targets
//! it cannot walk to), transport admission, and the capture targets.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 3598-4276.
//! `CoreAI::shareIslandWithEnemy`, `getBuildingCountsOnEnemyIslands`, `onSameIsland` and
//! `getIslandSize` (ai/coreai.cpp, ai/islandmap.cpp, Robosturm) are ported here on core's
//! [`IslandMaps`].

use super::combat::*;
use super::plans::{match_unit_ids, production_roster, PlannerRng};
use super::snapshots::*;
use super::tunables::Tunables;
use super::types::*;
use super::{clamp, GROUND_TRANSPORT_MIN_CAPPERS};
use crate::board::{building_kind, is_production, IslandMaps, Islands};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::MoveType;
use libaw::{PlayerId, State, Unit};

/// What upstream's planning entry points are handed (`buildUnitSimpleProductionSystem(system, ai,
/// buildings, units, enemyUnits, enemyBuildings, map)`), with the map as libaw's state.
#[derive(Clone, Copy)]
pub struct PlanningInputs<'a> {
    pub s: &'a State,
    /// The player planning (`ai.getPlayer()`).
    pub me: PlayerId,
    /// `buildings`: the player's buildings, row by row (`Player::getBuildings`: y, then x).
    pub buildings: &'a [Pos],
    /// `units`: the player's units on the map, row by row (`Player::getUnits`).
    pub units: &'a [&'a Unit],
    /// `enemyUnits`: as the Normal AI passes them (pruned or full).
    pub enemy_units: &'a [&'a Unit],
    /// `enemyBuildings`: as the Normal AI keeps them (`CoreAI::prepareEnemieData`), row by row.
    pub enemy_buildings: &'a [Pos],
}

// ----- counts -----

/// `_ownCounts(ownComposition)`: units per type.
pub fn own_counts(own_composition: &[CompositionEntry]) -> UnitTable {
    let mut counts = ZERO_TABLE;
    for entry in own_composition {
        counts[entry.id as usize] += entry.count;
    }
    counts
}

/// `_tankFerryStats(ownSnapshots)`: tanks, tank-capable transports and their slots.
pub fn tank_ferry_stats(t: &Tunables, own_snapshots: &[UnitSnapshot]) -> TankFerryStats {
    let mut stats = TankFerryStats::default();
    for unit in own_snapshots {
        if is_tank_class(t, unit) {
            stats.tanks += 1.0;
        }
        if is_tank_capable_transport(unit) {
            stats.tank_trans += 1.0;
            stats.capacity += unit.loading_place.max(1.0);
        }
    }
    stats
}

/// `_indirectRangeDeltas(system, ai, plans)`: for each indirect candidate type, the range the
/// player's CO adds (`CO::getFirerangeModifier` off the map, summed over the player's COs; AWBW
/// has one CO a player, and libaw's range bonus with the power now on). Types never seen read 0,
/// as upstream's missing keys (only the sign of each entry is ever read).
pub fn indirect_range_deltas(s: &State, me: PlayerId, plans: &[Plan]) -> UnitTable {
    let mut deltas = ZERO_TABLE;
    let mut seen = NO_FLAGS;
    let p = s.player(me);
    let co = p.map(|p| p.co).unwrap_or(libaw::data::Co::NoCO);
    let power = p.map(|p| p.power).unwrap_or_default();
    for plan in plans {
        for candidate in &plan.candidates {
            let Some(score_data) = &candidate.score_data else { continue };
            if seen[candidate.id as usize] || !has_indirect_channel(score_data) {
                continue;
            }
            seen[candidate.id as usize] = true;
            deltas[candidate.id as usize] = libaw::co::range_bonus(&co, &power, candidate.id) as f64;
        }
    }
    deltas
}

// ----- islands (CoreAI) -----

/// `CoreAI::onSameIsland(movementType, x, y, x1, y1)`: both tiles on one passable island.
pub fn on_same_island(s: &State, islands: &Islands, a: Pos, b: Pos) -> bool {
    islands.same(s, a, b)
}

/// `_hasGroundVehicle(units)`: a unit of Commander Wars' `UnitType_Ground` (a ground unit that is
/// not infantry), the kind `shareIslandWithEnemy` walks.
pub fn has_ground_vehicle(units: &[&Unit]) -> bool {
    units.iter().any(|u| cw_unit_type(u.kind) == CwUnitType::Ground)
}

/// `CoreAI::shareIslandWithEnemy(units, buildings, enemyBuildings)`: some ground vehicle stands
/// on an island holding both an own and an enemy production building.
pub fn share_island_with_enemy(s: &State, islands: &mut IslandMaps, units: &[&Unit], buildings: &[Pos], enemy_buildings: &[Pos]) -> bool {
    for unit in units {
        if cw_unit_type(unit.kind) != CwUnitType::Ground {
            continue;
        }
        let map = islands.of(s, movement_type(unit.kind));
        let here = (unit.x, unit.y);
        for &b in buildings {
            if map.same(s, here, b) && is_production(building_kind(s, b)) {
                for &e in enemy_buildings {
                    if map.same(s, here, e) && is_production(building_kind(s, e)) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// `CoreAI::getBuildingCountsOnEnemyIslands(units, enemyBuildings)`: enemy buildings no own unit
/// shares an island with.
pub fn building_counts_on_enemy_islands(s: &State, islands: &mut IslandMaps, units: &[&Unit], enemy_buildings: &[Pos]) -> f64 {
    let mut count = 0.0;
    for &b in enemy_buildings {
        let reachable = units.iter().any(|u| islands.of(s, movement_type(u.kind)).same(s, (u.x, u.y), b));
        if !reachable {
            count += 1.0;
        }
    }
    count
}

/// `_mapPlanningContext(ai, buildings, enemyBuildings, units)`.
pub fn map_planning_context(s: &State, islands: &mut IslandMaps, buildings: &[Pos], enemy_buildings: &[Pos], units: &[&Unit]) -> MapPlanningContext {
    MapPlanningContext {
        share_island: share_island_with_enemy(s, islands, units, buildings, enemy_buildings),
        enemy_island_buildings: building_counts_on_enemy_islands(s, islands, units, enemy_buildings),
        ground_probe: has_ground_vehicle(units),
    }
}

/// `_transportContext(ownComposition, availableDomains, islandMode)`: ground transports once
/// there are `GROUND_TRANSPORT_MIN_CAPPERS` capturers; the others on island maps, where the
/// roster has that domain.
pub fn transport_context(own_composition: &[CompositionEntry], available_domains: &DomainFlags, island_mode: bool) -> TransportContext {
    let capper_count: f64 = own_composition.iter().filter(|e| e.can_capture).map(|e| e.count).sum();
    TransportContext {
        ground: capper_count >= GROUND_TRANSPORT_MIN_CAPPERS,
        air: island_mode && available_domains.air,
        naval: island_mode && available_domains.naval,
        hover: island_mode && available_domains.hover,
    }
}

/// `context.transportContext[domain] === true`.
pub fn transport_context_allows(context: &TransportContext, domain: Domain) -> bool {
    match domain {
        Domain::Ground => context.ground,
        Domain::Air => context.air,
        Domain::Naval => context.naval,
        Domain::Hover => context.hover,
        Domain::Unknown => false,
    }
}

// ----- the planning context -----

/// `_planningContext(system, ai, plans, buildings, units, enemyUnits, enemyBuildings, map)`:
/// enriches `plans`' candidates (snapshots, trapped-surface rejections) and gathers what scoring
/// and budgeting read.
pub fn planning_context(t: &Tunables, inp: &PlanningInputs, islands: &mut IslandMaps, plans: &mut [Plan]) -> PlanningContext {
    let s = inp.s;
    let enemy_ids = unit_ids_from_collection(inp.enemy_units);
    let roster = production_roster(t, s, inp.me, inp.buildings);
    // Every facility's roster, not just this batch's, so an enemy snapshot carries the same
    // damage table whichever factories happened to be planned first.
    let candidate_ids = roster.unit_ids.clone();
    let all_unit_ids = match_unit_ids(s, &candidate_ids);
    let armored_ids = armored_probe_ids(t, &all_unit_ids, inp.units, inp.enemy_units);
    let air_ids = air_probe_ids(&all_unit_ids, inp.units, inp.enemy_units);
    super::plans::enrich_plan_candidates(t, plans, &enemy_ids, &armored_ids, &air_ids);
    super::plans::filter_trapped_surface_candidates(t, s, islands, plans);
    let own_snapshots = snapshot_collection(t, s, inp.units, &enemy_ids, &armored_ids, &air_ids, false);
    let enemy_snapshots = snapshot_collection(t, s, inp.enemy_units, &candidate_ids, &armored_ids, &air_ids, true);
    let own_composition = sample_composition(t, &own_snapshots);
    let enemy_composition = sample_composition(t, &enemy_snapshots);
    let map_context = map_planning_context(s, islands, inp.buildings, inp.enemy_buildings, inp.units);
    let island_mode = is_island_mode(&map_context);
    let indirect_range_deltas = indirect_range_deltas(s, inp.me, plans);
    let ban_indirects = indirect_range_deltas.iter().any(|&d| d < 0.0);
    let indirect_co = indirect_range_deltas.iter().any(|&d| d > 0.0);
    let own_transporters = count_own_transporters(&own_snapshots, &roster.ground_ids);
    let phantom_threat_list = phantom_threats(t, s, inp.enemy_buildings, &candidate_ids, &armored_ids, &air_ids, &fielded_hp_by_id(&enemy_snapshots));
    let ferry = ferry_context(t, s, islands, &roster, inp.enemy_buildings, island_mode, &own_snapshots, &own_transporters);
    let mut context = PlanningContext {
        ground_carriers: roster.carriers,
        own_counts: own_counts(&own_composition),
        own_coverage: compute_own_coverage(t, &own_composition, &enemy_composition),
        own_air_coverage: compute_air_coverage(t, &own_composition, &enemy_composition),
        threat_profile: analyze_enemy_comp(&enemy_composition),
        phantom_coverage: compute_phantom_coverage(t, &own_composition, &phantom_threat_list),
        phantom_air_present: composition_has_air_threat(&phantom_threat_list),
        phantom_threats: phantom_threat_list,
        indirect_range_deltas,
        tank_ferry_stats: tank_ferry_stats(t, &own_snapshots),
        island_mode,
        transport_context: transport_context(&own_composition, &roster.domains, island_mode),
        own_transporters,
        ferry,
        ban_indirects,
        indirect_co,
        fielded_indirects: count_pure_indirects(&own_snapshots),
        roster,
        enemy_composition,
        own_composition,
        own_snapshots,
        static_threats: Vec::new(),
        static_threat_indexes: alloc::collections::BTreeMap::new(),
        mobility_reference: 0.0,
        deployment_enemies: inp.enemy_units.iter().map(|u| (u.kind, u.x, u.y)).collect(),
        deployment_tiles: s.width as usize * s.height as usize,
        deployment_queries: 0,
        deployment_cache: alloc::collections::BTreeMap::new(),
        deployment_target_cache: alloc::collections::BTreeMap::new(),
    };
    context.static_threats = static_threat_records(t, &context);
    context.static_threat_indexes = static_threat_indexes(&context.static_threats);
    context
}

// ----- the ferry context -----

/// `_createIslandMapFor(ai, created, movementType, unitId)`: notes the movement type's island
/// map as made (core's [`IslandMaps`] builds it on first use).
pub fn create_island_map_for(s: &State, islands: &mut IslandMaps, created: &mut Vec<MoveType>, mt: MoveType) -> bool {
    if !created.contains(&mt) {
        islands.of(s, mt);
        created.push(mt);
    }
    true
}

/// `_ensureIslandMapFor(ai, created, movementType, unitId)`: as `_createIslandMapFor`, refusing a
/// new movement type once `MAX_ISLAND_MAPS` are made.
pub fn ensure_island_map_for(t: &Tunables, s: &State, islands: &mut IslandMaps, created: &mut Vec<MoveType>, mt: MoveType) -> bool {
    if created.contains(&mt) {
        return true;
    }
    if created.len() as f64 >= libm::floor(t.max_island_maps).max(1.0) {
        return false;
    }
    create_island_map_for(s, islands, created, mt)
}

/// `_appendBuildingPositions(targets, collection, limit)`.
pub fn append_building_positions(targets: &mut Vec<Pos>, collection: &[Pos], limit: usize) {
    for &p in collection {
        if targets.len() >= limit {
            break;
        }
        targets.push(p);
    }
}

/// `GameMap::getBuildings(null)`: the unowned buildings, row by row.
pub fn neutral_buildings(s: &State) -> Vec<Pos> {
    let mut v: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner.is_none()).map(|(&p, _)| p).collect();
    v.sort_by_key(|p| (p.1, p.0));
    v
}

/// `_captureTargets(map, enemyBuildings)`: up to `FERRY_TARGET_SAMPLE` enemy buildings, then up
/// to as many neutral ones.
pub fn capture_targets(t: &Tunables, s: &State, enemy_buildings: &[Pos]) -> Vec<Pos> {
    let mut limit = libm::floor(t.ferry_target_sample).max(1.0) as usize;
    let mut targets = Vec::new();
    append_building_positions(&mut targets, enemy_buildings, limit);
    limit += targets.len();
    append_building_positions(&mut targets, &neutral_buildings(s), limit);
    targets
}

/// `_reachesAny(ai, capperMove, x, y, spots)`.
pub fn reaches_any(s: &State, capper_islands: &Islands, at: Pos, spots: &[Pos]) -> bool {
    spots.iter().any(|&p| on_same_island(s, capper_islands, at, p))
}

/// `_deliversToStranded(ai, map, domain, plan, transportMove, capperMove, homes, stranded)`: an air
/// hull delivers if its island at the dock reaches a stranded target; a surface hull needs a tile
/// on its island at the dock from which a capturer reaches a home (to load) and one from which
/// it reaches a stranded target (to unload). The map is scanned column by column.
pub fn delivers_to_stranded(s: &State, transport_islands: &Islands, capper_islands: &Islands, domain: Domain, dock: Pos, homes: &[Pos], stranded: &[Pos]) -> bool {
    if domain == Domain::Air {
        return stranded.iter().any(|&p| on_same_island(s, transport_islands, dock, p));
    }
    let mut can_load = false;
    let mut can_unload = false;
    for x in 0..s.width {
        for y in 0..s.height {
            if !on_same_island(s, transport_islands, dock, (x, y)) {
                continue;
            }
            if !can_load {
                can_load = reaches_any(s, capper_islands, (x, y), homes);
            }
            if !can_unload {
                can_unload = reaches_any(s, capper_islands, (x, y), stranded);
            }
            if can_load && can_unload {
                return true;
            }
        }
    }
    false
}

/// `_ferryHullsWanted(ownSnapshots)`: one hull per `FERRY_CAPPERS_PER_HULL` ground capturers,
/// 1..`FERRY_MAX_HULLS`.
pub fn ferry_hulls_wanted(t: &Tunables, own_snapshots: &[UnitSnapshot]) -> i64 {
    let cappers = own_snapshots.iter().filter(|u| u.can_capture && u.domain == Domain::Ground).count() as f64;
    let per_hull = libm::floor(t.ferry_cappers_per_hull).max(1.0);
    clamp(libm::floor(cappers / per_hull), 1.0, libm::floor(t.ferry_max_hulls).max(1.0)) as i64
}

/// `_ferryContext(system, ai, plans, roster, enemyBuildings, map, islandMode, ownSnapshots,
/// ownTransporters)`: on an island map, which capture targets the cheapest capturer cannot walk
/// to from any home factory, and which hull domains (and factories) can deliver it there.
pub fn ferry_context(t: &Tunables, s: &State, islands: &mut IslandMaps, roster: &Roster, enemy_buildings: &[Pos], island_mode: bool, own_snapshots: &[UnitSnapshot], own_transporters: &TransporterCounts) -> FerryContext {
    let mut ferry = FerryContext::default();
    if !island_mode {
        return ferry;
    }
    let Some((capper, _)) = roster.capper else { return ferry };
    let homes = &roster.homes;
    if homes.is_empty() {
        return ferry;
    }
    let capper_move = movement_type(capper);
    let mut created: Vec<MoveType> = Vec::new();
    if !ensure_island_map_for(t, s, islands, &mut created, capper_move) {
        return ferry;
    }
    let targets = capture_targets(t, s, enemy_buildings);
    if targets.is_empty() {
        return ferry;
    }
    let stranded: Vec<Pos> = {
        let capper_islands = islands.get(capper_move).expect("made above");
        targets.iter().copied().filter(|&target| !homes.iter().any(|&h| on_same_island(s, capper_islands, h, target))).collect()
    };
    ferry.stranded = stranded.len() as i64;
    ferry.stranded_share = stranded.len() as f64 / targets.len() as f64;
    if stranded.is_empty() {
        return ferry;
    }
    // How many hulls the urgent path may buy outright.
    ferry.want = ferry_hulls_wanted(t, own_snapshots);
    for d in [Domain::Ground, Domain::Air, Domain::Naval, Domain::Hover] {
        ferry.needed.set(d, own_transporters.get(d) < ferry.want);
    }
    let capper_ids = &roster.capper_ids;
    // Keyed on movement type and dock rather than domain. Read from the roster, not the batch.
    let mut verdicts: BTreeMap<(MoveType, Pos), bool> = BTreeMap::new();
    for transport in &roster.transports {
        if !carries_any_of(&transport.cargo_ids, capper_ids) {
            continue;
        }
        let dock = (transport.x, transport.y);
        let key = (transport.move_type, dock);
        let verdict = match verdicts.get(&key) {
            Some(&v) => v,
            None => {
                let v = ensure_island_map_for(t, s, islands, &mut created, transport.move_type) && {
                    let maps: &IslandMaps = islands;
                    let transport_islands = maps.get(transport.move_type).expect("made above");
                    let capper_islands = maps.get(capper_move).expect("made above");
                    delivers_to_stranded(s, transport_islands, capper_islands, transport.domain, dock, homes, &stranded)
                };
                verdicts.insert(key, v);
                v
            }
        };
        if verdict {
            ferry.deliverable.set(transport.domain, true);
            // Only a domain still short of hulls gets first call on the surplus.
            if ferry.needed.get(transport.domain) {
                if !ferry.plans.contains(&transport.key) {
                    ferry.plans.push(transport.key);
                }
                ferry.units_by_plan.entry(transport.key).or_insert(NO_FLAGS)[transport.id as usize] = true;
                if transport.cost > 0 && (ferry.cost <= 0 || transport.cost < ferry.cost) {
                    ferry.cost = transport.cost;
                }
            }
        }
    }
    // measured stays false when nothing at all can deliver ("we could not tell").
    let deliverable = &ferry.deliverable;
    ferry.measured = deliverable.ground || deliverable.air || deliverable.naval || deliverable.hover;
    ferry.urgent = ferry.measured && ferry.stranded_share >= t.ferry_urgent_stranded_share;
    ferry
}

/// `_admitTransports(context, state, domain, turn)`: on a measured island map a hull that cannot
/// deliver, or whose domain has enough hulls, is refused, and an urgent one admitted; otherwise
/// the domain must be open in the transport context and a percent roll must fall under
/// `_transportChance`.
pub fn admit_transports(t: &Tunables, context: &PlanningContext, rng: &mut PlannerRng, domain: Domain, turn: f64) -> bool {
    let ferry = &context.ferry;
    if context.island_mode && ferry.stranded > 0 && ferry.measured {
        if !ferry.deliverable.get(domain) {
            return false;
        }
        if !ferry.needed.get(domain) {
            return false;
        }
        if ferry.urgent {
            return true;
        }
    }
    transport_context_allows(&context.transport_context, domain)
        && (rng.next_planner_roll(t, t.percent_max) as f64) < transport_chance(t, context.own_transporters.get(domain) as f64, turn, domain, context.island_mode)
}
