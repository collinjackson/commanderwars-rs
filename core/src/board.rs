//! The board queries Commander Wars' AI makes, answered from libaw's state: path finding
//! (`UnitPathFindingSystem`, `TargetedUnitPathFindingSystem`), islands (`IslandMap`), and the
//! damage estimates of `CoreAI` (`calcUnitDamage`, `calcVirtuelUnitDamage`, `calcFundsDamage`,
//! `getBaseDamage`). Every rule comes from libaw; this module only carries upstream's search
//! and bookkeeping (Robosturm, LGPL-3.0, at 3205ace).

use alloc::vec::Vec;
use libaw::actions::attack_targets;
use libaw::co;
use libaw::data::{tables, BuildingKind, MoveType, UnitType};
use libaw::rules::{self, base_damage_now, dist, is_indirect, step_cost};
use libaw::actions::Pos;
use libaw::{Hp, PlayerId, State, Unit};

pub const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

pub fn idx(s: &State, p: Pos) -> usize {
    p.1 as usize * s.width as usize + p.0 as usize
}

pub fn pos_of(s: &State, i: usize) -> Pos {
    ((i % s.width as usize) as u16, (i / s.width as usize) as u16)
}

pub fn step(s: &State, p: Pos, d: (i32, i32)) -> Option<Pos> {
    let (x, y) = (p.0 as i32 + d.0, p.1 as i32 + d.1);
    s.in_bounds(x, y).then_some((x as u16, y as u16))
}

/// Units on the map (not carried).
pub fn on_map(s: &State) -> impl Iterator<Item = &Unit> {
    s.units.values().filter(|u| u.carried_by.is_none())
}

/// Upstream's `Unit::getHp`: 0..10 with tenths.
pub fn hp(u: &Unit) -> f32 {
    u.hp.hi as f32 / 10.0
}

/// `Unit::getHpRounded`.
pub fn hp_rounded(u: &Unit) -> i32 {
    u.hp.display_hi() as i32
}

/// `Unit::getUnitCosts`: what the owner pays for one.
pub fn unit_costs(s: &State, u: &Unit) -> f32 {
    libaw::sim::owner_price(s, u.owner, u.kind) as f32
}

/// `Unit::getCoUnitValue`: costs times the HP fraction.
pub fn co_unit_value(s: &State, u: &Unit) -> f32 {
    (unit_costs(s, u) * hp(u) / 10.0).trunc()
}

/// `Unit::getMovementpoints`: this turn's movement, capped by fuel.
pub fn movement_points(s: &State, u: &Unit) -> i32 {
    (rules::movement_range(s, u) as i32).min(u.fuel.max(0))
}

/// `Unit::getBaseMovementPoints`.
pub fn base_movement_points(u: &Unit) -> i32 {
    tables().unit(u.kind).r#move as i32
}

/// `Unit::getMinRange` / `getMaxRange`, with the owner's CO range bonus on indirects.
pub fn fire_range(s: &State, u: &Unit) -> (i32, i32) {
    let info = tables().unit(u.kind);
    if info.range[1] == 0 {
        return (0, 0);
    }
    let mut maxr = info.range[1] as i32;
    if is_indirect(u.kind) {
        let p = s.player(u.owner);
        let pw = p.map(|p| p.power).unwrap_or_default();
        let c = p.map(|p| p.co).unwrap_or(libaw::data::Co::NoCO);
        maxr = (maxr + co::range_bonus(&c, &pw, u.kind)).max(2);
    }
    (info.range[0] as i32, maxr)
}

pub fn has_weapons(u: &Unit) -> bool {
    tables().unit(u.kind).range[1] > 0
}

pub fn can_move_and_fire(u: &Unit) -> bool {
    has_weapons(u) && !is_indirect(u.kind)
}

/// `Unit::isAttackable(defender, ignoreOutOfVisionRange = true)`.
pub fn is_attackable(att: &Unit, def: &Unit) -> bool {
    if def.dived && !rules::can_hit_hidden(att.kind, def.kind) {
        return false;
    }
    base_damage_now(att, def.kind).is_some()
}

/// `Unit::canMoveOver`: can it stand on this terrain at all.
pub fn can_move_over(s: &State, u: &Unit, p: Pos) -> bool {
    step_cost(s, u, s.terrain_at(p.0, p.1)).is_some()
}

