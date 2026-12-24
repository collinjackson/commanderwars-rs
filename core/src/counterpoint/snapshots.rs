//! Unit snapshots: the probe sets (armored and air units), typical armored damage, the damage
//! profiles (weapon channels), `_snapshotUnit` and `_snapshotCollection`, and the phantom
//! threats (what the enemy could build next turn).
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 2950-3480
//! and 4528-4766.
//!
//! Upstream reads a unit's facts off a Commander Wars dummy unit (`system.getDummyUnit(id)`) and
//! its weapons' scripts. Here every fact comes from libaw's unit table for the AWBW unit type:
//! base movement, base range ([`base_range`]), capture (Infantry and Mech), cargo
//! (`libaw::rules::can_carry`, `capacity`), movement type, base cost, and the base damage chart
//! ([`counterpoint_base_damage`]). A dummy unit always exists for an AWBW unit type, so upstream's
//! null checks on dummies have no counterpart.

use super::combat::{has_attack_capability, is_aa_specialist, is_tank_class, unit_type_has_attack_action};
use super::tunables::Tunables;
use super::types::*;
use super::{finite_number, whole_count};
use super::plans::{calc_income, construction_list};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::{tables, MoveType, UnitType};
use libaw::{PlayerId, State, Unit};

/// Commander Wars' `GameEnums::UnitType` for an AWBW unit: what `Unit::getUnitType()` answers.
/// Upstream tells foot soldiers (`UnitType_Infantry`) from other ground units (`UnitType_Ground`)
/// in a few places (`_isArmoredProbeUnit`, `_hasGroundVehicle`, `CoreAI::shareIslandWithEnemy`).
/// AWBW has no hovercraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CwUnitType {
    Infantry,
    Ground,
    Air,
    Naval,
}

/// `Unit::getUnitType()` for an AWBW unit type: Infantry and Mech are infantry; the rest follow
/// [`Domain::of`].
pub fn cw_unit_type(kind: UnitType) -> CwUnitType {
    if libaw::rules::is_foot(kind) {
        return CwUnitType::Infantry;
    }
    match Domain::of(kind) {
        Domain::Air => CwUnitType::Air,
        Domain::Naval => CwUnitType::Naval,
        _ => CwUnitType::Ground,
    }
}

/// `Unit::getBaseCosts()`: the unit table's cost, no CO modifier.
pub fn base_costs(kind: UnitType) -> f64 {
    tables().unit(kind).cost as f64
}

/// `Unit::getBaseMovementPoints()`.
pub fn base_movement(kind: UnitType) -> f64 {
    tables().unit(kind).r#move as f64
}

/// `Unit::getMovementType()`.
pub fn movement_type(kind: UnitType) -> MoveType {
    tables().unit(kind).move_type
}

/// `Unit::canCapture()`.
pub fn can_capture(kind: UnitType) -> bool {
    libaw::rules::is_foot(kind)
}

/// `Unit::isTransporter()`: it has cargo slots.
pub fn is_transporter(kind: UnitType) -> bool {
    libaw::rules::capacity(kind) > 0
}

/// `Unit::getLoadingPlace()`.
pub fn loading_place(kind: UnitType) -> f64 {
    libaw::rules::capacity(kind) as f64
}

/// `_stringList(unit.getTransportUnits())`: the unit types it can load, in libaw's unit order.
pub fn transport_units(kind: UnitType) -> Vec<UnitType> {
    UnitType::ALL.iter().copied().filter(|&l| libaw::rules::can_carry(kind, l)).collect()
}

/// Whether the AWBW unit has a weapon (libaw range above 0): upstream's `getWeapon1ID()` or
/// `getWeapon2ID()` being set, `_weaponDataHasWeapon`.
pub fn has_weapon(kind: UnitType) -> bool {
    tables().unit(kind).range[1] > 0
}

/// `_appendUniqueId` over a sorted id list: keeps `ids` sorted and unique (upstream appends and
/// then sorts the strings; libaw's unit order is the order of upstream's id strings here, and
/// only membership is ever read).
fn sorted_unique(mut ids: Vec<UnitType>) -> Vec<UnitType> {
    ids.sort();
    ids.dedup();
    ids
}

/// `_unitIdsFromCollection(units)`: the distinct unit types, sorted.
pub fn unit_ids_from_collection(units: &[&Unit]) -> Vec<UnitType> {
    sorted_unique(units.iter().map(|u| u.kind).collect())
}

