//! Standard production: Commander Wars' `SimpleProductionSystem`
//! (ai/productionSystem/simpleproductionsystem.cpp) driven by the Normal AI's `COREAI` script
//! (resources/aidata/normal/__coreai.js), Robosturm, LGPL-3.0, at 3205ace.
//!
//! Upstream keeps production state between calls (units left of the opening infantry, units
//! built this turn, the days a transporter was last ordered, whether the map is a naval or air
//! battle). A bot here keeps nothing between decisions, so each is rebuilt from the board; the
//! README lists how.

use crate::board::{building_kind, hp, is_production, on_map, Collision, IslandMaps, Pfs, Rng};
use crate::cos::{ai_co_build_ratio_modifier, ai_co_unit_bonus};
use alloc::vec::Vec;
use libaw::actions::{build_menu, builds};
use libaw::data::{tables, BuildingKind, Co, UnitType as U};
use libaw::rules::dist;
use libaw::actions::Pos;
use libaw::{PlayerId, State, Unit};

/// One group of `COREAI`'s army distribution, with the units AWBW has. Upstream's lists also
/// name Commander Wars units AWBW lacks (Sniper, Motorbike, Duster, ...); those can never be
/// built here and are left out.
struct Group {
    units: &'static [(U, f32)],
    distribution: f32,
    mode: i32,
    max_share: f32,
}

const INFANTRY: Group = Group { units: &[(U::Infantry, 70.0), (U::Mech, 10.0)], distribution: 40.0, mode: 0, max_share: 0.5 };
const LIGHT_TANK: Group = Group { units: &[(U::Tank, 100.0), (U::Artillery, 20.0)], distribution: 50.0, mode: 1, max_share: 1.0 };
const MEDIUM_TANK: Group = Group { units: &[(U::MdTank, 70.0), (U::Rocket, 10.0)], distribution: 20.0, mode: 2, max_share: 1.0 };
const HEAVY_TANK: Group = Group { units: &[(U::MegaTank, 60.0), (U::Neotank, 30.0), (U::Piperunner, 2.0)], distribution: 10.0, mode: 3, max_share: 1.0 };
const LIGHT_AIR: Group = Group { units: &[(U::BCopter, 60.0)], distribution: 20.0, mode: 1, max_share: 1.0 };
const HEAVY_AIR: Group = Group { units: &[(U::Bomber, 50.0), (U::Stealth, 25.0)], distribution: 10.0, mode: 3, max_share: 1.0 };
const MEDIUM_NAVAL: Group = Group { units: &[(U::Cruiser, 30.0), (U::Sub, 30.0)], distribution: 50.0, mode: 2, max_share: 1.0 };
const HEAVY_NAVAL: Group = Group { units: &[(U::Battleship, 40.0), (U::Carrier, 5.0)], distribution: 50.0, mode: 3, max_share: 1.0 };

const ANTI_AIR: &[U] = &[U::AntiAir, U::AntiAir, U::AntiAir, U::AntiAir, U::Fighter, U::Fighter, U::Fighter, U::Missile];
const ANTI_AIR_SEA: &[U] = &[U::Cruiser, U::Cruiser, U::Cruiser];
const ANTI_AIR_AIR: &[U] = &[U::Fighter, U::Fighter, U::Fighter, U::Fighter, U::Fighter, U::Fighter, U::Stealth, U::AntiAir];
const HEAVY_AIR_UNITS: &[U] = &[U::Bomber, U::Fighter, U::Stealth];
const LIGHT_AIR_UNITS: &[U] = &[U::BCopter];
const ANTI_TANK: &[U] = &[U::Neotank, U::MegaTank];
const MEDIUM_TANK_UNITS: &[U] = &[U::MdTank, U::Neotank];
const ANTI_MEDIUM_TANK_BUILD: &[U] = &[U::MdTank, U::MdTank, U::MdTank, U::MdTank, U::MdTank, U::MdTank, U::Neotank, U::Bomber];
const RECON_UNITS: &[U] = &[U::Recon];
const ANTI_RECON: &[U] = &[U::Tank, U::Tank, U::Tank, U::Tank, U::Tank, U::MdTank, U::MegaTank, U::Neotank, U::BCopter, U::Bomber, U::Stealth];
const HEAVY_TANK_UNITS: &[U] = &[U::Neotank, U::MegaTank];
const BOMBER_UNITS: &[U] = &[U::Bomber];
const ANTI_SUB: &[U] = &[U::Cruiser];
const SUB_UNITS: &[U] = &[U::Sub];
const ANTI_HEAVY_NAVAL: &[U] = &[U::Sub];
const HEAVY_NAVAL_UNITS: &[U] = &[U::Battleship, U::Carrier];
const INFANTRY_TRANSPORTER: &[U] = &[U::TCopter, U::BlackBoat];
const INFANTRY_SEARCH_TRANSPORTER: &[U] = &[U::TCopter, U::BlackBoat, U::APC];
const TANK_TRANSPORTER: &[U] = &[U::Lander];
const SUPPLY_UNITS: &[U] = &[U::APC];
const NAVAL_SUPPLY_UNITS: &[U] = &[U::BlackBoat];
const SPECIAL_UNITS: &[U] = &[U::Piperunner];
const TANKS: &[U] = &[U::Tank, U::Artillery, U::MdTank, U::Rocket, U::MegaTank, U::Neotank, U::Piperunner];