pub fn building_kind(s: &State, p: Pos) -> Option<BuildingKind> {
    s.buildings.get(&p).and_then(|b| tables().tile(b.terrain).building)
}

/// `Building::isProductionBuilding`.
pub fn is_production(kind: Option<BuildingKind>) -> bool {
    matches!(kind, Some(BuildingKind::Base | BuildingKind::Airport | BuildingKind::Port | BuildingKind::Megabase))
}

/// `Building::isCaptureOrMissileBuilding` without silos (this port fires no silos).
pub fn is_capturable(kind: Option<BuildingKind>) -> bool {
    !matches!(kind, None | Some(BuildingKind::PipeSeam) | Some(BuildingKind::Missile))
}

/// AWBW's Lab rule, which Commander Wars doesn't have (this port's own addition, not upstream's):
/// with no HQ, a player who loses their last Lab loses the game. The Lab that decides it for
/// `pid`, if there is one: never on a map where they have an HQ, nor while they own two Labs.
pub fn last_lab(s: &State, pid: PlayerId) -> Option<Pos> {
    let mut lab = None;
    for (&p, b) in s.buildings.iter().filter(|(_, b)| b.owner == Some(pid)) {
        match tables().tile(b.terrain).building {
            Some(BuildingKind::HQ) => return None,
            Some(BuildingKind::Lab) if lab.is_some() => return None,
            Some(BuildingKind::Lab) => lab = Some(p),
            _ => {}
        }
    }
    lab
}

/// The buildings whose capture beats `pid`: every HQ they own, or with none, their last Lab.
pub fn deciding_buildings(s: &State, pid: PlayerId) -> Vec<Pos> {
    let hqs: Vec<Pos> = s.buildings.iter()
        .filter(|(_, b)| b.owner == Some(pid) && tables().tile(b.terrain).building == Some(BuildingKind::HQ))
        .map(|(&p, _)| p)
        .collect();
    if hqs.is_empty() { last_lab(s, pid).into_iter().collect() } else { hqs }
}

pub fn can_capture(kind: UnitType) -> bool {
    rules::is_foot(kind)
}

pub fn is_transporter(kind: UnitType) -> bool {
    rules::capacity(kind) > 0
}

/// `CoreAI::needsRefuel`.
pub fn needs_refuel(u: &Unit, fuel_resupply: f32, ammo_resupply: f32) -> bool {
    let info = tables().unit(u.kind);
    if info.fuel > 0 && (u.fuel as f32) <= fuel_resupply * info.fuel as f32 {
        return true;
    }
    info.ammo > 0 && (u.ammo as f32) <= ammo_resupply * info.ammo as f32
}

/// Who blocks a path: `UnitPathFindingSystem::CollisionIgnore`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Collision {
    /// Every enemy unit blocks.
    Off,
    /// Only enemy units that have not moved block (`OnlyNotMovedEnemies`).
    OnlyNotMovedEnemies,
}

fn blocks(s: &State, u: &Unit, p: Pos, collision: Collision) -> bool {
    match s.unit_at(p.0, p.1) {
        Some(o) if !s.allied(o.owner, u.owner) => match collision {
            Collision::Off => true,
            Collision::OnlyNotMovedEnemies => !o.moved,
        },
        _ => false,
    }
}

/// A unit's explored paths (`UnitPathFindingSystem` after `explore`): the cheapest cost to
/// each tile within `budget`, moving through allies and stopping at enemies.
#[derive(Clone)]
pub struct Pfs {
    pub start: Pos,
    cost: Vec<i32>,
    prev: Vec<u32>,
    order: Vec<u32>,
}

impl Pfs {
    pub fn empty(s: &State, start: Pos) -> Pfs {
        Pfs { start, cost: alloc::vec![-1; s.terrain.len()], prev: alloc::vec![u32::MAX; s.terrain.len()], order: Vec::new() }
    }

    pub fn explore(s: &State, u: &Unit, budget: i32, collision: Collision) -> Pfs {
        Self::explore_with(s, u, budget, |s, _, to| {
            if blocks(s, u, to, collision) {
                return None;
            }
            step_cost(s, u, s.terrain_at(to.0, to.1)).map(|c| c as i32)
        })
    }