/// `_isArmoredProbeUnit(unit, strategicValue)`: a ground vehicle (not infantry) that cannot
/// capture or carry, fights at range 1, and is worth at least `TANK_MIN_BASE_COST`.
pub fn is_armored_probe_unit(t: &Tunables, kind: UnitType, strategic_value: f64) -> bool {
    cw_unit_type(kind) != CwUnitType::Infantry
        && Domain::of(kind) == Domain::Ground
        && !can_capture(kind)
        && !is_transporter(kind)
        && base_range(kind).0 <= 1.0
        && strategic_value >= t.tank_min_base_cost
}

/// `_probeIds(system, candidateIds, units, enemyUnits, accepted)`: the accepted unit types among
/// own units, enemy units and `candidate_ids`, sorted. Every test upstream makes reads only the
/// unit type (live units are judged by base cost too), so it is a filter over types.
pub fn probe_ids(candidate_ids: &[UnitType], units: &[&Unit], enemy_units: &[&Unit], accepted: impl Fn(UnitType) -> bool) -> Vec<UnitType> {
    let ids = units.iter().chain(enemy_units.iter()).map(|u| u.kind).chain(candidate_ids.iter().copied()).filter(|&k| accepted(k)).collect();
    sorted_unique(ids)
}

/// `_armoredProbeIds`.
pub fn armored_probe_ids(t: &Tunables, candidate_ids: &[UnitType], units: &[&Unit], enemy_units: &[&Unit]) -> Vec<UnitType> {
    probe_ids(candidate_ids, units, enemy_units, |k| is_armored_probe_unit(t, k, base_costs(k).max(1.0)))
}

/// `_airProbeIds`.
pub fn air_probe_ids(candidate_ids: &[UnitType], units: &[&Unit], enemy_units: &[&Unit]) -> Vec<UnitType> {
    probe_ids(candidate_ids, units, enemy_units, |k| Domain::of(k) == Domain::Air)
}

/// `_maxDamageAgainstIds(system, attackerId, defenderIds)`: the best base damage, at least 0.
pub fn max_damage_against_ids(attacker: UnitType, defender_ids: &[UnitType]) -> f64 {
    defender_ids.iter().fold(0.0f64, |m, &d| m.max(finite_number(counterpoint_base_damage(attacker, d), 0.0)))
}

/// `_typicalArmoredDamage(system, attackerId, armoredIds)`: the lower median of the attacker's
/// base damage against the armored probes other than itself, at least 0. Readings keep the
/// chart's -1 for "cannot hit", as upstream's do.
pub fn typical_armored_damage(attacker: UnitType, armored_ids: &[UnitType]) -> f64 {
    let mut readings: Vec<f64> = armored_ids.iter().filter(|&&a| a != attacker).map(|&a| finite_number(counterpoint_base_damage(attacker, a), 0.0)).collect();
    if readings.is_empty() {
        return 0.0;
    }
    readings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal));
    readings[(readings.len() - 1) / 2].max(0.0)
}

/// `_transportCanCarryTank(system, transportIds, armoredIds, airIds)`: whether any of the cargo
/// types is tank class, judged on the bare cargo object upstream builds.
pub fn transport_can_carry_tank(t: &Tunables, transport_ids: &[UnitType], armored_ids: &[UnitType], air_ids: &[UnitType]) -> bool {
    transport_ids.iter().any(|&id| {
        let (min_range, _) = base_range(id);
        let mut cargo = UnitSnapshot::bare(id);
        cargo.domain = Domain::of(id);
        cargo.strategic_value = base_costs(id).max(1.0);
        cargo.movement = base_movement(id);
        cargo.min_range = min_range;
        // Upstream's cargo object has no maxRange; `_readNumber(unit, "maxRange", 1)` reads 1.
        cargo.max_range = 1.0;
        cargo.can_capture = can_capture(id);
        cargo.is_transporter = is_transporter(id);
        cargo.armored_damage = Some(typical_armored_damage(id, armored_ids));
        cargo.max_damage_vs_air = Some(max_damage_against_ids(id, air_ids));
        is_tank_class(t, &cargo)
    })
}