const FUNDS_MODES: [[i64; 4]; 12] = [
    [0, 0, 0, 0], [0, 12000, 1, 1], [2, 12000, 1, 2], [3, 9000, 1, 2], [0, 7000, 1, 1], [6, 5500, 0, 1],
    [10, 0, 0, 1], [3, 18000, 1, 2], [0, 22000, 2, 3], [3, 22000, 2, 3], [0, 30000, 2, 3], [0, 33000, 3, 3],
];
const OWN_COUNTER_MIN_HP: f32 = 7.0;
const ENEMY_COUNTER_MIN_HP: f32 = 5.0;
const MIN_TRANSPORTER_MAP_SIZE: usize = 40 * 40;
const MIN_AVERAGE_ISLAND_SIZE: f32 = 0.025;
const TARGET_PRODUCTION_COUNT: i64 = 3;
const MAX_SPAMMING_UNITS: i64 = 2;
const RESERVED_FUNDS_PER_FACTORY: i64 = 2000;
const MIN_MAX_FUNDS_PER_FACTORY: i64 = 10000;
const MIN_MAX_FUNDS_OVERCHARGE: i64 = 7000;
const MAX_DAMAGE_CHECK_RANGE: u32 = 10;
const MAX_SINGLE_DAMAGE: u8 = 70;

struct Distribution {
    units: Vec<(U, i32)>,
    distribution: f32,
    mode: i32,
    max_share: f32,
}

struct Forced {
    units: Vec<U>,
    close_to: Option<Vec<Pos>>,
}

pub struct Production<'a> {
    s: &'a State,
    me: PlayerId,
    co: Co,
    /// Own units on the map, carried units included (upstream's counts include cargo).
    own: Vec<&'a Unit>,
    enemies: Vec<&'a Unit>,
    buildings: Vec<Pos>,
    islands: &'a mut IslandMaps,
    rng: Rng,
    distribution: Vec<Distribution>,
    forced: Vec<Forced>,
}

fn count(units: &[&Unit], kinds: &[U], min_hp: f32) -> i32 {
    units.iter().filter(|u| hp(u) >= min_hp && (kinds.is_empty() || kinds.contains(&u.kind))).count() as i32
}

impl<'a> Production<'a> {
    /// `pruned_enemies`: the enemy units after `pruneEnemies`, as `NormalAi::buildUnits` passes them.
    pub fn new(s: &'a State, me: PlayerId, pruned_enemies: Vec<&'a Unit>, islands: &'a mut IslandMaps) -> Production<'a> {
        let co = s.player(me).map(|p| p.co).unwrap_or(Co::NoCO);
        let own: Vec<&Unit> = s.units.values().filter(|u| u.owner == me).collect();
        // `sortClosestToEnemy`: own buildings nearest an enemy unit first.
        let mut buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(me)).map(|(&p, _)| p).collect();
        buildings.sort_by_key(|&p| pruned_enemies.iter().map(|e| dist(p, (e.x, e.y))).min().unwrap_or(u32::MAX));
        Production { s, me, co, own, enemies: pruned_enemies, buildings, islands, rng: Rng::from_state(s), distribution: Vec::new(), forced: Vec::new() }
    }

