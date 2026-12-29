//! Commander Wars' Normal AI (ai/normalai.cpp, with the CoreAI pieces it calls from
//! ai/coreai.cpp, ai/coreai_predefinedai.cpp, ai/capturebuildingselector.cpp and
//! ai/transporterselector.cpp; Robosturm, LGPL-3.0, at 3205ace), ported to Rust on libaw.
//!
//! Upstream's AI object lives through a turn and plays it one action at a time. A libaw-arena
//! bot is called afresh for every action, which is the same as upstream's AI started anew
//! before each action: every step looks at every unit that hasn't moved. See the README for
//! everything that differs from upstream.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::cell::RefCell;

use commanderwars_core::board::*;
use commanderwars_core::counterpoint;
use commanderwars_core::cos::{ai_use_power, PowerInput, PowerUse, TurnMode};
use commanderwars_core::influence::InfluenceMap;
use commanderwars_core::ini::Weights;
use commanderwars_core::production::Production;
use libaw::actions::{unit_actions, Action, Pos, Then};
use libaw::data::{tables, BuildingKind, Power};
use libaw::rules::{can_carry, capacity, capture_amount, dist, is_foot, step_cost};
use libaw::{PlayerId, State, Unit, UnitId};

/// `CoreAI::MoveUnitData`.
struct UnitData {
    id: UnitId,
    mp: i32,
    min_r: i32,
    max_r: i32,
    /// `unitCosts`: the unit's value (`getCoUnitValue`).
    value: f32,
    pfs: Pfs,
    /// `virtualDamageData`: damage our units could do to it this turn (enemies only).
    virt: f32,
}

/// `CoreAI::DamageData`, with the tile it is done from.
#[derive(Clone, Copy)]
struct DamageData {
    target: Pos,
    from: Pos,
    funds: f32,
    hp_damage: f32,
    hp_diff: f32,
}

/// Which of upstream's Normal AI setups plays: the standard one, or the Counterpoint behavior
/// (`GameEnums::AiBehavior_Counterpoint`: counterpoint.ini over normal.ini, and Counterpoint's
/// production planner in place of the standard production system).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Profile {
    #[default]
    Normal,
    Counterpoint,
}

pub struct NormalAi<'a> {
    s: &'a State,
    me: PlayerId,
    profile: Profile,
    w: Weights,
    own: Vec<UnitData>,
    /// `m_EnemyUnits`: pruned enemies with their data, for counter damage.
    enemy_data: Vec<UnitData>,
    /// `pEnemyUnits` of the current pass.
    enemies: Vec<UnitId>,
    /// `pEnemyBuildings` of the current pass (neutral buildings included).
    enemy_buildings: Vec<Pos>,
    islands: RefCell<IslandMaps>,
    influence: InfluenceMap,
    used_transport: bool,
    legal: RefCell<BTreeMap<UnitId, Vec<Action>>>,
    /// The unit on each tile (cargo excluded), as `State::unit_at` finds it, built once.
    occupied: Vec<Option<UnitId>>,
    /// The buildings whose loss would lose me the game: my HQ, or with none, my last Lab
    /// (`board::deciding_buildings`).
    my_seats: Vec<Pos>,
}

const INF: i32 = i32::MAX;

/// How many turns ahead an enemy soldier is seen coming for my last Lab, and for my HQ (this
/// port's own).
const LAB_THREAT_TURNS: i32 = 2;
const HQ_THREAT_TURNS: i32 = 1;

impl<'a> NormalAi<'a> {
    pub fn new(s: &'a State) -> NormalAi<'a> {
        Self::with_profile(s, Profile::Normal)
    }

    pub fn with_profile(s: &'a State, profile: Profile) -> NormalAi<'a> {
        let me = s.current;
        let w = match profile {
            Profile::Normal => Weights::normal(),
            Profile::Counterpoint => Weights::counterpoint(),
        };
        let mut islands = IslandMaps::new();
        let influence = InfluenceMap::new(s, &mut islands);
        let mut ai = NormalAi {
            s,
            me,
            profile,
            w,
            own: Vec::new(),
            enemy_data: Vec::new(),
            enemies: Vec::new(),
            enemy_buildings: Vec::new(),
            islands: RefCell::new(islands),
            influence,
            used_transport: false,
            legal: RefCell::new(BTreeMap::new()),
            my_seats: deciding_buildings(s, me),
            occupied: {
                let mut v = alloc::vec![None; s.width as usize * s.height as usize];
                for u in on_map(s) {
                    let k = idx(s, (u.x, u.y));
                    if v[k].is_none() {
                        v[k] = Some(u.id);
                    }
                }
                v
            },
        };
        ai.prepare_enemy_data();
        ai.update_all_unit_data();
        ai
    }

    fn unit(&self, id: UnitId) -> &'a Unit {
        &self.s.units[&id]
    }

    /// `State::unit_at`, from the grid built in `new`.
    fn occupant(&self, p: Pos) -> Option<&'a Unit> {
        let s = self.s;
        if p.0 >= s.width || p.1 >= s.height {
            return None;
        }
        self.occupied[idx(s, p)].and_then(|id| s.units.get(&id))
    }

    /// Own units on the map in upstream's order (`GameMap::getSpUnits`: row by row).
    fn own_units(&self) -> impl Iterator<Item = &'a Unit> + '_ {
        let me = self.me;
        let mut v: Vec<&'a Unit> = on_map(self.s).filter(move |u| u.owner == me).collect();
        v.sort_by_key(|u| (u.y, u.x));
        v.into_iter()
    }