/// `_weaponTypeChannels(weaponType, minRange, maxRange, hasExplicitDirect)` for an AWBW unit:
/// one weapon channel, direct for a range-1 unit and indirect otherwise (Commander Wars'
/// `WeaponType_Direct` / `WeaponType_Indirect`; no AWBW unit has a `WeaponType_Both` weapon).
/// (direct, indirect).
pub fn weapon_type_channels(kind: UnitType) -> (bool, bool) {
    let direct = base_range(kind).0 <= 1.0;
    (direct, !direct)
}

/// `_legacyDamageProfile(minRange, damageById)`: every reading on the indirect table for a unit
/// with minimum range above 1, else on the direct table.
pub fn legacy_damage_profile(min_range: f64, damage_by_id: UnitTable) -> DamageProfile {
    let legacy_indirect = min_range > 1.0;
    let mut maps = DamageMaps { all: damage_by_id, ..DamageMaps::default() };
    if legacy_indirect {
        maps.indirect = damage_by_id;
    } else {
        maps.direct = damage_by_id;
    }
    DamageProfile { maps, has_direct_channel: !legacy_indirect, has_indirect_channel: legacy_indirect }
}

/// `_damageProfile(system, attackerId, defenderIds, weaponData, damageCache)`: the attacker's base
/// damage against each defender id, overall and per channel.
///
/// An unarmed unit (no weapon id) takes `_legacyDamageProfile`. An armed one takes the weapon
/// path: each defender's damage on the weapon's channel is the weapon's base damage, which for an
/// AWBW unit is the chart value (libaw's chart holds the weapon AWBW uses for the pair), and
/// `damageById` is the better channel. Upstream's damage cache only saves engine calls; the
/// values are the same without it.
pub fn damage_profile(attacker: UnitType, defender_ids: &[UnitType]) -> DamageProfile {
    let mut damage_by_id = ZERO_TABLE;
    for &d in defender_ids {
        damage_by_id[d as usize] = finite_number(counterpoint_base_damage(attacker, d), 0.0).max(0.0);
    }
    let (min_range, _) = base_range(attacker);
    if !has_weapon(attacker) {
        return legacy_damage_profile(min_range, damage_by_id);
    }
    let (direct, indirect) = weapon_type_channels(attacker);
    let mut maps = DamageMaps::default();
    for &d in defender_ids {
        let damage = finite_number(counterpoint_base_damage(attacker, d), 0.0).max(0.0);
        if direct {
            maps.direct[d as usize] = damage;
        }
        if indirect {
            maps.indirect[d as usize] = damage;
        }
    }
    for &d in defender_ids {
        maps.all[d as usize] = maps.direct[d as usize].max(maps.indirect[d as usize]);
    }
    // Ids not asked about keep `damageById`'s 0.
    DamageProfile { maps, has_direct_channel: direct, has_indirect_channel: indirect }
}

/// `_snapshotUnit(system, unit, id, strategicValue, damageTargets, armoredIds, airIds,
/// damageCache)`: what scoring knows about a unit type, without HP or owner (see
/// [`snapshot_collection`]).
pub fn snapshot_unit(t: &Tunables, kind: UnitType, strategic_value: f64, damage_targets: &[UnitType], armored_ids: &[UnitType], air_ids: &[UnitType]) -> UnitSnapshot {
    let transporter = is_transporter(kind);
    let transport_ids = if transporter { transport_units(kind) } else { Vec::new() };
    let (min_range, max_range) = base_range(kind);
    let profile = damage_profile(kind, damage_targets);
    let mut snapshot = UnitSnapshot::bare(kind);
    snapshot.strategic_value = strategic_value.max(1.0);
    snapshot.domain = Domain::of(kind);
    snapshot.movement = base_movement(kind);
    snapshot.min_range = min_range;
    snapshot.max_range = max_range;
    snapshot.can_capture = can_capture(kind);
    snapshot.is_transporter = transporter;
    snapshot.loading_place = if transporter { loading_place(kind) } else { 0.0 };
    snapshot.armored_damage = Some(typical_armored_damage(kind, armored_ids));
    snapshot.max_damage_vs_air = Some(max_damage_against_ids(kind, air_ids));
    // `_weaponDataHasWeapon(weaponData) || _hasAttackCapability(damageProfile)`; the profile
    // object has no `hasAttackWeapon` key, so the capability test reads its damage table.
    let profile_view = DamageOnly(&profile.maps);
    snapshot.has_attack_weapon = Some(has_weapon(kind) || has_attack_capability(&profile_view));
    snapshot.profile = Some(profile);
    snapshot.has_attack_action = Some(unit_type_has_attack_action(kind));
    snapshot.is_aa_specialist = Some(is_aa_specialist(t, &snapshot));
    snapshot.can_transport_tank = transporter && transport_can_carry_tank(t, &transport_ids, armored_ids, air_ids);
    snapshot.cargo_ids = transport_ids;
    snapshot
}