    fn on_map_own(&self) -> Vec<&'a Unit> {
        self.own.iter().copied().filter(|u| u.carried_by.is_none()).collect()
    }

    /// `getCoGroupModifier`: 1 plus the CO's average of (1 + unit bonus x 0.2) over the group.
    fn co_group_modifier(&self, g: &Group) -> f32 {
        let n = g.units.len() as f32;
        let mut v: f32 = g.units.iter().map(|(u, _)| 1.0 + ai_co_unit_bonus(self.co, *u).0 * 0.2).sum::<f32>() / n;
        if v <= 0.0 {
            v = 0.1;
        }
        1.0 + v
    }

    /// `COREAI.addItemToBuildDistribution`.
    fn add_group(&mut self, g: &Group, modifier: f32) {
        let ratio = ai_co_build_ratio_modifier(self.co);
        let units = g.units.iter().map(|&(u, chance)| {
            let unit_ratio = if ratio > 0.0 { if tables().unit(u).range[0] > 1 { 1.0 / ratio } else { ratio } } else { 1.0 };
            let co_modifier = 1.0 + ai_co_unit_bonus(self.co, u).0 / 5.0;
            // `getUnitBuildValue`: 1, except the Normal AI's Mech, which is 1.1.
            let build_value = if u == U::Mech { 1.1 } else { 1.0 };
            (u, (chance * unit_ratio * co_modifier * build_value) as i32)
        }).collect();
        self.distribution.push(Distribution { units, distribution: g.distribution * modifier, mode: g.mode, max_share: g.max_share });
    }

    /// `COREAI.addModifiedDistribution`.
    fn add_modified(&mut self, g: &Group, unit: U) {
        let m = 1.0 + ai_co_unit_bonus(self.co, unit).0;
        self.add_group(g, if m > 2.0 { 3.0 } else { 1.0 });
    }

    /// `COREAI.initializeSimpleProductionSystem`, without the opening infantry (see `initial`).
    fn initialize(&mut self, naval: i32, air: i32) {
        let mut ground = 1.0;
        if naval > 0 {
            ground /= naval as f32;
        }
        if air > 0 {
            ground /= air as f32;
        }
        let m = self.co_group_modifier(&INFANTRY);
        self.add_group(&INFANTRY, m);
        for g in [&LIGHT_TANK, &MEDIUM_TANK, &HEAVY_TANK] {
            let m = ground * self.co_group_modifier(g);
            self.add_group(g, m);
        }
        self.add_modified(&LIGHT_AIR, U::BCopter);
        self.add_modified(&HEAVY_AIR, U::Bomber);
        if naval > 0 {
            self.add_modified(&MEDIUM_NAVAL, U::Cruiser);
            self.add_modified(&HEAVY_NAVAL, U::Battleship);
        }
    }

    /// `CoreAI::getBuildingCountsOnEnemyIslands`.
    fn buildings_on_enemy_islands(&mut self) -> i32 {
        let s = self.s;
        let targets: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner.is_none_or(|o| !s.allied(o, self.me))).map(|(&p, _)| p).collect();
        let own = self.on_map_own();
        let mut n = 0;
        for p in targets {
            let reachable = own.iter().any(|u| self.islands.of(s, tables().unit(u.kind).move_type).same(s, (u.x, u.y), p));
            if !reachable {
                n += 1;
            }
        }
        n
    }

    /// `CoreAI::getIdleUnitCount` for tanks: armed units with no enemy unit they could attack,
    /// and no enemy production building, on their island.
    fn idle_tanks(&mut self) -> i32 {
        let s = self.s;
        let own = self.on_map_own();
        let enemies = self.enemies.clone();
        let mut n = 0;
        for u in own.iter().filter(|u| TANKS.contains(&u.kind) && (u.ammo > 0 || tables().unit(u.kind).ammo == 0)) {
            let isl = self.islands.of(s, tables().unit(u.kind).move_type);
            let here = (u.x, u.y);
            let busy = enemies.iter().any(|e| isl.same(s, here, (e.x, e.y)) && crate::board::is_attackable(u, e))
                || s.buildings.iter().any(|(&p, b)| b.owner.is_some_and(|o| !s.allied(o, self.me)) && is_production(building_kind(s, p)) && isl.same(s, here, p));
            if !busy {
                n += 1;
            }
        }
        n
    }

    /// `COREAI.onNewBuildQueue` plus the naval/air battle detection of `forceTransporterProduction`.
    fn new_build_queue(&mut self) {
        let s = self.s;
        let day = s.day as i32;
        let own = self.own.clone();
        let enemies = self.enemies.clone();
        // Naval and air battles: upstream decides these in forceTransporterProduction and keeps
        // them; here they are decided again each time from the same rule.
        let mut naval = 0;
        let mut air = 0;
        let idle = if day >= 3 { self.idle_tanks() } else { 0 };
        let tank_transporters = count(&own, TANK_TRANSPORTER, -1.0);
        if idle > 0 {
            let share = self.share_island_with_enemy();
            let harbours = s.buildings.iter().filter(|(&p, _)| building_kind(s, p) == Some(BuildingKind::Port)).count();
            let airports = s.buildings.iter().filter(|(&p, _)| building_kind(s, p) == Some(BuildingKind::Airport)).count();
            if harbours > 0 {
                naval += if share { 1 } else if airports == 0 { 4 } else { 2 };
            }
            if airports > 0 {
                air += if share { 1 } else if harbours == 0 { 4 } else { 2 };
            }
        }
        self.initialize(naval, air);

        // Counter units.
        let mut anti_air: Vec<U> = ANTI_AIR.to_vec();
        if naval > 1 {
            anti_air.extend_from_slice(ANTI_AIR_SEA);
        }
        let mut aa_count = count(&own, &anti_air, OWN_COUNTER_MIN_HP);
        let mut aa_air_count = count(&own, ANTI_AIR_AIR, OWN_COUNTER_MIN_HP);
        let jets: Vec<&Unit> = enemies.iter().copied().filter(|e| HEAVY_AIR_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        let copters: Vec<&Unit> = enemies.iter().copied().filter(|e| LIGHT_AIR_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        let at = |v: &[&Unit]| -> Option<Vec<Pos>> { Some(v.iter().map(|u| (u.x, u.y)).collect()) };
        while (!jets.is_empty() && aa_air_count == 0) || (aa_count > 0 && aa_air_count > 0 && jets.len() as f32 / aa_air_count as f32 > 1.0) {
            self.forced.push(Forced { units: anti_air.clone(), close_to: at(&jets) });
            aa_air_count += 1;
        }
        while (!copters.is_empty() && aa_count == 0) || (aa_count > 0 && copters.len() as f32 / aa_count as f32 > 2.125) {
            self.forced.push(Forced { units: anti_air.clone(), close_to: at(&copters) });
            aa_count += 1;
        }
        let mut anti_tank = count(&own, ANTI_TANK, OWN_COUNTER_MIN_HP);
        let mut medium = count(&own, MEDIUM_TANK_UNITS, OWN_COUNTER_MIN_HP);
        let bombers = count(&own, BOMBER_UNITS, OWN_COUNTER_MIN_HP);
        let heavy: Vec<&Unit> = enemies.iter().copied().filter(|e| HEAVY_TANK_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        let mediums: Vec<&Unit> = enemies.iter().copied().filter(|e| MEDIUM_TANK_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        while (!heavy.is_empty() && anti_tank + bombers == 0) || (anti_tank + bombers > 0 && heavy.len() as f32 / (anti_tank + bombers) as f32 > 2.5) {
            let mut list = ANTI_TANK.to_vec();
            list.extend_from_slice(BOMBER_UNITS);
            self.forced.push(Forced { units: list, close_to: at(&heavy) });
            anti_tank += 1;
        }
        while (!mediums.is_empty() && medium + bombers == 0) || (medium + bombers > 0 && mediums.len() as f32 / (medium + bombers) as f32 > 2.5) {
            self.forced.push(Forced { units: ANTI_MEDIUM_TANK_BUILD.to_vec(), close_to: at(&mediums) });
            medium += 1;
        }
        let mut anti_sub = count(&own, ANTI_SUB, OWN_COUNTER_MIN_HP);
        let mut anti_heavy_naval = count(&own, ANTI_HEAVY_NAVAL, OWN_COUNTER_MIN_HP);
        let subs: Vec<&Unit> = enemies.iter().copied().filter(|e| SUB_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        let navals: Vec<&Unit> = enemies.iter().copied().filter(|e| HEAVY_NAVAL_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        while (!navals.is_empty() && anti_heavy_naval == 0) || (anti_heavy_naval > 0 && navals.len() as f32 / anti_heavy_naval as f32 > 2.5) {
            self.forced.push(Forced { units: ANTI_HEAVY_NAVAL.to_vec(), close_to: at(&navals) });
            anti_heavy_naval += 1;
        }
        while (!subs.is_empty() && anti_sub == 0) || (anti_sub > 0 && subs.len() as f32 / anti_sub as f32 > 2.5) {
            self.forced.push(Forced { units: ANTI_SUB.to_vec(), close_to: at(&subs) });
            anti_sub += 1;
        }
        let mut anti_recon = count(&own, ANTI_RECON, OWN_COUNTER_MIN_HP);
        let recons: Vec<&Unit> = enemies.iter().copied().filter(|e| RECON_UNITS.contains(&e.kind) && hp(e) >= ENEMY_COUNTER_MIN_HP).collect();
        while (!recons.is_empty() && anti_recon == 0) || (anti_recon > 0 && recons.len() as f32 / anti_recon as f32 > 2.5) {
            self.forced.push(Forced { units: ANTI_RECON.to_vec(), close_to: at(&recons) });
            anti_recon += 1;
        }
        // Scouts are only ordered in fog, which the port doesn't play.
        // Transporters (upstream: at most every 3 days; here the day of the last order is unknown).
        let map_size = s.width as usize * s.height as usize;
        if day >= 3 {
            let on_enemy_islands = self.buildings_on_enemy_islands();
            let search = count(&own, INFANTRY_SEARCH_TRANSPORTER, -1.0);
            let inf = count(&own, INFANTRY_TRANSPORTER, -1.0);
            if (search == 0 || (inf == 0 && on_enemy_islands > 0)) && (MIN_TRANSPORTER_MAP_SIZE <= map_size || on_enemy_islands > 0) {
                let mut list = INFANTRY_TRANSPORTER.to_vec();
                if on_enemy_islands == 0 {
                    list.push(U::APC);
                }
                self.forced.push(Forced { units: list, close_to: None });
            }
            if naval > 0 && idle > 0 && 0.04 * own.len() as f32 > tank_transporters as f32 {
                self.forced.push(Forced { units: TANK_TRANSPORTER.to_vec(), close_to: None });
            }
        }
        // `forceApcProduction`. Upstream's "low fuel" count is of units with at least 5 HP and 30 fuel.
        let low_fuel = own.iter().filter(|u| hp(u) >= 5.0 && u.fuel >= 30).count() as i32;
        if count(&own, SUPPLY_UNITS, -1.0) == 0 && day >= 15 && (low_fuel > 2 || MIN_TRANSPORTER_MAP_SIZE <= map_size) {
            self.forced.push(Forced { units: SUPPLY_UNITS.to_vec(), close_to: None });
        }
        if count(&own, NAVAL_SUPPLY_UNITS, -1.0) == 0 && day >= 15 && low_fuel > 2 && naval > 0 {
            self.forced.push(Forced { units: NAVAL_SUPPLY_UNITS.to_vec(), close_to: None });
        }
    }

    /// `CoreAI::shareIslandWithEnemy`: an own unit shares an island with an enemy building.
    fn share_island_with_enemy(&mut self) -> bool {
        let s = self.s;
        let own = self.on_map_own();
        for u in own {
            let isl = self.islands.of(s, tables().unit(u.kind).move_type);
            if s.buildings.iter().any(|(&p, b)| b.owner.is_some_and(|o| !s.allied(o, self.me)) && isl.same(s, (u.x, u.y), p)) {
                return true;
            }
        }
        false
    }

    /// `SimpleProductionSystem::reasonableBuildField`.
    fn reasonable(&self, at: Pos, kind: U) -> bool {
        let s = self.s;
        for e in &self.enemies {
            if dist(at, (e.x, e.y)) > MAX_DAMAGE_CHECK_RANGE || !(e.ammo > 0 || tables().unit(e.kind).ammo == 0) || !crate::board::has_weapons(e) {
                continue;
            }
            if tables().base_damage(e.kind, kind).unwrap_or(0) < MAX_SINGLE_DAMAGE {
                continue;
            }
            let (minr, maxr) = crate::board::fire_range(s, e);
            let points: Vec<Pos> = if crate::board::can_move_and_fire(e) {
                let mp = crate::board::movement_points(s, e);
                Pfs::explore(s, e, mp, Collision::Off).nodes(s, i32::MAX)
            } else {
                alloc::vec![(e.x, e.y)]
            };
            if points.iter().any(|&p| { let d = dist(at, p) as i32; d >= minr && d <= maxr }) {
                return false;
            }
        }
        true
    }

    /// The island check of `buildUnit`: the unit's island at the building is at least 2.5% of
    /// the average over the building's list.
    fn island_ok(&mut self, at: Pos, kind: U) -> bool {
        let s = self.s;
        let list = build_menu(s, at);
        if list.is_empty() {
            return false;
        }
        let mut total = 0.0;
        let mut mine = 0.0;
        for (k, _) in &list {
            let size = self.islands.of(s, tables().unit(*k).move_type).size_at(s, at) as f32;
            total += size;
            if *k == kind {
                mine = size;
            }
        }
        total / list.len() as f32 * MIN_AVERAGE_ISLAND_SIZE <= mine
    }

    /// `SimpleProductionSystem::buildUnit(x, y, ...)`.
    fn build_at(&self, legal: &[(Pos, U)], at: Pos, kind: U, always: bool) -> bool {
        if !legal.contains(&(at, kind)) {
            return false;
        }
        always || self.reasonable(at, kind)
    }

    fn build_somewhere(&mut self, legal: &[(Pos, U)], order: &[Pos], kind: U, always: bool) -> Option<(Pos, U)> {
        for &at in order {
            if !is_production(building_kind(self.s, at)) || !self.island_ok(at, kind) {
                continue;
            }
            if self.build_at(legal, at, kind, always) {
                return Some((at, kind));
            }
        }
        None
    }

    /// `SimpleProductionSystem::buildNextUnit`.
    fn build_next(&mut self, legal: &[(Pos, U)], min_mode: i32, max_mode: i32, max_cost: i64, always: bool) -> Option<(Pos, U)> {
        let order = self.buildings.clone();
        // Opening infantry: upstream orders 6 and counts them down as they're built; here the
        // order stands while the army has fewer than 6 units.
        if self.own.len() < 6 {
            if let Some(b) = self.build_somewhere(legal, &order, U::Infantry, always) {
                return Some(b);
            }
        }
        for i in 0..self.forced.len() {
            let f = &self.forced[i];
            let units = f.units.clone();
            let mut forder = order.clone();
            if let Some(targets) = &f.close_to {
                forder.sort_by_key(|&p| targets.iter().map(|&t| dist(p, t)).min().unwrap_or(u32::MAX));
            }
            for u in units {
                if let Some(b) = self.build_somewhere(legal, &forder, u, always) {
                    return Some(b);
                }
            }
        }
        // The army distribution: groups furthest below their share first.
        let own = self.on_map_own();
        let total_units = own.len() as f32;
        let mut items: Vec<(usize, f32)> = Vec::new();
        let mut total_distribution = 0.0;
        for (gi, g) in self.distribution.iter().enumerate() {
            let n = own.iter().filter(|u| g.units.iter().any(|(k, _)| *k == u.kind)).count() as f32;
            let share = if n > 0.0 { n / total_units } else { 0.0 };
            if min_mode <= g.mode && g.mode <= max_mode && !g.units.is_empty() && share <= g.max_share {
                total_distribution += g.distribution;
                items.push((gi, share));
            }
        }
        let dist_of = |gi: usize| self.distribution[gi].distribution;
        let mode_of = |gi: usize| self.distribution[gi].mode;
        items.sort_by(|a, b| {
            use core::cmp::Ordering::*;
            if a.1 <= 0.0 && mode_of(a.0) > 1 && b.1 > 0.0 {
                return Less;
            }
            if b.1 <= 0.0 && mode_of(b.0) > 1 && a.1 > 0.0 {
                return Greater;
            }
            let ga = dist_of(a.0) / total_distribution - a.1;
            let gb = dist_of(b.0) / total_distribution - b.1;
            gb.partial_cmp(&ga).unwrap_or(Equal)
        });
        for (gi, _) in items {
            let units: Vec<(U, i32)> = self.distribution[gi].units.iter().copied()
                .filter(|&(u, _)| (libaw::sim::owner_price(self.s, self.me, u) as i64) <= max_cost).collect();
            if units.is_empty() {
                continue;
            }
            if units.len() == 1 {
                if let Some(b) = self.build_somewhere(legal, &order, units[0].0, always) {
                    return Some(b);
                }
                continue;
            }
            let total: i32 = units.iter().map(|u| u.1).sum();
            for _ in 0..units.len() * 3 {
                let roll = self.rng.int(0, total);
                let mut chance = 0;
                for &(u, c) in &units {
                    if roll < chance + c {
                        if let Some(b) = self.build_somewhere(legal, &order, u, always) {
                            return Some(b);
                        }
                        break;
                    }
                    chance += c;
                }
            }
        }
        None
    }

    /// `COREAI.buildUnitSimpleProductionSystem`: the unit to build next, if any.
    pub fn choose(mut self) -> Option<(Pos, U)> {
        let s = self.s;
        let legal = builds(s);
        if legal.is_empty() {
            return None;
        }
        self.new_build_queue();
        let funds = s.player(self.me).map(|p| p.funds).unwrap_or(0);
        let mut production = self.buildings.iter().filter(|&&p| is_production(building_kind(s, p)) && s.unit_at(p.0, p.1).is_none()).count() as i64;
        // Units built this turn: upstream counts them; here, own units on own production
        // buildings that can't act (a fresh build waits a turn).
        let produced = on_map(s).filter(|u| u.owner == self.me && u.moved && is_production(building_kind(s, (u.x, u.y)))).count() as i64;
        let to_produce = TARGET_PRODUCTION_COUNT - produced;
        if to_produce > 0 && production > to_produce {
            production = to_produce - 1;
        }
        production = production.max(0);
        let mut max_cost = if production > 0 { funds - production * RESERVED_FUNDS_PER_FACTORY } else { funds };
        max_cost = max_cost.max(RESERVED_FUNDS_PER_FACTORY);
        if produced > MAX_SPAMMING_UNITS {
            if max_cost < MIN_MAX_FUNDS_PER_FACTORY {
                max_cost = MIN_MAX_FUNDS_PER_FACTORY;
            } else if max_cost > MIN_MAX_FUNDS_OVERCHARGE && production > 0 {
                max_cost += (max_cost - MIN_MAX_FUNDS_OVERCHARGE) * (production - 1);
            }
        }
        let (mut min_mode, mut max_mode) = (0, 0);
        for m in FUNDS_MODES.iter().rev() {
            if s.day as i64 >= m[0] && max_cost >= m[1] {
                min_mode = m[2] as i32;
                max_mode = m[3] as i32;
                break;
            }
        }
        for always in [false, true] {
            let mut cur = min_mode;
            while cur >= 0 {
                if let Some(b) = self.build_next(&legal, cur, max_mode, max_cost, always) {
                    return Some(b);
                }
                cur -= 1;
            }
        }
        for _ in 0..4 {
            self.forced.push(Forced { units: SPECIAL_UNITS.to_vec(), close_to: None });
        }
        self.build_next(&legal, min_mode, max_mode, max_cost, false)
    }
}