    /// Dijkstra with a custom step cost (None: impassable).
    pub fn explore_with(s: &State, u: &Unit, budget: i32, mut cost_of: impl FnMut(&State, i32, Pos) -> Option<i32>) -> Pfs {
        let start = (u.x, u.y);
        let mut pfs = Pfs::empty(s, start);
        if budget < 0 {
            return pfs;
        }
        let si = idx(s, start);
        pfs.cost[si] = 0;
        let mut heap = alloc::collections::BinaryHeap::new();
        heap.push(core::cmp::Reverse((0i32, si as u32)));
        let mut done = alloc::vec![false; s.terrain.len()];
        while let Some(core::cmp::Reverse((c, i))) = heap.pop() {
            let i = i as usize;
            if done[i] {
                continue;
            }
            done[i] = true;
            pfs.order.push(i as u32);
            let p = pos_of(s, i);
            for d in NEIGHBOURS {
                let Some(n) = step(s, p, d) else { continue };
                let Some(sc) = cost_of(s, c, n) else { continue };
                let nc = c + sc;
                if nc > budget {
                    continue;
                }
                let ni = idx(s, n);
                if pfs.cost[ni] < 0 || nc < pfs.cost[ni] {
                    pfs.cost[ni] = nc;
                    pfs.prev[ni] = i as u32;
                    heap.push(core::cmp::Reverse((nc, ni as u32)));
                }
            }
        }
        pfs
    }

    /// `getTargetCosts`: None if not reached.
    pub fn cost(&self, s: &State, p: Pos) -> Option<i32> {
        let c = self.cost[idx(s, p)];
        (c >= 0).then_some(c)
    }

    pub fn has(&self, s: &State, p: Pos) -> bool {
        self.cost(s, p).is_some()
    }

    /// `getAllNodePointsFast(maxRange)`: reached tiles costing less than `max`, cheapest first.
    pub fn nodes(&self, s: &State, max: i32) -> Vec<Pos> {
        self.order.iter().map(|&i| i as usize).filter(|&i| self.cost[i] < max).map(|i| pos_of(s, i)).collect()
    }

    /// The path from the start to `to` (start first), empty if not reached.
    pub fn path(&self, s: &State, to: Pos) -> Vec<Pos> {
        if !self.has(s, to) {
            return Vec::new();
        }
        let mut out = alloc::vec![to];
        let mut i = idx(s, to);
        while self.prev[i] != u32::MAX {
            i = self.prev[i] as usize;
            out.push(pos_of(s, i));
        }
        out.reverse();
        out
    }
}

/// Real movement cost of a path (start first), ignoring units.
pub fn path_cost(s: &State, u: &Unit, path: &[Pos]) -> i32 {
    path.iter().skip(1).map(|p| step_cost(s, u, s.terrain_at(p.0, p.1)).unwrap_or(99) as i32).sum()
}

/// `UnitPathFindingSystem::getClosestReachableMovePath(target, movepoints)`: the tile this
/// turn's moves reach that is nearest `target` in a ring search from it, and the path there.
pub fn closest_reachable_path(s: &State, u: &Unit, turn: &Pfs, target: Pos, movepoints: i32) -> Vec<Pos> {
    let mut seen = alloc::vec![false; s.terrain.len()];
    let mut queue = alloc::collections::VecDeque::new();
    queue.push_back(target);
    seen[idx(s, target)] = true;
    while let Some(p) = queue.pop_front() {
        let free = s.unit_at(p.0, p.1).is_none_or(|o| o.id == u.id);
        if free && turn.cost(s, p).is_some_and(|c| c <= movepoints) {
            return turn.path(s, p);
        }
        for d in NEIGHBOURS {
            if let Some(n) = step(s, p, d) {
                let ni = idx(s, n);
                if !seen[ni] {
                    seen[ni] = true;
                    queue.push_back(n);
                }
            }
        }
    }
    Vec::new()
}