/// The bare profile object `_hasAttackCapability` is handed inside `_snapshotUnit`.
struct DamageOnly<'a>(&'a DamageMaps);

impl UnitView for DamageOnly<'_> {
    fn id(&self) -> UnitType {
        UnitType::Infantry
    }
    fn unit_key(&self) -> UnitKey {
        UnitKey { owner: None, kind: UnitType::Infantry, value: None }
    }
    fn domain(&self) -> Domain {
        Domain::Unknown
    }
    fn raw_strategic_value(&self) -> f64 {
        0.0
    }
    fn movement(&self) -> f64 {
        0.0
    }
    fn min_range(&self) -> f64 {
        1.0
    }
    fn max_range(&self) -> f64 {
        1.0
    }
    fn can_capture(&self) -> bool {
        false
    }
    fn is_transporter(&self) -> bool {
        false
    }
    fn can_transport_tank(&self) -> bool {
        false
    }
    fn armored_damage(&self) -> Option<f64> {
        None
    }
    fn max_damage_vs_air(&self) -> Option<f64> {
        None
    }
    fn aa_specialist_flag(&self) -> Option<bool> {
        None
    }
    fn direct_channel_flag(&self) -> Option<bool> {
        None
    }
    fn indirect_channel_flag(&self) -> Option<bool> {
        None
    }
    fn attack_weapon_flag(&self) -> Option<bool> {
        None
    }
    fn attack_action_flag(&self) -> Option<bool> {
        None
    }
    fn damage_maps(&self) -> Option<&DamageMaps> {
        Some(self.0)
    }
}

/// `_enemyStrategicValue(unit)`: what the unit's owner pays for one (`Unit::getUnitCosts`, the
/// CO's price), at least 1.
pub fn enemy_strategic_value(s: &State, unit: &Unit) -> f64 {
    let base_value = base_costs(unit.kind).max(1.0);
    match s.player(unit.owner) {
        None => base_value,
        Some(_) => (libaw::sim::owner_price(s, unit.owner, unit.kind) as f64).max(1.0),
    }
}

/// `Unit::getHp()`: 0..10 with tenths.
pub fn unit_hp(unit: &Unit) -> f64 {
    unit.hp.hi as f64 / 10.0
}

/// `_snapshotCollection(system, units, damageTargets, armoredIds, airIds, enemy, damageCache)`:
/// a snapshot per unit, in the given order, with `hp` and `ownerId` set. Enemy units are valued
/// at their owner's price, own units at base cost.
pub fn snapshot_collection(t: &Tunables, s: &State, units: &[&Unit], damage_targets: &[UnitType], armored_ids: &[UnitType], air_ids: &[UnitType], enemy: bool) -> Vec<UnitSnapshot> {
    units
        .iter()
        .map(|u| {
            let strategic_value = if enemy { enemy_strategic_value(s, u) } else { base_costs(u.kind).max(1.0) };
            let mut snapshot = snapshot_unit(t, u.kind, strategic_value, damage_targets, armored_ids, air_ids);
            snapshot.hp = Some(unit_hp(u));
            if s.player(u.owner).is_some() {
                snapshot.owner_id = Some(u.owner);
            }
            snapshot
        })
        .collect()
}

/// `_fieldedHpById(snapshots)`: HP per unit type.
pub fn fielded_hp_by_id(snapshots: &[UnitSnapshot]) -> UnitTable {
    let mut totals = ZERO_TABLE;
    for snapshot in snapshots {
        totals[snapshot.id as usize] += snapshot.hp.unwrap_or(0.0).max(0.0);
    }
    totals
}