    /// Enemy units on the map, row by row (`Player::getSpEnemyUnits`).
    fn enemy_units_all(&self) -> Vec<&'a Unit> {
        let s = self.s;
        let mut v: Vec<&'a Unit> = on_map(s).filter(|u| !s.allied(u.owner, self.me)).collect();
        v.sort_by_key(|u| (u.y, u.x));
        v
    }

    fn own_buildings(&self) -> Vec<Pos> {
        self.s.buildings.iter().filter(|(_, b)| b.owner == Some(self.me)).map(|(&p, _)| p).collect()
    }

    /// `QmlVectorUnit::pruneEnemies(own units, own buildings, 10, EnemyPruneRange)`.
    fn prune_enemies(&self, enemies: Vec<&'a Unit>) -> Vec<&'a Unit> {
        let m = self.w.enemy_prune_range;
        let own: Vec<&Unit> = self.own_units().collect();
        let buildings = self.own_buildings();
        enemies.into_iter().filter(|e| {
            let mp = base_movement_points(e) as f32;
            let p = (e.x, e.y);
            own.iter().any(|o| (dist((o.x, o.y), p) as f32) < m * (mp + base_movement_points(o) as f32))
                || buildings.iter().any(|&b| (dist(b, p) as f32) < m * (mp + self.w.own_building_prune_range))
        }).collect()
    }

    /// `CoreAI::prepareEnemieData`.
    fn prepare_enemy_data(&mut self) {
        let s = self.s;
        let mut enemies = self.enemy_units_all();
        let mut buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner.is_none_or(|o| !s.allied(o, self.me))).map(|(&p, _)| p).collect();
        if self.used_transport {
            enemies = self.prune_enemies(enemies);
            let own: Vec<&Unit> = self.own_units().collect();
            let m = self.w.enemy_prune_range;
            buildings.retain(|&b| own.iter().any(|o| (dist((o.x, o.y), b) as f32) < m * base_movement_points(o) as f32));
        }
        self.enemies = enemies.iter().map(|u| u.id).collect();
        self.enemy_buildings = buildings;
    }

    fn create_unit_data(&self, u: &Unit, enemy: bool, others: &[UnitData]) -> UnitData {
        let s = self.s;
        let mp = movement_points(s, u);
        let (min_r, max_r) = fire_range(s, u);
        let mut d = UnitData { id: u.id, mp, min_r, max_r, value: co_unit_value(s, u), pfs: Pfs::empty(s, (u.x, u.y)), virt: 0.0 };
        let valid = !enemy || others.iter().any(|o| {
            let ou = self.unit(o.id);
            dist((u.x, u.y), (ou.x, ou.y)) as i32 <= mp + max_r + o.mp + o.max_r + 1
        });
        if valid {
            let budget = (self.w.influence_unit_range as f64 * mp as f64) as i32 - if u.moved { 1 } else { 0 };
            let collision = if enemy { Collision::OnlyNotMovedEnemies } else { Collision::Off };
            d.pfs = Pfs::explore(s, u, budget, collision);
        }
        d
    }

    /// `NormalAi::updateAllUnitData` at the start of a turn: unit data, sorting, virtual
    /// damage and the influence map.
    fn update_all_unit_data(&mut self) {
        let pruned = self.prune_enemies(self.enemy_units_all());
        let own: Vec<&Unit> = self.own_units().collect();
        let own_data: Vec<UnitData> = own.iter().map(|u| self.create_unit_data(u, false, &[])).collect();
        let enemy_data: Vec<UnitData> = pruned.iter().map(|u| self.create_unit_data(u, true, &own_data)).collect();
        self.own = own_data;
        self.enemy_data = enemy_data;
        self.sort_units_far_from_enemy_first(&pruned);
        self.calc_virtual_damage();
        // createUnitInfluenceMap
        let mut infl = core::mem::replace(&mut self.influence, InfluenceMap::new(self.s, &mut self.islands.borrow_mut()));
        for d in self.own.iter().chain(self.enemy_data.iter()) {
            infl.add_unit(self.s, self.unit(d.id), &d.pfs, d.mp);
        }
        infl.update_owners(self.s, self.me);
        self.influence = infl;
    }

    /// `CoreAI::sortUnitsFarFromEnemyFirst`.
    fn sort_units_far_from_enemy_first(&mut self, enemies: &[&Unit]) {
        let s = self.s;
        let key = |d: &UnitData| {
            let u = &s.units[&d.id];
            let de = enemies.iter().map(|e| dist((e.x, e.y), (u.x, u.y))).min().unwrap_or(u32::MAX);
            (can_capture(u.kind), core::cmp::Reverse(de), d.mp)
        };
        self.own.sort_by_key(key);
    }

    fn needs_refuel(&self, u: &Unit) -> bool {
        needs_refuel(u, self.w.fuel_resupply, self.w.ammo_resupply)
    }

    /// `NormalAi::isUsingUnit`.
    fn is_using_unit(&self, u: &Unit) -> bool {
        if self.needs_refuel(u) {
            return false;
        }
        let b = self.s.buildings.get(&(u.x, u.y));
        let h = hp_rounded(u) as f32;
        match b {
            None if h <= self.w.min_unit_health => return false,
            Some(b) if b.owner == Some(self.me) && h <= self.w.max_unit_health => return false,
            _ => {}
        }
        !u.moved
    }

    fn island_same(&self, u: &Unit, a: Pos, b: Pos) -> bool {
        let mt = tables().unit(u.kind).move_type;
        self.islands.borrow_mut().of(self.s, mt).same(self.s, a, b)
    }

    /// The legal action for `unit` ending at `to` with `then`, if there is one.
    fn act(&self, unit: UnitId, to: Pos, then: Then) -> Option<Action> {
        let mut cache = self.legal.borrow_mut();
        let list = cache.entry(unit).or_insert_with(|| unit_actions(self.s, unit));
        list.iter().find(|a| matches!(a, Action::Move { path, then: t, .. } if path.last() == Some(&to) && *t == then)).cloned()
    }

    fn can(&self, unit: UnitId, to: Pos, then: Then) -> bool {
        self.act(unit, to, then).is_some()
    }

    // ---- damage --------------------------------------------------------------------------

    /// `CoreAI::getAttacksFromField`.
    fn attacks_from_field(&self, u: &Unit, from: Pos, out: &mut Vec<DamageData>) {
        let s = self.s;
        let att = virtual_unit(u, from, u.hp.hi as i32);
        for t in targets_from(s, u, from) {
            let Some(def) = self.occupant(t) else { continue };
            let (x, wdmg) = battle_damage(s, &att, def);
            let (funds, atk, diff) = funds_damage(self.w.own_unit_value, x, wdmg, hp(u), unit_costs(s, u), hp(def), unit_costs(s, def));
            out.push(DamageData { target: t, from, funds, hp_damage: atk, hp_diff: diff });
        }
    }

    /// `CoreAI::getAttackTargets`: attacks from where it stands, and for units that can move
    /// and fire from every free tile its paths reach for less than `max_distance`.
    fn attack_targets(&self, d: &UnitData, max_distance: i32) -> Vec<DamageData> {
        let s = self.s;
        let u = self.unit(d.id);
        let mut out = Vec::new();
        self.attacks_from_field(u, (u.x, u.y), &mut out);
        if can_move_and_fire(u) {
            for p in d.pfs.nodes(s, max_distance) {
                if self.occupant(p).is_none() {
                    self.attacks_from_field(u, p, &mut out);
                }
            }
        }
        out
    }

    /// `CoreAI::getBestAttacksFromField`: the attacks with the highest funds damage.
    fn best_attacks_from_field(&self, u: &Unit, from: Pos, out: &mut Vec<(Pos, Pos, f32)>) {
        let mut v = Vec::new();
        self.attacks_from_field(u, from, &mut v);
        for dd in v {
            if dd.hp_diff < self.w.min_hp_damage {
                continue;
            }
            if out.is_empty() || out[0].2 == dd.funds {
                out.push((dd.target, from, dd.funds));
            } else if dd.funds > out[0].2 {
                out.clear();
                out.push((dd.target, from, dd.funds));
            }
        }
    }

    /// `NormalAi::calcVirtualDamage`.
    fn calc_virtual_damage(&mut self) {
        let mut adds: Vec<(Pos, f32)> = Vec::new();
        for d in &self.own {
            let u = self.unit(d.id);
            if !self.is_using_unit(u) {
                continue;
            }
            let mut attacks: Vec<(Pos, f32)> = Vec::new();
            for dd in self.attack_targets(d, (d.mp as f32 * 2.0 + 1.0) as i32) {
                if attacks.iter().any(|a| a.0 == dd.target) {
                    continue;
                }
                let dmg = if dist((u.x, u.y), dd.target) as i32 > d.mp {
                    let dis = (d.mp as f32 / 2.0 + 1.0) as i32;
                    dd.hp_damage / dis as f32
                } else {
                    dd.hp_damage
                };
                attacks.push((dd.target, dmg));
            }
            let n = attacks.len() as f32;
            for (p, dmg) in attacks {
                adds.push((p, self.w.enemy_unit_count_damage_reduction_multiplier * dmg / n));
            }
        }
        for (p, v) in adds {
            if let Some(e) = self.enemy_data.iter_mut().find(|e| { let u = &self.s.units[&e.id]; (u.x, u.y) == p }) {
                e.virt += v;
            }
        }
    }

    /// `NormalAi::calculateCaptureBonus`.
    fn capture_bonus(&self, enemy: &Unit, new_life: f32) -> f32 {
        let s = self.s;
        let mut ret = 1.0f32;
        let b = s.buildings.get(&(enemy.x, enemy.y));
        let capturing = b.filter(|b| b.capture < 20 && is_foot(enemy.kind) && b.owner.is_none_or(|o| !s.allied(o, enemy.owner)));
        if let Some(b) = capturing {
            let rest = b.capture;
            let cur = hp_rounded(enemy).max(1);
            let new_hp = new_life.ceil() as i32;
            let remaining = (rest as f32 / cur as f32).ceil() as i32;
            if remaining <= 1 {
                if new_hp <= 0 {
                    ret = self.w.anti_capture_bonus;
                } else {
                    let new_remaining = (rest as f32 / new_hp as f32).ceil() as i32;
                    ret = if remaining > new_remaining {
                        0.8
                    } else if (remaining == new_remaining && remaining < 2) || remaining == 0 {
                        1.0
                    } else {
                        (1 + (new_remaining - remaining) / remaining) as f32
                    };
                    if ret > self.w.anti_capture_bonus_score_reduction {
                        ret = ret / self.w.anti_capture_bonus_score_divider + self.w.anti_capture_bonus_score_reduction / self.w.anti_capture_bonus_score_divider;
                    }
                }
            }
        }
        if let Some(b) = b {
            let hq = self.my_seats.contains(&(enemy.x, enemy.y));
            if b.owner == Some(self.me) && hq && is_foot(enemy.kind) {
                ret *= self.w.anti_capture_hq_bonus;
            }
        }
        ret
    }

    /// `NormalAi::getOwnSupportDamage`, with the fast estimate as TheMasterCreed corrected it.
    fn own_support_damage(&self, attacker: UnitId, move_target: Pos, enemy: &Unit, enemy_hp: f32) -> (f32, f32) {
        let s = self.s;
        let mut support = 0.0;
        let mut hp_bonus = 0.0;
        for d in &self.own {
            let u = self.unit(d.id);
            if d.id == attacker || u.moved || !has_weapons(u) {
                continue;
            }
            let here = (u.x, u.y);
            if dist(move_target, here) as i32 > d.mp {
                continue;
            }
            let min_funds = -co_unit_value(s, u) * self.w.min_attack_funds;
            let mut froms = alloc::vec![here];
            if can_move_and_fire(u) {
                froms.extend(d.pfs.nodes(s, INF).into_iter().filter(|p| self.occupant(*p).is_none()));
            }
            let mut used: Vec<UnitId> = Vec::new();
            let mut best_funds = f32::MIN;
            let mut best_hp = f32::MIN;
            for from in froms {
                for dy in -d.max_r..=d.max_r {
                    for dx in -d.max_r..=d.max_r {
                        let r = dx.abs() + dy.abs();
                        if r < d.min_r || r > d.max_r {
                            continue;
                        }
                        let Some(t) = step(s, from, (dx, dy)) else { continue };
                        let Some(other) = self.occupant(t) else { continue };
                        let (x, wd) = fast_damage(u, other);
                        if other.id == enemy.id {
                            let (funds, atk, _) = funds_damage(self.w.own_unit_value, x, wd, hp(u), unit_costs(s, u), enemy_hp, unit_costs(s, other));
                            let new_hp = enemy_hp - atk;
                            let f = (funds * self.capture_bonus(enemy, new_hp)).trunc();
                            if f > min_funds && f > best_funds {
                                best_funds = f;
                                best_hp = atk;
                            }
                        } else if !used.contains(&other.id) && co_unit_value(s, other) >= self.w.cheap_unit_value {
                            used.push(other.id);
                        }
                    }
                }
            }
            if best_funds > min_funds {
                let n = (used.len() + 1) as f32;
                support += best_funds / n * self.w.support_damage_bonus;
                hp_bonus += best_hp / n * self.w.support_damage_bonus;
            }
        }
        (support, hp_bonus)
    }

    /// `CoreAI::isMoveableTile`: not one of our own production buildings in reach.
    fn moveable_tile(&self, d: &UnitData, p: Pos) -> bool {
        let s = self.s;
        match s.buildings.get(&p) {
            None => true,
            Some(b) => match b.owner {
                None => true,
                Some(o) if !s.allied(o, self.me) => true,
                Some(_) => !d.pfs.has(s, p) || !is_production(building_kind(s, p)),
            },
        }
    }

    /// `NormalAi::calculateCounterDamage`: what the enemy could take from `cur` standing at
    /// `pos`, in funds, plus the influence map's say. `target`: the enemy it attacks, which
    /// will have taken `taken` HP more.
    fn counter_damage(&self, cur: &UnitData, pos: Pos, target: Option<UnitId>, taken: f32) -> f32 {
        let s = self.s;
        let me_unit = self.unit(cur.id);
        let me_at = virtual_unit(me_unit, pos, me_unit.hp.hi as i32);
        // Damage per HP of each enemy kind, kept only for enemies that took no damage
        // (TheMasterCreed's CounterDamage::Memo).
        let mut memo: BTreeMap<u8, f32> = BTreeMap::new();
        let mut counter = 0.0f32;
        for e in &self.enemy_data {
            let eu = self.unit(e.id);
            let epos = (eu.x, eu.y);
            let d = dist(pos, epos) as i32;
            let memoed = memo.get(&(eu.kind as u8)).copied();
            let mut move_range = 0;
            let mut move_and_fire = false;
            if d <= e.mp + e.max_r {
                move_and_fire = can_move_and_fire(eu);
                if move_and_fire {
                    move_range = e.mp;
                }
            }
            if !(d <= move_range + e.max_r && (memoed.is_some_and(|m| m >= 0.0) || (memoed.is_none() && is_attackable(eu, &me_at)))) {
                continue;
            }
            let mut enemy_damage = e.virt;
            if Some(e.id) == target {
                enemy_damage += taken;
            }
            enemy_damage *= self.w.enemy_counter_damage_multiplier;
            let ehp = hp(eu);
            if enemy_damage >= ehp * 10.0 {
                continue;
            }
            let mut x = -1.0f32;
            let mut wdmg = 0.0f32;
            let mut compute = |from: Pos| -> (f32, f32) {
                if let Some(m) = memoed {
                    return (m * ehp / 10.0, 0.0);
                }
                // calcVirtuelUnitDamage: the enemy, weakened by what we may do to it first.
                let att = virtual_unit(eu, from, (eu.hp.hi as f32 - enemy_damage) as i32);
                let (x, w) = battle_damage(s, &att, &me_at);
                if x >= 0.0 && enemy_damage <= 0.0 {
                    memo.insert(eu.kind as u8, x * 10.0 / ehp);
                }
                (x, w)
            };
            if d >= e.min_r && d <= e.max_r {
                (x, wdmg) = compute(epos);
                if x >= self.w.not_attackable_damage {
                    for o in &self.own {
                        let ou = self.unit(o.id);
                        let od = dist((ou.x, ou.y), epos) as i32;
                        if od >= e.min_r && od <= e.max_r && is_attackable(eu, ou) && o.value > 0.0 && cur.value > 0.0 {
                            x -= x * 0.5 * if cur.value > o.value { o.value / cur.value } else { cur.value / o.value };
                        }
                    }
                }
            } else if move_and_fire {
                let targets = e.pfs.nodes(s, e.mp + 1);
                let mut found = false;
                for &t in &targets {
                    let td = dist(pos, t) as i32;
                    if td >= e.min_r && td <= e.max_r && self.occupant(t).is_none_or(|o| o.id == e.id) {
                        (x, wdmg) = compute(t);
                        found = true;
                        break;
                    }
                }
                if found && x >= self.w.not_attackable_damage {
                    let ei = {
                        let mt = tables().unit(eu.kind).move_type;
                        let mut im = self.islands.borrow_mut();
                        let isl = im.of(s, mt);
                        (isl.get(s, epos), targets.iter().map(|&t| isl.get(s, t)).collect::<Vec<i32>>())
                    };
                    for o in &self.own {
                        let ou = self.unit(o.id);
                        for (ti, &t) in targets.iter().enumerate() {
                            let od = dist((ou.x, ou.y), t) as i32;
                            if od >= e.min_r && od <= e.max_r && ei.0 == ei.1[ti]
                                && self.occupant(t).is_none_or(|x| s.allied(x.owner, self.me)) {
                                if o.value > 0.0 && cur.value > 0.0 {
                                    x -= x * 0.5 * if cur.value > o.value { o.value / cur.value } else { cur.value / o.value };
                                }
                                break;
                            }
                        }
                    }
                }
            }
            if x < 0.0 {
                x = 0.0;
            }
            if x > 0.0 {
                let (funds, _, _) = funds_damage(self.w.own_unit_value, x, wdmg, ehp, unit_costs(s, eu), hp(me_unit), unit_costs(s, me_unit));
                counter += funds.trunc();
            }
        }
        // AWBW has no buildings that fire (calculateCounteBuildingDamage is 0).
        counter + self.influence.modifier(s, me_unit, pos, self.w.influence_ignore_value, self.w.influence_multiplier)
    }

    /// `NormalAi::getBestAttackTarget`.
    fn best_attack_target(&self, d: &UnitData, list: &[DamageData]) -> Option<usize> {
        let s = self.s;
        let u = self.unit(d.id);
        let mut target = None;
        let mut current = i32::MIN;
        let mut defense = 0;
        let min_funds = -d.value * self.w.min_attack_funds;
        for (i, dd) in list.iter().enumerate() {
            let enemy = self.occupant(dd.target);
            let mut funds: i32;
            let mut bonus = 0.0;
            if let Some(e) = enemy {
                let new_hp = hp(e) - dd.hp_damage;
                funds = (dd.funds * self.capture_bonus(e, new_hp)) as i32;
                if funds as f32 > min_funds && new_hp > 0.0 {
                    let (sd, hb) = self.own_support_damage(d.id, dd.from, e, new_hp);
                    funds = (funds as f32 + sd) as i32;
                    bonus = hb;
                }
                if d.min_r > 1 {
                    funds = (funds as f32 * self.w.own_indirect_attack_value) as i32;
                }
                if new_hp <= 0.0 {
                    funds = (funds as f32 * self.w.enemy_kill_bonus) as i32;
                }
                if fire_range(s, e).0 > 1 {
                    funds = (funds as f32 * self.w.enemy_indirect_bonus) as i32;
                }
                if !self.moveable_tile(d, dd.from) {
                    funds = (funds as f32 - self.w.own_prodction_malus) as i32;
                }
            } else {
                funds = dd.funds as i32;
            }
            let mut cd = self.counter_damage(d, dd.from, enemy.map(|e| e.id), dd.hp_damage + bonus);
            if cd < 0.0 {
                cd = 0.0;
            }
            funds = (funds as f32 - cd) as i32;
            let tdef = defense_at(s, u, dd.target);
            if funds as f32 >= min_funds && dd.hp_diff >= self.w.min_hp_damage && (funds > current || (funds == current && tdef > defense)) {
                current = funds;
                target = Some(i);
                defense = tdef;
            }
        }
        target
    }

    // ---- moving ---------------------------------------------------------------------------

    /// `NormalAi::suicide`: the best all-in attack.
    fn suicide(&self, d: &UnitData) -> Option<Action> {
        let s = self.s;
        let u = self.unit(d.id);
        let mut best = Vec::new();
        self.best_attacks_from_field(u, (u.x, u.y), &mut best);
        if can_move_and_fire(u) {
            for p in d.pfs.nodes(s, d.mp + 1) {
                if self.occupant(p).is_none() {
                    self.best_attacks_from_field(u, p, &mut best);
                }
            }
        }
        let &(target, from, z) = best.first()?;
        if z >= -co_unit_value(s, u) * self.w.min_suicide_damage {
            return self.act(d.id, from, Then::Attack { target });
        }
        None
    }

    /// `NormalAi::moveToSafety`: (tile, least damage there, whether every tile was the same).
    fn move_to_safety(&self, d: &UnitData, target: Pos) -> (Pos, f32, bool) {
        let s = self.s;
        let u = self.unit(d.id);
        let mut ret = (u.x, u.y);
        let mut least = f32::MAX;
        let mut shortest = i32::MAX;
        let mut all_equal = true;
        for p in d.pfs.nodes(s, d.mp + 1) {
            if self.occupant(p).is_some() {
                continue;
            }
            let mut cd = self.counter_damage(d, p, None, 0.0);
            if cd < 0.0 {
                cd = 0.0;
            }
            if least < f32::MAX && least as i32 != cd as i32 {
                all_equal = false;
            }
            let dd = dist(target, p) as i32;
            if cd < least || (cd as i32 == least as i32 && dd < shortest && dd > 0) {
                ret = p;
                least = cd;
                shortest = dd;
            }
        }
        (ret, least, all_equal)
    }

    /// `NormalAi::getMoveTargetField`: the furthest tile along `path` (start first) that is
    /// safe enough, or None.
    fn move_target_field(&self, d: &UnitData, path: &[Pos]) -> Option<usize> {
        let s = self.s;
        let min = d.value * self.w.min_movement_damage;
        let mut best_min = min;
        let mut best = None;
        for i in (0..path.len()).rev() {
            let p = path[i];
            let free = self.occupant(p).is_none_or(|o| o.id == d.id);
            if free && d.pfs.cost(s, p).is_some_and(|c| c <= d.mp) && self.moveable_tile(d, p) {
                let cd = self.counter_damage(d, p, None, 0.0);
                if cd <= best_min && (i != 0 || cd <= 0.0) {
                    best = Some(i);
                    if cd <= 0.0 {
                        return best;
                    }
                    best_min = cd;
                }
            }
        }
        best
    }

    /// The actions upstream tries at the end of a move: fire, supply, hide, capture, wait.
    fn finish_move(&self, d: &UnitData, end: Pos) -> Option<Action> {
        let s = self.s;
        let u = self.unit(d.id);
        let stays = end == (u.x, u.y);
        let locked = stays && hp(u) * 10.0 < self.w.locked_unit_hp * 10.0;
        let value = co_unit_value(s, u);
        if hp(u) > self.w.no_move_attack_hp || locked {
            if can_move_and_fire(u) || stays {
                let mut best = Vec::new();
                self.best_attacks_from_field(u, end, &mut best);
                if let Some(&(target, _, z)) = best.first() {
                    if z >= -value * self.w.min_suicide_damage || locked {
                        if let Some(a) = self.act(d.id, end, Then::Attack { target }) {
                            return Some(a);
                        }
                    }
                }
            }
        }
        if u.kind == libaw::data::UnitType::APC {
            if let Some(a) = self.act(d.id, end, Then::Supply) {
                return Some(a);
            }
        }
        if let Some(a) = self.act(d.id, end, Then::Hide) {
            return Some(a);
        }
        if self.can(d.id, end, Then::Unhide) && self.counter_damage(d, end, None, 0.0) <= 0.0 {
            return self.act(d.id, end, Then::Unhide);
        }
        if can_move_and_fire(u) || stays {
            let mut best = Vec::new();
            self.best_attacks_from_field(u, end, &mut best);
            if let Some(&(target, _, z)) = best.first() {
                if z >= -value * self.w.min_suicide_damage {
                    if let Some(a) = self.act(d.id, end, Then::Attack { target }) {
                        return Some(a);
                    }
                }
            }
        }
        if let Some(a) = self.act(d.id, end, Then::Capture) {
            return Some(a);
        }
        self.act(d.id, end, Then::Wait)
    }

    /// `NormalAi::moveUnit`.
    fn move_unit(&self, d: &UnitData, targets: &[(Pos, f32)], transporters: &[(Pos, f32)], shorten: bool) -> Option<Action> {
        if targets.is_empty() {
            return None;
        }
        let s = self.s;
        let u = self.unit(d.id);
        let (field, _) = targeted_field(s, u, targets, d.mp)?;
        let target_unit = self.occupant(field);
        if transporters.iter().any(|t| t.0 == field) && target_unit.is_some_and(|t| !t.moved || self.used_transport) {
            if let Some(a) = self.act(d.id, field, Then::Load) {
                return Some(a);
            }
        } else if !shorten && targets.iter().any(|t| t.0 == field) {
            let path = closest_reachable_path(s, u, &d.pfs, field, d.mp);
            let end = path.last().copied().unwrap_or((u.x, u.y));
            if let Some(a) = self.act(d.id, end, Then::Capture) {
                return Some(a);
            }
            if let Some(a) = self.act(d.id, end, Then::Wait) {
                return Some(a);
            }
            return None;
        }
        let mut path = closest_reachable_path(s, u, &d.pfs, field, d.mp);
        if path.is_empty() {
            path.push((u.x, u.y));
        }
        let end = match self.move_target_field(d, &path) {
            Some(i) if i != 0 => path[i],
            _ => {
                let far = *path.last().unwrap();
                let (ret, min_damage, all_equal) = self.move_to_safety(d, far);
                if (ret == (u.x, u.y) || min_damage > co_unit_value(s, u) / 2.0 || all_equal) && min_damage > 0.0 {
                    if let Some(a) = self.suicide(d) {
                        return Some(a);
                    }
                }
                ret
            }
        };
        self.finish_move(d, end)
    }

    // ---- steps ----------------------------------------------------------------------------

    fn capture_points(&self, u: &Unit) -> i32 {
        let s = self.s;
        match s.buildings.get(&(u.x, u.y)) {
            Some(b) if b.capture < 20 && is_foot(u.kind) && b.owner.is_none_or(|o| !s.allied(o, u.owner)) => 20 - b.capture,
            _ => 0,
        }
    }

    fn construction_list_len(&self, p: Pos) -> i32 {
        let s = self.s;
        let classes: &[libaw::data::MoveType] = {
            use libaw::data::MoveType as M;
            match building_kind(s, p) {
                Some(BuildingKind::Base) => &[M::F, M::B, M::T, M::W, M::P],
                Some(BuildingKind::Airport) => &[M::A],
                Some(BuildingKind::Port) => &[M::S, M::L],
                Some(BuildingKind::Megabase) => &[M::F, M::B, M::T, M::W, M::P, M::A],
                _ => &[],
            }
        };
        tables().units().filter(|(k, i)| classes.contains(&i.move_type) && !s.banned.contains(k)).count() as i32
    }

    /// `CaptureBuildingSelector::getPrio`.
    fn capture_prio(&self, p: Pos, far: bool) -> i32 {
        let s = self.s;
        let kind = building_kind(s, p);
        let mut prio = i32::MIN;
        if kind == Some(BuildingKind::HQ) || self.enemy_last_lab(p) {
            prio = i32::MAX;
        } else if is_production(kind) {
            prio = self.construction_list_len(p);
        }
        if prio < i32::MAX / 2 {
            if s.buildings.get(&p).and_then(|b| b.owner).is_some_and(|o| !s.allied(o, self.me)) {
                prio += 1;
            }
            if !far && prio > 0 {
                prio += 2048;
            }
        }
        prio
    }

    // ---- Defending the HQ, or the last Lab (this port's own; nothing here is upstream's) -----

    /// Is the building at `p` an enemy's last Lab, whose capture beats them?
    fn enemy_last_lab(&self, p: Pos) -> bool {
        let s = self.s;
        s.buildings.get(&p).and_then(|b| b.owner).is_some_and(|o| !s.allied(o, self.me) && last_lab(s, o) == Some(p))
    }

    /// Defends my HQ, or with none my last Lab, before anything else a unit might do. Upstream's
    /// steps never look ahead at a capture: captures and trades come first, and an enemy on its
    /// way isn't seen.
    /// - A capture that takes an enemy's HQ or last Lab this turn comes first.
    /// - An enemy soldier standing on mine is attacked by every unit that can, until it is gone.
    /// - While an enemy soldier could be there soon (`threatened`), a unit of mine stands on it
    ///   (nobody can capture under a unit); if none can get there yet, one walks toward a last Lab.
    fn guard_seats(&self) -> Option<Action> {
        let s = self.s;
        let wins: Vec<(Pos, i32)> = s.players.iter()
            .filter(|p| !s.allied(p.id, self.me))
            .flat_map(|p| deciding_buildings(s, p.id))
            .map(|p| (p, s.buildings[&p].capture))
            .collect();
        for d in &self.own {
            let u = self.unit(d.id);
            if u.moved || !can_capture(u.kind) {
                continue;
            }
            for &(p, left) in &wins {
                if capture_amount(s, u, u.hp.display_hi()) >= left {
                    if let Some(a) = self.act(d.id, p, Then::Capture) {
                        return Some(a);
                    }
                }
            }
        }
        self.my_seats.iter().find_map(|&p| self.guard_seat(p))
    }

    fn guard_seat(&self, seat: Pos) -> Option<Action> {
        let s = self.s;
        match self.occupant(seat) {
            Some(e) if s.allied(e.owner, self.me) => {
                if e.owner != self.me || e.moved || !self.threatened(seat) {
                    return None;
                }
                self.stand_on(self.own.iter().find(|d| d.id == e.id)?, seat)
            }
            Some(e) => if can_capture(e.kind) { self.attack_occupant(e) } else { None },
            None => {
                if !self.threatened(seat) {
                    return None;
                }
                // Whoever can be there this turn: not a unit in the middle of a capture, then a
                // healthy one, then the cheapest.
                let key = |d: &&UnitData| {
                    let u = self.unit(d.id);
                    (self.capture_points(u) > 0, hp_rounded(u) < 7, unit_costs(s, u) as i32)
                };
                let here = |d: &&UnitData| !self.unit(d.id).moved && self.can(d.id, seat, Then::Wait);
                if let Some(d) = self.own.iter().filter(here).min_by_key(key) {
                    return self.stand_on(d, seat);
                }
                // A soldier needs two turns to take an HQ: if nobody can stand on it now, there is
                // still a turn to attack him on it. A last Lab gets a unit on its way sooner.
                if building_kind(s, seat) == Some(BuildingKind::HQ) {
                    return None;
                }
                // Else the soonest there of the units that can walk to it; one unit is enough, so
                // nobody else sets out if that one has already moved this turn.
                let (_, d) = self.own.iter().filter(|d| d.mp > 0)
                    .filter_map(|d| {
                        let u = self.unit(d.id);
                        let c = Pfs::explore(s, u, d.mp * LAB_THREAT_TURNS, Collision::Off).cost(s, seat)?;
                        Some(((c + d.mp - 1) / d.mp, d))
                    })
                    .min_by_key(|(turns, d)| (*turns, !self.unit(d.id).moved, key(d)))?;
                if self.unit(d.id).moved {
                    return None;
                }
                self.move_unit(d, &[(seat, 1.0)], &[], true)
            }
        }
    }

    /// Can an enemy soldier reach my building at `p` soon (`HQ_THREAT_TURNS`, `LAB_THREAT_TURNS`), units aside?
    fn threatened(&self, p: Pos) -> bool {
        let s = self.s;
        let turns = if building_kind(s, p) == Some(BuildingKind::HQ) { HQ_THREAT_TURNS } else { LAB_THREAT_TURNS };
        self.enemy_units_all().into_iter().filter(|e| can_capture(e.kind)).any(|e| {
            let budget = movement_points(s, e) * turns;
            dist((e.x, e.y), p) as i32 <= budget
                && Pfs::explore_with(s, e, budget, |s, _, to| step_cost(s, e, s.terrain_at(to.0, to.1)).map(|c| c as i32)).has(s, p)
        })
    }

    /// Ends a unit's move on my HQ or last Lab, firing from there if the shot is worth it.
    fn stand_on(&self, d: &UnitData, seat: Pos) -> Option<Action> {
        let u = self.unit(d.id);
        if can_move_and_fire(u) || (u.x, u.y) == seat {
            let mut best = Vec::new();
            self.best_attacks_from_field(u, seat, &mut best);
            if let Some(&(target, _, z)) = best.first() {
                if z >= -co_unit_value(self.s, u) * self.w.min_suicide_damage {
                    if let Some(a) = self.act(d.id, seat, Then::Attack { target }) {
                        return Some(a);
                    }
                }
            }
        }
        self.act(d.id, seat, Then::Wait)
    }

    /// The best attack on the enemy soldier on my HQ or last Lab: one that kills it, else indirects
    /// (they leave the tiles beside it free), else the most damage; then the cheapest attacker.
    fn attack_occupant(&self, e: &Unit) -> Option<Action> {
        let mut best: Option<((bool, bool, i32, i32), Action)> = None;
        for d in &self.own {
            let u = self.unit(d.id);
            if u.moved || !has_weapons(u) {
                continue;
            }
            for dd in self.attack_targets(d, d.mp + 1) {
                if dd.target != (e.x, e.y) || dd.hp_damage <= 0.0 {
                    continue;
                }
                let kills = dd.hp_damage >= hp(e);
                let key = (kills, d.min_r > 1, (dd.hp_damage * 10.0) as i32, -(unit_costs(self.s, u) as i32));
                if best.as_ref().is_none_or(|(k, _)| key > *k) {
                    if let Some(a) = self.act(d.id, dd.from, Then::Attack { target: dd.target }) {
                        best = Some((key, a));
                    }
                }
            }
        }
        best.map(|(_, a)| a)
    }

    /// `NormalAi::captureBuildings` (`CaptureBuildingSelector::getNextCaptureBuilding`).
    fn capture_buildings(&self) -> Option<Action> {
        let s = self.s;
        // (x, y, unit index, far away)
        let mut infos: Vec<(Pos, usize, bool)> = Vec::new();
        // getTargetBuildings stops at the first unit already capturing; that capture is done
        // only if no unit before it in the order has a target of its own.
        let mut continuing = None;
        for (i, d) in self.own.iter().enumerate() {
            let u = self.unit(d.id);
            if u.moved || !can_capture(u.kind) {
                continue;
            }
            if self.capture_points(u) > 0 {
                if let Some(a) = self.act(d.id, (u.x, u.y), Then::Capture) {
                    continuing = Some(a);
                    break;
                }
            }
            for p in d.pfs.nodes(s, INF) {
                let c = d.pfs.cost(s, p).unwrap_or(INF);
                if c < d.mp + 1 {
                    if self.can(d.id, p, Then::Capture) {
                        infos.push((p, i, false));
                    }
                } else if let Some(b) = s.buildings.get(&p) {
                    // COREAI.highPrioBuildings: neutral Bases are worth a longer walk.
                    if b.owner.is_none() && building_kind(s, p) == Some(BuildingKind::Base) && self.occupant(p).is_none() {
                        infos.push((p, i, true));
                    }
                }
            }
        }
        for (i, d) in self.own.iter().enumerate() {
            let u = self.unit(d.id);
            if u.moved || !can_capture(u.kind) {
                continue;
            }
            let mut captures: Vec<(Pos, usize, bool)> = infos.iter().copied().filter(|c| c.1 == i).collect();
            if captures.is_empty() {
                continue;
            }
            let mut index = 0usize;
            if captures.len() > 1 {
                // findSingleCaptureBuilding
                let mut perform = false;
                let mut prio = -1;
                let mut i2 = 0;
                while i2 < captures.len() {
                    let c = captures[i2];
                    let mut n = 0;
                    for o in &infos {
                        if o.0 == c.0 {
                            if o.2 == c.2 || (o.2 && !c.2) { n += 1 } else { n -= 1 }
                        }
                    }
                    if n <= 0 {
                        captures.remove(i2);
                        continue;
                    }
                    let production = is_production(building_kind(s, c.0));
                    if (n == 1 && !perform) || production {
                        let mut test = self.capture_prio(c.0, c.2);
                        if production && n == 1 {
                            test = test.saturating_add(1);
                        }
                        if !perform || test > prio {
                            prio = test;
                            index = i2;
                        }
                        perform = true;
                    }
                    i2 += 1;
                }
                if !perform {
                    if captures.is_empty() {
                        continue;
                    }
                    let mut prio = -1;
                    index = 0;
                    for (k, c) in captures.iter().enumerate() {
                        let test = self.capture_prio(c.0, c.2);
                        if test > prio {
                            index = k;
                            prio = test;
                        }
                    }
                }
            }
            let (p, _, far) = captures[index];
            if far {
                // Upstream stops at the first unit with a target, even when this move fails.
                return self.move_unit(d, &[(p, 1.0)], &[], true);
            }
            return self.act(d.id, p, Then::Capture).or(continuing);
        }
        continuing
    }

    /// `NormalAi::joinCaptureBuildings`.
    fn join_capture_buildings(&self) -> Option<Action> {
        let s = self.s;
        for d in &self.own {
            let u = self.unit(d.id);
            if u.moved || !can_capture(u.kind) {
                continue;
            }
            for p in d.pfs.nodes(s, d.mp + 1) {
                if let Some(o) = self.occupant(p) {
                    if o.id != u.id && self.capture_points(o) > 0 {
                        if let Some(a) = self.act(d.id, p, Then::Join) {
                            return Some(a);
                        }
                    }
                }
            }
        }
        None
    }

    fn is_support_unit(u: &Unit) -> bool {
        matches!(u.kind, libaw::data::UnitType::APC | libaw::data::UnitType::BlackBoat)
    }

    /// `CoreAI::moveSupport`.
    fn move_support(&self, use_transporters: bool) -> Option<Action> {
        let s = self.s;
        let funds = s.player(self.me).map(|p| p.funds).unwrap_or(0) as f32;
        let mut targets: Vec<(Pos, Pos)> = Vec::new();
        let own: Vec<&Unit> = self.own_units().collect();
        for pass in 0..2 {
            for u in &own {
                if pass == 0 && !(hp_rounded(u) < 10 && unit_costs(s, u) / 10.0 <= funds) {
                    continue;
                }
                for dd in NEIGHBOURS {
                    if let Some(p) = step(s, (u.x, u.y), dd) {
                        if self.occupant(p).is_none() && !targets.iter().any(|t| t.0 == p) {
                            targets.push((p, (u.x, u.y)));
                        }
                    }
                }
            }
        }
        for u in &own {
            if u.moved || !u.cargo.is_empty() || !Self::is_support_unit(u) || (capacity(u.kind) > 0 && !use_transporters) {
                continue;
            }
            let pfs = Pfs::explore(s, u, movement_points(s, u), Collision::Off);
            for p in pfs.nodes(s, INF) {
                if let Some(&(_, owner_pos)) = targets.iter().find(|t| t.0 == p) {
                    if owner_pos == (u.x, u.y) {
                        continue;
                    }
                    let then = if u.kind == libaw::data::UnitType::APC { Then::Supply } else { Then::Repair { target: owner_pos } };
                    if let Some(a) = self.act(u.id, p, then) {
                        return Some(a);
                    }
                }
            }
        }
        None
    }

    /// `NormalAi::fireWithUnits`.
    fn fire_with_units(&self, min_fire: i32, min_max_fire: i32, max_fire: i32) -> Option<Action> {
        for d in &self.own {
            let u = self.unit(d.id);
            let info = tables().unit(u.kind);
            let out_of_ammo = info.ammo > 0 && u.ammo == 0 && !info.second_weapon;
            if u.moved || (self.needs_refuel(u) && u.fuel != 0) || d.min_r < min_fire || d.max_r < min_max_fire || d.max_r > max_fire || out_of_ammo || !has_weapons(u) {
                continue;
            }
            let list = self.attack_targets(d, d.mp + 1);
            if let Some(i) = self.best_attack_target(d, &list) {
                let dd = list[i];
                if let Some(a) = self.act(d.id, dd.from, Then::Attack { target: dd.target }) {
                    return Some(a);
                }
            }
        }
        None
    }

    fn repair_targets(&self, u: &Unit) -> Vec<(Pos, f32)> {
        let s = self.s;
        self.own_buildings().into_iter().filter(|&p| self.occupant(p).is_none() && repairs(s, u, p)).map(|p| (p, 1.0)).collect()
    }

    fn transporter_targets(&self, u: &Unit) -> Vec<(Pos, f32)> {
        self.own_units().filter(|t| t.id != u.id && can_carry(t.kind, u.kind) && t.cargo.len() < capacity(t.kind)).map(|t| ((t.x, t.y), 1.0)).collect()
    }

    /// `NormalAi::repairUnits`.
    fn repair_units(&self) -> Option<Action> {
        for d in &self.own {
            let u = self.unit(d.id);
            if self.is_using_unit(u) || u.moved {
                continue;
            }
            let mut targets = self.repair_targets(u);
            let mut transporters = Vec::new();
            if self.needs_refuel(u) {
                transporters = self.transporter_targets(u);
                targets.extend(transporters.iter().copied());
            }
            if let Some(a) = self.move_unit(d, &targets, &transporters, false) {
                return Some(a);
            }
            if let Some(a) = self.suicide(d) {
                return Some(a);
            }
        }
        None
    }

    /// `NormalAi::getBestRefillTarget`: (move to, unit to refill).
    fn best_refill_target(&self, d: &UnitData, max_count: usize) -> Option<(Pos, Pos)> {
        let s = self.s;
        let mut found = false;
        let mut best: Option<(Pos, Pos)> = None;
        let mut highest = 0;
        for p in d.pfs.nodes(s, d.mp + 1) {
            if self.occupant(p).is_some() {
                continue;
            }
            let mut n = 0;
            let mut last = p;
            for dd in NEIGHBOURS {
                let Some(q) = step(s, p, dd) else { continue };
                if let Some(o) = self.occupant(q) {
                    if o.owner == self.me && self.needs_refuel(o) {
                        n += 1;
                        found = true;
                        last = q;
                        if n == max_count {
                            return Some((p, q));
                        }
                    }
                }
            }
            if n > highest {
                best = Some((p, last));
                highest = n;
            }
        }
        if found { best } else { None }
    }

    /// `NormalAi::refillUnits`.
    fn refill_units(&self) -> Option<Action> {
        let s = self.s;
        for d in &self.own {
            let u = self.unit(d.id);
            if !self.is_using_unit(u) || !u.cargo.is_empty() || !Self::is_support_unit(u) {
                continue;
            }
            let apc = u.kind == libaw::data::UnitType::APC;
            if let Some((to, refill)) = self.best_refill_target(d, if apc { 4 } else { 1 }) {
                let then = if apc { Then::Supply } else { Then::Repair { target: refill } };
                if let Some(a) = self.act(d.id, to, then) {
                    return Some(a);
                }
            } else if self.used_transport {
                let mut targets = Vec::new();
                for o in self.own_units().filter(|o| self.needs_refuel(o)) {
                    for dd in NEIGHBOURS {
                        if let Some(p) = step(s, (o.x, o.y), dd) {
                            if self.island_same(u, (u.x, u.y), p) && !targets.iter().any(|t: &(Pos, f32)| t.0 == p) {
                                targets.push((p, 1.0));
                            }
                        }
                    }
                }
                if let Some(a) = self.move_unit(d, &targets, &[], true) {
                    return Some(a);
                }
            }
        }
        None
    }

    /// `CoreAI::hasTargets` as moveUnits calls it: an enemy it can attack, or a building it
    /// can capture, on its island within 2.25 times its movement.
    fn has_targets(&self, d: &UnitData) -> bool {
        let s = self.s;
        let u = self.unit(d.id);
        let here = (u.x, u.y);
        let reach = (d.mp as f32 * self.w.min_same_island_distance) as u32;
        for &e in &self.enemies {
            let eu = self.unit(e);
            if dist((eu.x, eu.y), here) <= reach && self.island_same(u, here, (eu.x, eu.y)) && is_attackable(u, eu) {
                return true;
            }
        }
        if can_capture(u.kind) {
            for &b in &self.enemy_buildings {
                if dist(b, here) <= reach && self.island_same(u, here, b) && is_capturable(building_kind(s, b)) {
                    return true;
                }
            }
        }
        false
    }

    fn capture_targets(&self, u: &Unit) -> Vec<(Pos, f32)> {
        let s = self.s;
        if !can_capture(u.kind) {
            return Vec::new();
        }
        self.enemy_buildings.iter().copied()
            .filter(|&p| can_move_over(s, u, p) && is_capturable(building_kind(s, p)) && self.occupant(p).is_none())
            .map(|p| (p, 1.0)).collect()
    }

    /// `appendAttackTargets` and `appendAttackTargetsIgnoreOwnUnits`.
    fn append_attack_targets(&self, u: &Unit, modifier: f32, targets: &mut Vec<(Pos, f32)>) {
        let s = self.s;
        let r = fire_range(s, u).1;
        for ignore_own in [false, true] {
            for &e in &self.enemies {
                let eu = self.unit(e);
                if !is_attackable(u, eu) {
                    continue;
                }
                for dy in -r..=r {
                    let dx_abs = r - dy.abs();
                    for dx in if dx_abs == 0 { alloc::vec![0] } else { alloc::vec![-dx_abs, dx_abs] } {
                        let Some(p) = step(s, (eu.x, eu.y), (dx, dy)) else { continue };
                        let occ = self.occupant(p);
                        let z = if ignore_own { 4.0 + modifier } else { modifier };
                        let ok = if ignore_own { occ.is_some_and(|o| s.allied(o.owner, self.me)) } else { occ.is_none() };
                        if ok && can_move_over(s, u, p) && !targets.iter().any(|t| t.0 == p && t.1 == z) {
                            targets.push((p, z));
                        }
                    }
                }
            }
        }
    }

    /// `NormalAi::moveUnits`.
    fn move_units(&self, min_fire: i32, max_fire: i32, support: bool) -> Option<Action> {
        let s = self.s;
        for d in &self.own {
            let u = self.unit(d.id);
            let base_max = tables().unit(u.kind).range[1] as i32;
            if u.moved || base_max < min_fire || base_max > max_fire || !has_weapons(u) || !u.cargo.is_empty() {
                continue;
            }
            if !(self.used_transport || (self.is_using_unit(u) && self.has_targets(d))) {
                continue;
            }
            let mut targets = self.capture_targets(u);
            let modifier = if targets.is_empty() { 1.0 } else { 5.0 };
            self.append_attack_targets(u, modifier, &mut targets);
            if targets.is_empty() {
                targets = self.repair_targets(u);
            }
            if support && Self::is_support_unit(u) {
                for o in self.own_units().filter(|o| o.id != u.id) {
                    for dd in NEIGHBOURS {
                        if let Some(p) = step(s, (o.x, o.y), dd) {
                            if self.occupant(p).is_none() && !targets.iter().any(|t| t.0 == p && t.1 == 1.0 + modifier) {
                                targets.push((p, 1.0 + modifier));
                            }
                        }
                    }
                }
            }
            if let Some(a) = self.move_unit(d, &targets, &[], true) {
                return Some(a);
            }
        }
        None
    }

    /// `NormalAi::loadUnits`.
    fn load_units(&self) -> Option<Action> {
        for d in &self.own {
            let u = self.unit(d.id);
            if u.moved || !(capacity(u.kind) == 0 || (!u.cargo.is_empty() && self.used_transport)) {
                continue;
            }
            let transporters = self.transporter_targets(u);
            if let Some(a) = self.move_unit(d, &transporters, &transporters, false) {
                return Some(a);
            }
        }
        None
    }

    /// Unload tiles for capturing (`appendUnloadTargetsForCapturing`): free tiles next to a
    /// building to capture, where the transport can unload and a capturer can stand.
    fn unload_targets_for_capturing(&self, t: &Unit) -> Vec<(Pos, f32)> {
        let s = self.s;
        let mut out: Vec<(Pos, f32)> = Vec::new();
        let mut seen = alloc::vec![false; s.width as usize * s.height as usize];
        let capturers: Vec<&Unit> = t.cargo.iter().map(|c| self.unit(*c)).filter(|c| can_capture(c.kind)).collect();
        let Some(first) = capturers.first() else { return out };
        for &b in &self.enemy_buildings {
            if !can_move_over(s, first, b) || !is_capturable(building_kind(s, b)) || self.occupant(b).is_some() {
                continue;
            }
            for dd in NEIGHBOURS {
                let Some(p) = step(s, b, dd) else { continue };
                if self.occupant(p).is_none() && !seen[idx(s, p)] && libaw::rules::can_unload_from(t.kind, s.terrain_at(p.0, p.1))
                    && can_move_over(s, t, p) && self.island_same(t, (t.x, t.y), p) && capturers.iter().any(|c| can_move_over(s, c, p)) {
                    seen[idx(s, p)] = true;
                            out.push((p, 1.0));
                }
            }
        }
        out
    }

    /// Unload tiles for attacking (`appendUnloadTargetsForAttacking`).
    fn unload_targets_for_attacking(&self, t: &Unit, range_multiplier: i32) -> Vec<(Pos, f32)> {
        let s = self.s;
        let mut out: Vec<(Pos, f32)> = Vec::new();
        let mut seen = alloc::vec![false; s.width as usize * s.height as usize];
        let attackers: Vec<&Unit> = t.cargo.iter().map(|c| self.unit(*c)).filter(|c| has_weapons(c)).collect();
        if attackers.is_empty() {
            return out;
        }
        let avg = attackers.iter().map(|a| base_movement_points(a)).sum::<i32>() / attackers.len() as i32;
        let r = avg * range_multiplier + 1;
        for &e in &self.enemies {
            let eu = self.unit(e);
            let hitting: Vec<&&Unit> = attackers.iter().filter(|a| tables().base_damage(a.kind, eu.kind).is_some()).collect();
            if hitting.is_empty() {
                continue;
            }
            for dy in -r..=r {
                for dx in -r..=r {
                    let rr = dx.abs() + dy.abs();
                    if rr < 1 || rr > r {
                        continue;
                    }
                    for ud in NEIGHBOURS {
                        let Some(p) = step(s, (eu.x, eu.y), (dx + ud.0, dy + ud.1)) else { continue };
                        if self.occupant(p).is_none() && !seen[idx(s, p)] && libaw::rules::can_unload_from(t.kind, s.terrain_at(p.0, p.1))
                            && can_move_over(s, t, p) && self.island_same(t, (t.x, t.y), p)
                            && hitting.iter().any(|a| can_move_over(s, a, p) && self.island_same(a, p, (eu.x, eu.y))) {
                            seen[idx(s, p)] = true;
                            out.push((p, 1.0));
                        }
                    }
                }
            }
        }
        out
    }

    /// `TransporterSelector::prepareUnloadInformation`, with TheMasterCreed's unload
    /// selection: the first cargo that doesn't need fuel with a single free tile, or a
    /// capturer next to an enemy building; else the first cargo, nearest the enemy.
    fn unload(&self, t: &Unit, at: Pos) -> Option<Action> {
        let s = self.s;
        let mut cands: Vec<(UnitId, Vec<Pos>)> = Vec::new();
        for &c in &t.cargo {
            let cu = self.unit(c);
            let fields: Vec<Pos> = NEIGHBOURS.iter().filter_map(|&dd| step(s, at, dd))
                .filter(|&p| self.can(t.id, at, Then::Unload { cargo: c, to: p })).collect();
            cands.push((cu.id, fields));
        }
        for (c, fields) in &cands {
            let cu = self.unit(*c);
            if self.needs_refuel(cu) || fields.is_empty() {
                continue;
            }
            if fields.len() == 1 {
                return self.act(t.id, at, Then::Unload { cargo: *c, to: fields[0] });
            }
            if can_capture(cu.kind) {
                if let Some(&p) = fields.iter().find(|&&p| s.buildings.get(&p).and_then(|b| b.owner).is_some_and(|o| !s.allied(o, self.me))) {
                    return self.act(t.id, at, Then::Unload { cargo: *c, to: p });
                }
            }
        }
        let (c, fields) = cands.first()?;
        if self.needs_refuel(self.unit(*c)) || fields.is_empty() {
            return None;
        }
        let enemies = self.enemy_units_all();
        let best = fields.iter().min_by_key(|&&p| enemies.iter().map(|e| dist(p, (e.x, e.y))).min().unwrap_or(u32::MAX))?;
        self.act(t.id, at, Then::Unload { cargo: *c, to: *best })
    }

    /// `CoreAI::appendLoadingTargets(all = false)`: a tile near the first unit this transport
    /// could carry that has nothing to do (an unmoved unit without targets, or any unit that has
    /// moved), which both can reach. `capture_targets`: the second call, for capturers whose only
    /// buildings are far away (distance modifier tripled) or none.
    fn loading_targets(&self, t: &Unit, capture_targets: bool) -> Vec<(Pos, f32)> {
        let s = self.s;
        let tmp = movement_points(s, t);
        if tmp <= 0 {
            return Vec::new();
        }
        for o in self.own_units() {
            if o.id == t.id || !can_carry(t.kind, o.kind) || t.cargo.len() >= capacity(t.kind) {
                continue;
            }
            let mut modifier = 5.0;
            let found = if capture_targets && can_capture(o.kind) {
                match self.capture_target_distance(o) {
                    2 => true,
                    1 => { modifier *= 3.0; false }
                    _ => false,
                }
            } else if !o.moved {
                self.own.iter().find(|d| d.id == o.id).is_some_and(|d| self.has_targets(d))
            } else {
                false
            };
            if found {
                continue;
            }
            // The nearest tile, in rings around the unit, on both units' islands and free.
            let reach = (s.width.max(s.height)) as i32 * 2;
            for r in 1..=reach {
                for dy in -r..=r {
                    let dx_abs = r - dy.abs();
                    for dx in if dx_abs == 0 { alloc::vec![0] } else { alloc::vec![-dx_abs, dx_abs] } {
                        let Some(p) = step(s, (o.x, o.y), (dx, dy)) else { continue };
                        if self.island_same(o, (o.x, o.y), p) && self.island_same(t, (t.x, t.y), p)
                            && self.occupant(p).is_none_or(|x| x.id == t.id) {
                            return alloc::vec![(p, modifier)];
                        }
                    }
                }
            }
        }
        Vec::new()
    }

    /// `CoreAI::hasCaptureTarget(onlyTrueIslands = false)`: 2 close, 0 none.
    fn capture_target_distance(&self, u: &Unit) -> i32 {
        let s = self.s;
        let reach = (movement_points(s, u) as f32 * self.w.min_same_island_distance) as u32;
        for &b in &self.enemy_buildings {
            if dist(b, (u.x, u.y)) <= reach && self.island_same(u, (u.x, u.y), b) && is_capturable(building_kind(s, b)) {
                return 2;
            }
        }
        0
    }

    /// `NormalAi::moveTransporters`.
    fn move_transporters(&self) -> Option<Action> {
        let s = self.s;
        for d in &self.own {
            let u = self.unit(d.id);
            if u.moved || capacity(u.kind) == 0 {
                continue;
            }
            if !u.cargo.is_empty() {
                let mut targets = Vec::new();
                if u.cargo.iter().any(|c| can_capture(self.unit(*c).kind)) {
                    targets = self.unload_targets_for_capturing(u);
                } else if u.cargo.iter().any(|c| has_weapons(self.unit(*c))) {
                    targets = self.unload_targets_for_attacking(u, 1);
                }
                if targets.is_empty() {
                    targets = self.unload_targets_for_attacking(u, 3);
                }
                // moveToUnloadArea
                if let Some((field, finish)) = targeted_field(s, u, &targets, d.mp) {
                    if field == finish && d.pfs.cost(s, field).is_some_and(|c| c <= d.mp) {
                        if let Some(a) = self.unload(u, field) {
                            return Some(a);
                        }
                    }
                    if let Some(a) = self.move_unit(d, &targets, &targets, true) {
                        return Some(a);
                    }
                }
            } else {
                let mut targets = self.loading_targets(u, false);
                if targets.is_empty() {
                    targets = self.loading_targets(u, true);
                }
                if let Some(a) = self.move_unit(d, &targets, &[], false) {
                    return Some(a);
                }
            }
        }
        None
    }

    /// `CoreAI::moveAwayFromProduction`.
    fn move_away_from_production(&self) -> Option<Action> {
        let s = self.s;
        for u in self.own_units() {
            if u.moved {
                continue;
            }
            let on_production = s.buildings.get(&(u.x, u.y)).is_some_and(|b| b.owner.is_some_and(|o| s.allied(o, self.me))) && is_production(building_kind(s, (u.x, u.y)));
            if !on_production {
                continue;
            }
            let pfs = Pfs::explore(s, u, movement_points(s, u), Collision::Off);
            for p in pfs.nodes(s, INF) {
                if self.occupant(p).is_none() && pfs.cost(s, p).is_some_and(|c| c > 0) && !is_production(building_kind(s, p)) {
                    if let Some(a) = self.act(u.id, p, Then::Wait) {
                        return Some(a);
                    }
                    break;
                }
            }
        }
        None
    }

    /// `NormalAi::buildUnits` through the standard production system, or Counterpoint's planner
    /// in the Counterpoint profile. Either way `SimpleProductionSystem::buildUnit` answers for
    /// the production step: when the script builds nothing, `buildUnits` builds nothing (its own
    /// fallback scoring runs only for a production system that is disabled or uninitialized,
    /// which neither is).
    fn build_units(&self) -> Option<Action> {
        let enemies: Vec<&Unit> = self.enemies.iter().map(|&e| self.unit(e)).collect();
        let pruned = self.prune_enemies(enemies);
        let mut islands = self.islands.borrow_mut();
        let (at, kind) = match self.profile {
            Profile::Normal => Production::new(self.s, self.me, pruned, &mut islands).choose()?,
            Profile::Counterpoint => {
                let all = self.enemy_units_all();
                counterpoint::choose(self.s, self.me, &pruned, &all, &self.enemy_buildings, &mut islands)?
            }
        };
        Some(Action::Build { at, kind })
    }

    /// `CoreAI::useCOPower`.
    fn use_co_power(&self, mode: TurnMode) -> Option<Action> {
        let s = self.s;
        let p = s.player(self.me)?;
        let ready = libaw::co::powers_ready(s, self.me);
        let own: Vec<&Unit> = self.own_units().collect();
        let stars = libaw::co::power_base(&p.co).map(|(c, _)| c / 90_000).unwrap_or(1).max(1);
        let star = (p.cop_cost / stars).max(1);
        let input = PowerInput {
            can_power: ready.contains(&Power::Cop),
            can_super: ready.contains(&Power::Scop),
            power_surplus: (p.meter - p.cop_cost) as f64 / star as f64,
            unit_count: own.len() as i32,
            repair_units: own.iter().filter(|u| hp_rounded(u) < 10).count() as i32,
            indirect_units: own.iter().filter(|u| tables().unit(u.kind).range[1] > 1).count() as i32,
            direct_units: own.iter().filter(|u| tables().unit(u.kind).range[1] <= 1).count() as i32,
            enemy_units: self.enemies.len() as i32,
            funds: p.funds,
            turn_mode: mode,
        };
        let kind = match ai_use_power(p.co, &input) {
            PowerUse::Power => Power::Cop,
            PowerUse::Superpower => Power::Scop,
            PowerUse::Off => return None,
        };
        ready.contains(&kind).then_some(Action::Power { kind })
    }

    /// `NormalAi::performActionSteps`: the steps before the transport system is used.
    fn first_steps(&self) -> Option<Action> {
        self.capture_buildings()
            .or_else(|| self.join_capture_buildings())
            .or_else(|| self.move_support(false))
            .or_else(|| self.fire_with_units(1, 2, INF))
            .or_else(|| self.fire_with_units(1, 1, 1))
            .or_else(|| self.repair_units())
            .or_else(|| self.refill_units())
            .or_else(|| self.move_units(1, 1, false))
            .or_else(|| self.move_units(2, INF, false))
    }

    /// The next action (`NormalAi::process`).
    pub fn choose(mut self) -> Action {
        if let Some(a) = self.use_co_power(TurnMode::StartOfDay) {
            return a;
        }
        if let Some(a) = self.guard_seats() {
            return a;
        }
        if let Some(a) = self.first_steps().or_else(|| self.load_units()).or_else(|| self.move_transporters()) {
            return a;
        }
        self.used_transport = true;
        self.prepare_enemy_data();
        if let Some(a) = self.first_steps()
            .or_else(|| self.load_units())
            .or_else(|| self.move_support(true))
            .or_else(|| self.move_units(1, INF, true))
            .or_else(|| self.move_away_from_production())
            .or_else(|| self.build_units())
        {
            return a;
        }
        if let Some(a) = self.use_co_power(TurnMode::EndOfDay) {
            return a;
        }
        Action::EndTurn
    }
}