/// `TargetedUnitPathFindingSystem`: the cheapest way to one of `targets` (x, y, distance
/// multiplier z), within twice the unit's fuel; tiles holding a unit cost 3 more once past this
/// turn's movement. Returns the turn's end tile toward it (`getReachableTargetField`) and the
/// chosen target.
pub fn targeted_field(s: &State, u: &Unit, targets: &[(Pos, f32)], movepoints: i32) -> Option<(Pos, Pos)> {
    if targets.is_empty() {
        return None;
    }
    let start = (u.x, u.y);
    let mut ts: Vec<(Pos, f32)> = targets.iter().map(|&(p, z)| (p, if z <= 0.0 { 1.0 } else { z })).collect();
    ts.sort_by(|a, b| {
        let da = dist(start, a.0) as f32 * a.1;
        let db = dist(start, b.0) as f32 * b.1;
        da.partial_cmp(&db).unwrap_or(core::cmp::Ordering::Equal)
    });
    ts.truncate(20);
    let unit_mp = movement_points(s, u);
    let pfs = Pfs::explore_with(s, u, u.fuel.max(0) * 2, |s, cur, to| {
        if blocks(s, u, to, Collision::Off) {
            return None;
        }
        let mut c = step_cost(s, u, s.terrain_at(to.0, to.1))? as i32;
        if cur > unit_mp && s.unit_at(to.0, to.1).is_some() {
            c += 3;
        }
        Some(c)
    });
    let mut best: Option<(f32, Pos)> = None;
    for &i in &pfs.order {
        let p = pos_of(s, i as usize);
        if let Some(&(_, z)) = ts.iter().find(|(t, _)| *t == p) {
            let c = pfs.cost[i as usize] as f32 * z;
            if best.is_none_or(|(b, _)| c < b) {
                best = Some((c, p));
            }
        }
    }
    let (_, finish) = best?;
    let path = pfs.path(s, finish);
    // Walk back from the finish until the real cost is within this turn's movement.
    let mut end = path.len();
    while end > 1 && path_cost(s, u, &path[..end]) > movepoints {
        end -= 1;
    }
    Some((path[end - 1], finish))
}

/// `IslandMap`: connected regions a movement type can cross, ignoring units.
pub struct Islands {
    pub mt: MoveType,
    pub id: Vec<i32>,
    pub size: Vec<i32>,
}

impl Islands {
    pub fn new(s: &State, mt: MoveType) -> Islands {
        let n = s.terrain.len();
        let mut id = alloc::vec![-1i32; n];
        let mut size = Vec::new();
        for start in 0..n {
            if id[start] >= 0 || rules::move_cost(s.terrain[start], mt).is_none() {
                continue;
            }
            let island = size.len() as i32;
            let mut count = 0;
            let mut stack = alloc::vec![start];
            id[start] = island;
            while let Some(i) = stack.pop() {
                count += 1;
                for d in NEIGHBOURS {
                    if let Some(np) = step(s, pos_of(s, i), d) {
                        let ni = idx(s, np);
                        if id[ni] < 0 && rules::move_cost(s.terrain[ni], mt).is_some() {
                            id[ni] = island;
                            stack.push(ni);
                        }
                    }
                }
            }
            size.push(count);
        }
        Islands { mt, id, size }
    }

    pub fn get(&self, s: &State, p: Pos) -> i32 {
        self.id[idx(s, p)]
    }

    pub fn same(&self, s: &State, a: Pos, b: Pos) -> bool {
        let i = self.get(s, a);
        i >= 0 && i == self.get(s, b)
    }

    pub fn size_at(&self, s: &State, p: Pos) -> i32 {
        let i = self.get(s, p);
        if i < 0 { 0 } else { self.size[i as usize] }
    }
}

/// Islands for every movement type, built on demand.
pub struct IslandMaps {
    maps: Vec<Islands>,
}

impl IslandMaps {
    pub fn new() -> IslandMaps {
        IslandMaps { maps: Vec::new() }
    }

    pub fn of(&mut self, s: &State, mt: MoveType) -> &Islands {
        if let Some(i) = self.maps.iter().position(|m| m.mt == mt) {
            return &self.maps[i];
        }
        self.maps.push(Islands::new(s, mt));
        self.maps.last().unwrap()
    }

    /// The islands for `mt` if they were built (`of`), without building them.
    pub fn get(&self, mt: MoveType) -> Option<&Islands> {
        self.maps.iter().find(|m| m.mt == mt)
    }
}

impl Default for IslandMaps {
    fn default() -> Self {
        Self::new()
    }
}

/// A copy of `u` standing at `p` with `hp10` internal HP (0..100).
pub fn virtual_unit(u: &Unit, p: Pos, hp100: i32) -> Unit {
    let mut v = u.clone();
    v.x = p.0;
    v.y = p.1;
    v.hp = Hp::exact(hp100.clamp(0, 100) as u8);
    v
}