/// `_phantomProductionFloors`' result: per enemy owner the sum of its factories' floors, and per
/// factory its floor (the cheapest ground capturer it builds, raised to `FACTORY_FLOOR`; 0 when it
/// builds none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhantomFloors {
    pub totals: BTreeMap<PlayerId, f64>,
    pub facilities: BTreeMap<(PlayerId, Pos), f64>,
}

/// `_phantomProductionFloors(system, enemyBuildings)`.
pub fn phantom_production_floors(t: &Tunables, s: &State, enemy_buildings: &[Pos]) -> PhantomFloors {
    let mut result = PhantomFloors::default();
    for &at in enemy_buildings {
        let Some(owner) = s.buildings.get(&at).and_then(|b| b.owner) else { continue };
        let mut best = -1.0f64;
        for (id, cost) in construction_list(s, at) {
            if !(can_capture(id) && Domain::of(id) == Domain::Ground) {
                continue;
            }
            let cost = cost as f64;
            if cost >= 0.0 && (best < 0.0 || cost < best) {
                best = cost;
            }
        }
        let floor = if best < 0.0 { 0.0 } else { best.max(whole_count(t.factory_floor)) };
        result.facilities.insert((owner, at), floor);
        *result.totals.entry(owner).or_insert(0.0) += floor;
    }
    result
}

/// `_phantomFitsProductionBudget(cost, budget, totalFloor, sourceFloor)`.
pub fn phantom_fits_production_budget(cost: f64, budget: f64, total_floor: f64, source_floor: f64) -> bool {
    cost + (total_floor - source_floor).max(0.0) <= budget
}

/// `_phantomThreats(system, enemyBuildings, candidateIds, armoredIds, airIds, fieldedHp,
/// damageCache)`: one snapshot per unit type an enemy factory could build next turn (in factory
/// order, then construction order; each type once), while the owner's funds plus income cover it
/// on top of every other factory's floor and the enemy does not already field 5 HP of it. Each
/// carries the damage every candidate deals it.
pub fn phantom_threats(t: &Tunables, s: &State, enemy_buildings: &[Pos], candidate_ids: &[UnitType], armored_ids: &[UnitType], air_ids: &[UnitType], fielded_hp: &UnitTable) -> Vec<UnitSnapshot> {
    let mut threats = Vec::new();
    if !(t.phantom_retal_weight > 0.0) && !(t.phantom_offense_weight > 0.0) {
        return threats;
    }
    let mut budgets: BTreeMap<PlayerId, f64> = BTreeMap::new();
    let mut taken = NO_FLAGS;
    let production_floors = phantom_production_floors(t, s, enemy_buildings);
    for &at in enemy_buildings {
        let Some(owner) = s.buildings.get(&at).and_then(|b| b.owner) else { continue };
        let Some(player) = s.player(owner) else { continue };
        let budget = *budgets.entry(owner).or_insert_with(|| whole_count(player.funds as f64) + whole_count(calc_income(s, owner) as f64));
        let total_floor = production_floors.totals.get(&owner).copied().unwrap_or(0.0);
        let source_floor = production_floors.facilities.get(&(owner, at)).copied().unwrap_or(0.0);
        for (id, cost) in construction_list(s, at) {
            if taken[id as usize] || fielded_hp[id as usize] >= super::PHANTOM_PRESENT_MIN_HP {
                continue;
            }
            let transaction_cost = cost as f64;
            if transaction_cost < 0.0 || !phantom_fits_production_budget(transaction_cost, budget, total_floor, source_floor) {
                continue;
            }
            taken[id as usize] = true;
            let mut snapshot = snapshot_unit(t, id, transaction_cost.max(1.0), candidate_ids, armored_ids, air_ids);
            // Reverse damage credits candidates that can fight the expected buy.
            let mut all = ZERO_TABLE;
            let mut direct = ZERO_TABLE;
            let mut indirect = ZERO_TABLE;
            for &candidate in candidate_ids {
                let reverse = damage_profile(candidate, &[id]);
                all[candidate as usize] = reverse.maps.all[id as usize];
                direct[candidate as usize] = reverse.maps.direct[id as usize];
                indirect[candidate as usize] = reverse.maps.indirect[id as usize];
            }
            snapshot.damage_taken_by_id = Some(all);
            snapshot.direct_damage_taken_by_id = Some(direct);
            snapshot.indirect_damage_taken_by_id = Some(indirect);
            threats.push(snapshot);
        }
    }
    threats
}