/// Damage (internal HP points, 0..100) with average luck: the mean of the lowest and highest roll.
pub fn average_damage(s: &State, att: &Unit, def: &Unit, counter: bool) -> f32 {
    let p = s.player(att.owner);
    let (lo, hi) = co::luck(p.map(|p| p.co).unwrap_or(libaw::data::Co::NoCO), p.map(|p| p.power).unwrap_or_default());
    let a = libaw::sim::damage(s, att, def, lo, counter) as f32;
    let b = libaw::sim::damage(s, att, def, hi, counter) as f32;
    (a + b) / 2.0
}

/// `ACTION_FIRE.calcBattleDamage` with average luck: (attacker's damage, the counter's damage
/// or -1 when there is none), in internal HP points. Both units as given (position, HP).
pub fn battle_damage(s: &State, att: &Unit, def: &Unit) -> (f32, f32) {
    if base_damage_now(att, def.kind).is_none() || (def.dived && !rules::can_hit_hidden(att.kind, def.kind)) {
        return (-1.0, -1.0);
    }
    let x = average_damage(s, att, def, false);
    let left = def.hp.hi as f32 - x;
    let d = dist((att.x, att.y), (def.x, def.y));
    if left <= 0.0 || d != 1 || is_indirect(def.kind) || !is_attackable(def, att) {
        return (x, -1.0);
    }
    let def_after = virtual_unit(def, (def.x, def.y), left.floor() as i32);
    (x, average_damage(s, &def_after, att, true))
}

/// `CoreAI::calcFundsDamage`: (funds damage, attacker's HP damage, HP difference).
pub fn funds_damage(own_unit_value: f32, x: f32, w: f32, atk_hp: f32, atk_cost: f32, def_hp: f32, def_cost: f32) -> (f32, f32, f32) {
    let atk_damage = (x / 10.0).min(def_hp);
    let mut hp_damage = atk_damage;
    let mut funds = def_cost * atk_damage / 10.0;
    if w >= 0.0 {
        hp_damage -= w / 10.0;
        let counter = (w / 10.0).min(atk_hp);
        funds -= atk_cost * counter / 10.0 * own_unit_value;
    }
    (funds, atk_damage, hp_damage)
}

/// Fast base damage (`CoreAI::calcUnitDamageFast`), with TheMasterCreed's fix: the counter
/// slot is the defender's base damage against the attacker, not the attacker's again.
pub fn fast_damage(att: &Unit, def: &Unit) -> (f32, f32) {
    let x = base_damage_now(att, def.kind).map_or(-1.0, |d| d as f32);
    let w = base_damage_now(def, att.kind).map_or(-1.0, |d| d as f32);
    (x, w)
}

/// Enemy units `u` could attack standing at `from`.
pub fn targets_from(s: &State, u: &Unit, from: Pos) -> Vec<Pos> {
    let mut v = u.clone();
    v.x = from.0;
    v.y = from.1;
    attack_targets(s, &v, from, false)
}

/// Terrain defense stars for `u` at `p`.
pub fn defense_at(s: &State, u: &Unit, p: Pos) -> i32 {
    rules::terrain_stars(s.terrain_at(p.0, p.1), u.kind) as i32
}

/// Does the building at `p` repair `u`.
pub fn repairs(s: &State, u: &Unit, p: Pos) -> bool {
    s.buildings.get(&p).is_some_and(|b| b.owner.is_some_and(|o| s.allied(o, u.owner)) && rules::services(b.terrain, u.kind))
}

/// A small deterministic generator standing in for upstream's seeded `GlobalUtils::randInt`.
pub struct Rng(u64);

impl Rng {
    pub fn from_state(s: &State) -> Rng {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        mix(s.day as u64);
        mix(s.current as u64);
        for u in s.units.values() {
            mix(((u.x as u64) << 32) | ((u.y as u64) << 16) | u.kind as u64);
        }
        for p in &s.players {
            mix(p.funds as u64);
        }
        Rng(h | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in low..=high.
    pub fn int(&mut self, low: i32, high: i32) -> i32 {
        if high <= low {
            return low;
        }
        low + (self.next() % (high - low + 1) as u64) as i32
    }
}
