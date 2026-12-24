//! Counterpoint's unit scoring: composition sampling, enemy composition analysis, damage
//! channels, coverage, unit classes, transport chances, the offense, defense and mobility
//! factors, `_evaluateStaticCombat` and `_legacyDynamicCombatScore` (`_scoreUnitAgainstEnemies`), and the
//! weights the planner draws builds from.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace), lines 1-2131.
//!
//! Upstream guards every read (`_readNumber`, `_finiteNumber`, `_collectionLength`, null checks,
//! `_unitId(unit) === ""` skips) because its inputs come from script objects and saved state.
//! Here the inputs are typed: a unit always has a valid id, a list has no holes, and numbers come
//! from libaw. Those guards have no counterpart unless a value can actually be non-finite.

use super::tunables::Tunables;
use super::types::*;
use super::{clamp, finite_number, whole_count, AA_SHARE_FLOOR, PHANTOM_RETAL_HP, PLANNER_VALUE_MAX};
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::data::UnitType;

fn floor(v: f64) -> f64 {
    libm::floor(v)
}

fn pow(a: f64, b: f64) -> f64 {
    libm::pow(a, b)
}

/// `_strategicValue`: `max(1, strategicValue)`, a missing value reading as 0.
pub fn strategic_value<U: UnitView + ?Sized>(unit: &U) -> f64 {
    unit.raw_strategic_value().max(1.0)
}

/// `_sampleCompositionKey`: the unit's key when it has an owner (snapshots of fielded units),
/// else its id and strategic value (enriched candidates). See [`UnitKey`].
pub fn sample_composition_key(unit: &UnitSnapshot) -> UnitKey {
    match unit.owner_id {
        Some(_) => unit.unit_key(),
        None => UnitKey { owner: None, kind: unit.id, value: Some(strategic_value(unit) as i64) },
    }
}

/// `_hpFrac`: HP as a fraction of full. HP above `NORMALIZED_HP_MAX` is read as a 0..100 scale
/// and divided by `PERCENT_HP_DIVISOR`; then clamped to 0..`NORMALIZED_HP_MAX`.
pub fn hp_frac<U: UnitView + ?Sized>(t: &Tunables, unit: &U) -> f64 {
    let mut hp = finite_number(unit.hp(), 0.0);
    if hp > t.normalized_hp_max {
        hp /= t.percent_hp_divisor;
    }
    hp = clamp(hp, 0.0, t.normalized_hp_max);
    hp / t.normalized_hp_max
}

/// `_sampleComposition`: groups units by composition key, in order of first appearance (at most
/// `_candidateLimit` units read), counting them and summing their HP fractions. Each entry takes
/// its fields from the first unit with that key.
pub fn sample_composition(t: &Tunables, units: &[UnitSnapshot]) -> Vec<CompositionEntry> {
    let mut entries: Vec<CompositionEntry> = Vec::new();
    let mut indexes: BTreeMap<UnitKey, usize> = BTreeMap::new();
    for unit in units.iter().take(t.candidate_limit()) {
        let composition_key = sample_composition_key(unit);
        let entry_index = match indexes.get(&composition_key) {
            Some(&i) => i,
            None => {
                let i = entries.len();
                indexes.insert(composition_key, i);
                entries.push(CompositionEntry {
                    id: unit.id,
                    composition_key,
                    count: 0.0,
                    hp_sum: 0.0,
                    domain: unit.domain,
                    strategic_value: strategic_value(unit),
                    movement: unit.movement(),
                    min_range: unit.min_range(),
                    max_range: unit.max_range(),
                    can_capture: unit.can_capture,
                    is_transporter: unit.is_transporter,
                    can_transport_tank: unit.can_transport_tank,
                    armored_damage: unit.armored_damage,
                    max_damage_vs_air: unit.max_damage_vs_air,
                    has_attack_weapon: has_attack_capability(unit),
                    has_attack_action: has_attack_action(unit),
                    is_aa_specialist: is_aa_specialist(t, unit),
                    maps: unit.damage_maps().cloned(),
                    has_direct_channel: has_direct_channel(unit),
                    has_indirect_channel: has_indirect_channel(unit),
                });
                i
            }
        };
        entries[entry_index].count += 1.0;
        entries[entry_index].hp_sum += hp_frac(t, unit);
    }
    entries
}

/// `_hasValidComposition`: any entry at all (every entry here has a valid id).
pub fn has_valid_composition<U: UnitView>(composition: &[U]) -> bool {
    !composition.is_empty()
}

/// `_analyzeEnemyComp`: the HP shares of air, attacking air, naval and pure indirect units in the
/// enemy composition; all 0 when the total HP is not positive.
pub fn analyze_enemy_comp<U: UnitView>(enemy_composition: &[U]) -> ThreatProfile {
    let (mut air, mut attack_air, mut naval, mut indirect, mut total) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for enemy in enemy_composition {
        let hp = enemy.hp_sum().max(0.0);
        total += hp;
        if enemy.domain() == Domain::Air {
            air += hp;
        }
        if is_air_threat(enemy) {
            attack_air += hp;
        }
        if enemy.domain() == Domain::Naval {
            naval += hp;
        }
        if is_pure_indirect(enemy) {
            indirect += hp;
        }
    }
    if total <= 0.0 {
        return ThreatProfile::default();
    }
    ThreatProfile { air_share: air / total, attack_air_share: attack_air / total, naval_share: naval / total, indirect_share: indirect / total, total }
}

/// `_damageAgainst`: the attacker's `damageById` entry for the defender, at least 0; 0 without a
/// table.
pub fn damage_against<U: UnitView + ?Sized>(attacker: &U, defender: UnitType) -> f64 {
    attacker.damage_maps().map_or(0.0, |m| m.all[defender as usize].max(0.0))
}

/// Which of `_damageProfile`'s tables `_channelDamageAgainst` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Direct,
    Indirect,
}

/// `_channelDamageAgainst(attacker, mapName, defenderId)`.
pub fn channel_damage_against<U: UnitView + ?Sized>(attacker: &U, channel: Channel, defender: UnitType) -> f64 {
    attacker.damage_maps().map_or(0.0, |m| {
        let table = match channel {
            Channel::Direct => &m.direct,
            Channel::Indirect => &m.indirect,
        };
        table[defender as usize].max(0.0)
    })
}

/// `_directDamageAgainst`: the direct table; without one, `_damageAgainst` if the unit has a
/// direct channel.
pub fn direct_damage_against<U: UnitView + ?Sized>(attacker: &U, defender: UnitType) -> f64 {
    if attacker.damage_maps().is_none() && has_direct_channel(attacker) {
        return damage_against(attacker, defender);
    }
    channel_damage_against(attacker, Channel::Direct, defender)
}

/// `_indirectDamageAgainst`: as [`direct_damage_against`] for the indirect channel.
pub fn indirect_damage_against<U: UnitView + ?Sized>(attacker: &U, defender: UnitType) -> f64 {
    if attacker.damage_maps().is_none() && has_indirect_channel(attacker) {
        return damage_against(attacker, defender);
    }
    channel_damage_against(attacker, Channel::Indirect, defender)
}

/// `_hasDirectChannel`: the stored flag, else `minRange <= 1`.
pub fn has_direct_channel<U: UnitView + ?Sized>(unit: &U) -> bool {
    unit.direct_channel_flag().unwrap_or_else(|| unit.min_range() <= 1.0)
}

/// `_hasIndirectChannel`: the stored flag, else `minRange > 1`.
pub fn has_indirect_channel<U: UnitView + ?Sized>(unit: &U) -> bool {
    unit.indirect_channel_flag().unwrap_or_else(|| unit.min_range() > 1.0)
}

/// `_hasAttackCapability`: the stored `hasAttackWeapon`, else any positive `damageById` entry.
pub fn has_attack_capability<U: UnitView + ?Sized>(unit: &U) -> bool {
    if let Some(f) = unit.attack_weapon_flag() {
        return f;
    }
    unit.damage_maps().is_some_and(|m| m.all.iter().any(|&d| d > 0.0))
}

/// `_hasAttackAction`: the stored `hasAttackAction`. Upstream falls back to the unit's action
/// list (`NON_WEAPON_ATTACK_ACTIONS`: `ACTION_EXPLODE`) only for engine units, which here are
/// always snapshots that carry the flag; without one, false.
pub fn has_attack_action<U: UnitView + ?Sized>(unit: &U) -> bool {
    unit.attack_action_flag().unwrap_or(false)
}

/// `NON_WEAPON_ATTACK_ACTIONS` for an AWBW unit type: only the Black Bomb has `ACTION_EXPLODE`.
/// Stage B sets a snapshot's `has_attack_action` from this.
pub fn unit_type_has_attack_action(kind: UnitType) -> bool {
    kind == UnitType::BlackBomb
}

/// `_isAirThreat`: an air unit with a weapon, or a non-transporter air unit with an attack action.
pub fn is_air_threat<U: UnitView + ?Sized>(unit: &U) -> bool {
    unit.domain() == Domain::Air && (has_attack_capability(unit) || !unit.is_transporter() && has_attack_action(unit))
}

/// `_isPureIndirect`.
pub fn is_pure_indirect<U: UnitView + ?Sized>(unit: &U) -> bool {
    has_indirect_channel(unit) && !has_direct_channel(unit)
}

/// `_countPureIndirects`.
pub fn count_pure_indirects<U: UnitView>(units: &[U]) -> f64 {
    units.iter().filter(|u| is_pure_indirect(*u)).count() as f64
}

/// `_indirectCapBlocks`: `MAX_INDIRECT_UNITS` reached (a negative cap never blocks; nor does it
/// when `MAX_INDIRECT_IGNORE_INDIRECT_CO` and a CO grants indirects range).
pub fn indirect_cap_blocks(t: &Tunables, context: &PlanningContext) -> bool {
    let cap = t.max_indirect_units;
    if !(cap >= 0.0) {
        return false;
    }
    if t.max_indirect_ignore_indirect_co && context.indirect_co {
        return false;
    }
    context.fielded_indirects >= cap
}

/// `_usableDamageAgainst`: with indirects banned, a unit with a direct channel counts only that.
pub fn usable_damage_against<U: UnitView + ?Sized>(attacker: &U, defender: UnitType, ban_indirects: bool) -> f64 {
    if ban_indirects && has_direct_channel(attacker) {
        return direct_damage_against(attacker, defender);
    }
    damage_against(attacker, defender)
}

/// `_phantomDamageTaken(phantom, candidate, mapName, indirectChannel)`: the damage the candidate
/// deals the phantom on one channel, from the phantom's `direct`/`indirectDamageTakenById`; without
/// that table, its `damageTakenById` if the candidate has that channel, else 0.
pub fn phantom_damage_taken<P: UnitView + ?Sized, C: UnitView + ?Sized>(phantom: &P, candidate: &C, indirect_channel: bool) -> f64 {
    let id = candidate.id() as usize;
    let (all, direct, indirect) = phantom.damage_taken();
    let channel = if indirect_channel { indirect } else { direct };
    if let Some(table) = channel {
        return table[id].max(0.0);
    }
    let has_channel = if indirect_channel { has_indirect_channel(candidate) } else { has_direct_channel(candidate) };
    match all {
        Some(table) if has_channel => table[id].max(0.0),
        _ => 0.0,
    }
}

/// `_phantomDamageTaken(phantom, candidate, "damageTakenById", false)`: the damage the candidate
/// deals the phantom on its better channel, 0 without that table.
pub fn phantom_all_damage_taken<P: UnitView + ?Sized, C: UnitView + ?Sized>(phantom: &P, candidate: &C) -> f64 {
    match phantom.damage_taken().0 {
        Some(table) => table[candidate.id() as usize].max(0.0),
        None => 0.0,
    }
}

/// `_coverageDamage`: damage scaled down quadratically below `qualityDamage`:
/// `d * min(1, d / max(1, qualityDamage))`.
pub fn coverage_damage(damage: f64, quality_damage: f64) -> f64 {
    let safe = finite_number(damage, 0.0).max(0.0);
    safe * (safe / quality_damage.max(1.0)).min(1.0)
}

/// `_computeOwnCoverage`: for each enemy entry, the sum over own entries of
/// `hpSum * coverageDamage(damage against it)`.
pub fn compute_own_coverage<O: UnitView, E: UnitView>(t: &Tunables, own_composition: &[O], enemy_composition: &[E]) -> BTreeMap<UnitKey, f64> {
    let mut coverage = BTreeMap::new();
    let quality = t.coverage_quality_damage.max(1.0);
    for enemy in enemy_composition {
        let mut total = 0.0;
        for own in own_composition {
            let hp_sum = own.hp_sum().max(0.0);
            total += hp_sum * coverage_damage(damage_against(own, enemy.id()), quality);
        }
        coverage.insert(enemy.unit_key(), total);
    }
    coverage
}

/// `_computeAirCoverage`: the sum over own entries of `hpSum * min(COVERAGE_DAMAGE_SCALE,
/// coverageDamage(best damage against any enemy air threat))`.
pub fn compute_air_coverage<O: UnitView, E: UnitView>(t: &Tunables, own_composition: &[O], enemy_composition: &[E]) -> f64 {
    let quality = t.coverage_quality_damage.max(1.0);
    let mut total = 0.0;
    for own in own_composition {
        let mut best = 0.0f64;
        for enemy in enemy_composition {
            if is_air_threat(enemy) {
                best = best.max(damage_against(own, enemy.id()));
            }
        }
        let hp_sum = own.hp_sum().max(0.0);
        total += hp_sum * t.coverage_damage_scale.min(coverage_damage(best, quality));
    }
    total
}

/// `_computePhantomCoverage`: as `_computeOwnCoverage` against the phantom threats, with the
/// engine's base damage (`getCounterpointBaseDamage`, [`counterpoint_base_damage`]) since the
/// own units' tables only name fielded enemy types.
pub fn compute_phantom_coverage<O: UnitView, P: UnitView>(t: &Tunables, own_composition: &[O], phantoms: &[P]) -> BTreeMap<UnitKey, f64> {
    let mut coverage = BTreeMap::new();
    let quality = t.coverage_quality_damage.max(1.0);
    for phantom in phantoms {
        let mut total = 0.0;
        for own in own_composition {
            let hp_sum = own.hp_sum().max(0.0);
            let damage = finite_number(counterpoint_base_damage(own.id(), phantom.id()), 0.0).max(0.0);
            total += hp_sum * coverage_damage(damage, quality);
        }
        coverage.insert(phantom.unit_key(), total);
    }
    coverage
}

/// `_staticThreatRecords(context)`: one record per unit type among the enemy composition entries
/// and the phantoms (TheMasterCreed's 681d94ff keys them `"#" + id`), summing the needs (an
/// entry's HP, capturers soft-capped, times `COVERAGE_DAMAGE_SCALE`; a phantom's fresh unit), the
/// best fielded coverage (`ownCoverage`, `phantomCoverage`), air if any is; sorted by key, at most
/// `MAX_DYNAMIC_BASELINE_THREATS`.
pub fn static_threat_records(t: &Tunables, context: &PlanningContext) -> Vec<StaticThreatRecord> {
    let mut records: Vec<StaticThreatRecord> = Vec::new();
    fn record(records: &mut Vec<StaticThreatRecord>, id: UnitType) -> &mut StaticThreatRecord {
        let index = match records.iter().position(|r| r.id == id) {
            Some(index) => index,
            None => {
                records.push(StaticThreatRecord { id, need: 0.0, base_coverage: 0.0, is_air_threat: false });
                records.len() - 1
            }
        };
        &mut records[index]
    }
    for enemy in &context.enemy_composition {
        let mut hp = enemy.hp_sum().max(0.0);
        if enemy.can_capture() {
            hp = softcap_capper_hp(t, hp);
        }
        let coverage = context.own_coverage.get(&enemy.unit_key()).copied().unwrap_or(0.0);
        let r = record(&mut records, enemy.id());
        r.need += hp * t.coverage_damage_scale;
        r.base_coverage = r.base_coverage.max(coverage);
        r.is_air_threat = r.is_air_threat || is_air_threat(enemy);
    }
    for phantom in &context.phantom_threats {
        let coverage = context.phantom_coverage.get(&phantom.unit_key()).copied().unwrap_or(0.0);
        let r = record(&mut records, phantom.id());
        r.need += PHANTOM_RETAL_HP * t.coverage_damage_scale;
        r.base_coverage = r.base_coverage.max(coverage);
        r.is_air_threat = r.is_air_threat || is_air_threat(phantom);
    }
    records.sort_by(|l, r| threat_key_cmp(l.id, r.id));
    records.truncate(t.dynamic_baseline_threats_limit());
    records
}

/// `_staticThreatIndexes(records)`: each key's index.
pub fn static_threat_indexes(records: &[StaticThreatRecord]) -> BTreeMap<UnitType, usize> {
    let mut indexes = BTreeMap::new();
    for (index, record) in records.iter().enumerate() {
        indexes.insert(record.id, index);
    }
    indexes
}

/// `_coverageProfileLimit`: `min(_plannerLimit("MAX_COVERAGE_PROFILE_ENTRIES", 1),
/// TOP_N_WEIGHTS.length)`.
pub fn coverage_profile_limit(t: &Tunables) -> usize {
    t.coverage_profile_entries_limit().min(t.top_n_weights.len())
}

/// `_compactCoverageProfile(evaluation, threatIndexes)`: the threats the candidate both scores
/// against and covers, per threat the summed contribution and the best coverage (681d94ff), the
/// `_coverageProfileLimit` strongest (ties by index), each with its share of their total.
pub fn compact_coverage_profile(t: &Tunables, evaluation: &StaticEvaluation, threat_indexes: &BTreeMap<UnitType, usize>) -> Vec<CoverageEntry> {
    // (threatIndex, coverageDelta, staticContribution), in first-seen order.
    let mut by_index: Vec<(usize, f64, f64)> = Vec::new();
    for threat in &evaluation.threat_profile {
        let Some(&threat_index) = threat_indexes.get(&threat.id) else { continue };
        if !(threat.static_contribution > 0.0) || !(threat.coverage_delta > 0.0) {
            continue;
        }
        match by_index.iter_mut().find(|e| e.0 == threat_index) {
            None => by_index.push((threat_index, PLANNER_VALUE_MAX.min(threat.coverage_delta), threat.static_contribution)),
            Some(previous) => {
                previous.2 += threat.static_contribution;
                previous.1 = previous.1.max(threat.coverage_delta);
            }
        }
    }
    by_index.sort_by(|l, r| {
        if l.2 != r.2 {
            return r.2.partial_cmp(&l.2).unwrap_or(core::cmp::Ordering::Equal);
        }
        l.0.cmp(&r.0)
    });
    by_index.truncate(coverage_profile_limit(t));
    let total: f64 = by_index.iter().fold(0.0, |sum, e| sum + e.2);
    by_index.iter().map(|e| CoverageEntry { threat_index: e.0, coverage_delta: e.1, static_weight: if total > 0.0 { e.2 / total } else { 0.0 } }).collect()
}

/// `_coverageGapFactor(coverage, threatNeed, candidateValue)`: 1 without a need; else from
/// `GAP_FACTOR_MAX` falling linearly with coverage/need (to 1 at full coverage), floored at
/// `min(GAP_FLOOR_MAX, GAP_FLOOR_BASE + GAP_FLOOR_COST_FACTOR * max(1, value / COST_SCALE))`, a
/// floor lowered by `SATURATED_GAP_REDUCTION` (not below `SATURATED_GAP_FLOOR_MIN`) past
/// `COVERAGE_SATURATION_RATIO`.
pub fn coverage_gap_factor(t: &Tunables, coverage: f64, threat_need: f64, candidate_value: f64) -> f64 {
    let units = (candidate_value / t.cost_scale).max(1.0);
    let mut gap_floor = t.gap_floor_base + t.gap_floor_cost_factor * units;
    gap_floor = t.gap_floor_max.min(gap_floor);
    if !(threat_need > 0.0) {
        return 1.0;
    }
    let ratio = coverage / threat_need;
    if ratio > t.coverage_saturation_ratio {
        gap_floor = t.saturated_gap_floor_min.max(gap_floor - t.saturated_gap_reduction);
    }
    gap_floor.max(t.gap_factor_max.min(t.gap_factor_max - ratio * (t.gap_factor_max - 1.0).max(0.0)))
}

/// `_compositionHasAirThreat`.
pub fn composition_has_air_threat<U: UnitView>(composition: &[U]) -> bool {
    composition.iter().any(|u| is_air_threat(u))
}

/// `_isIslandMode`: the map is an island map when a ground vehicle was there to ask and shares no
/// island with the enemy, or when enemy buildings stand on islands we can't walk to.
pub fn is_island_mode(map_context: &MapPlanningContext) -> bool {
    (map_context.ground_probe && !map_context.share_island) || map_context.enemy_island_buildings > 0.0
}

/// `_isAASpecialist`: not a capturer, worth at least `TANK_MIN_BASE_COST`, and (with a
/// `maxDamageVsAir` reading) deals at least `COVERAGE_QUALITY_DAMAGE` to air while either weak
/// against armor (`armoredDamage < TANK_AA_ARMORED_THRESHOLD`) or that much better against air than
/// armor. Without a reading, the stored flag.
pub fn is_aa_specialist<U: UnitView + ?Sized>(t: &Tunables, unit: &U) -> bool {
    if unit.can_capture() || strategic_value(unit) < t.tank_min_base_cost {
        return false;
    }
    let Some(air) = unit.max_damage_vs_air() else {
        return unit.aa_specialist_flag() == Some(true);
    };
    let air_damage = finite_number(air, 0.0);
    let armored_damage = finite_number(unit.armored_damage().unwrap_or(0.0), 0.0);
    let quality = t.coverage_quality_damage.max(1.0);
    air_damage >= quality && (armored_damage < t.tank_aa_armored_threshold || air_damage - armored_damage >= quality)
}

/// `_countsAsAntiAir`: an AA specialist that is not itself air (gates the build target only).
pub fn counts_as_anti_air<U: UnitView + ?Sized>(t: &Tunables, unit: &U) -> bool {
    is_aa_specialist(t, unit) && unit.domain() != Domain::Air
}

/// `_isTankClass`: ground, no capture, no cargo, not pure indirect, movement at least
/// `TANK_MIN_MOVEMENT`, value at least `TANK_MIN_BASE_COST`, not an AA specialist.
pub fn is_tank_class<U: UnitView + ?Sized>(t: &Tunables, unit: &U) -> bool {
    unit.domain() == Domain::Ground
        && !unit.can_capture()
        && !unit.is_transporter()
        && !is_pure_indirect(unit)
        && unit.movement() >= t.tank_min_movement
        && strategic_value(unit) >= t.tank_min_base_cost
        && !is_aa_specialist(t, unit)
}

/// `_isTankCapableTransport`.
pub fn is_tank_capable_transport<U: UnitView + ?Sized>(unit: &U) -> bool {
    unit.is_transporter() && unit.can_transport_tank()
}

/// `_classifyUnit`.
pub fn classify_unit<U: UnitView + ?Sized>(t: &Tunables, unit: &U) -> UnitClass {
    UnitClass {
        id: unit.id(),
        domain: unit.domain(),
        can_capture: unit.can_capture(),
        is_transporter: unit.is_transporter(),
        is_indirect: is_pure_indirect(unit),
        is_aa_specialist: is_aa_specialist(t, unit),
        is_tank: is_tank_class(t, unit),
        can_transport_tank: is_tank_capable_transport(unit),
    }
}

/// `_softcapCapperHP`: HP above `CAP_HP_SOFT_CAP` grows as `ln(1 + excess) * CAP_HP_LOG_SCALE`.
pub fn softcap_capper_hp(t: &Tunables, hp_sum: f64) -> f64 {
    let hp = finite_number(hp_sum, 0.0).max(0.0);
    if hp <= t.cap_hp_soft_cap {
        return hp;
    }
    t.cap_hp_soft_cap + libm::log(1.0 + hp - t.cap_hp_soft_cap) * t.cap_hp_log_scale
}

/// `_unitHasOffenseVs`: true with no enemies, else whether the unit's usable damage against any
/// of them is positive.
pub fn unit_has_offense_vs<U: UnitView + ?Sized, E: UnitView>(unit: &U, enemy_composition: &[E], ban_indirects: bool) -> bool {
    if enemy_composition.is_empty() {
        return true;
    }
    enemy_composition.iter().any(|e| usable_damage_against(unit, e.id(), ban_indirects) > 0.0)
}

/// `_readFlag(source, id)`.
pub fn read_flag(source: &UnitFlags, id: UnitType) -> bool {
    source[id as usize]
}

/// `_carriesAnyOf(cargoIds, wantedIds)` (upstream line 3785, used here by
/// `_countOwnTransporters`).
pub fn carries_any_of(cargo_ids: &[UnitType], wanted: &UnitFlags) -> bool {
    cargo_ids.iter().any(|&c| wanted[c as usize])
}

/// `_countOwnTransporters`: own transporters that can carry one of `ground_ids`, by domain (an
/// unknown domain counts as ground).
pub fn count_own_transporters<U: UnitView>(units: &[U], ground_ids: &UnitFlags) -> TransporterCounts {
    let mut counts = TransporterCounts::default();
    for unit in units {
        if !unit.is_transporter() || !carries_any_of(unit.cargo_ids(), ground_ids) {
            continue;
        }
        match unit.domain() {
            Domain::Air => counts.air += 1,
            Domain::Naval => counts.naval += 1,
            Domain::Hover => counts.hover += 1,
            _ => counts.ground += 1,
        }
    }
    counts
}

/// `_transportChance(ownCount, turn, domain, islandMode)`: percent chance to admit a transport.
/// With none owned, `min(MAX, BASE + turn * TURN_STEP)` (turn at least 1); else a flat chance by
/// how many are owned. Island maps use the `ISLAND_GROUND_*` set for ground transports and the
/// `ISLAND_*` set for the others; other maps the `CONNECTED_*` set.
pub fn transport_chance(t: &Tunables, own_count: f64, turn: f64, domain: Domain, island_mode: bool) -> f64 {
    let count = whole_count(own_count);
    let current_turn = floor(finite_number(turn, 1.0)).max(1.0);
    if island_mode {
        if domain == Domain::Ground {
            if count == 0.0 {
                return t.island_ground_transport_max_chance.min(t.island_ground_transport_base_chance + current_turn * t.island_ground_transport_turn_step);
            }
            return if count == 1.0 { t.island_ground_transport_one_chance } else { t.island_ground_transport_many_chance };
        }
        if count == 0.0 {
            return t.island_transport_max_chance.min(t.island_transport_base_chance + current_turn * t.island_transport_turn_step);
        }
        return match count as i64 {
            1 => t.island_transport_one_chance,
            2 => t.island_transport_two_chance,
            3 => t.island_transport_three_chance,
            4 => t.island_transport_four_chance,
            _ => t.island_transport_many_chance,
        };
    }
    if count == 0.0 {
        return t.connected_transport_max_chance.min(t.connected_transport_base_chance + current_turn * t.connected_transport_turn_step);
    }
    if count == 1.0 { t.connected_transport_one_chance } else { t.connected_transport_many_chance }
}

/// `_sumTopN`: the contributions sorted high to low, the first `weights.len()` of them weighted.
pub fn sum_top_n(contributions: &[f64], weights: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = contributions.to_vec();
    sorted.sort_by(|l, r| r.partial_cmp(l).unwrap_or(core::cmp::Ordering::Equal));
    sorted.iter().zip(weights).map(|(c, w)| c * w).sum()
}

/// `_ownCount(context, unitId)`.
pub fn own_count(ctx: &ScoreContext, id: UnitType) -> f64 {
    ctx.own_counts[id as usize].max(0.0)
}

/// `_navalOffenseFactor`: a warship shooting a ground unit off island maps is penalized by its
/// effective range (1 on the direct channel; else max range plus the CO's range delta):
/// `NAVAL_VS_LAND_DIRECT_PENALTY` at range 1, `NAVAL_VS_LAND_SHORT_PENALTY` below
/// `NAVAL_VS_LAND_RANGE_CUTOFF`, else none.
pub fn naval_offense_factor<C: UnitView + ?Sized>(t: &Tunables, candidate: &C, target_domain: Domain, ctx: &ScoreContext, indirect_channel: bool) -> f64 {
    if candidate.domain() != Domain::Naval || target_domain != Domain::Ground || ctx.island_mode {
        return 1.0;
    }
    let effective_range = if !indirect_channel { 1.0 } else { candidate.max_range() + ctx.indirect_range_deltas[candidate.id() as usize] };
    if effective_range <= 1.0 {
        return t.naval_vs_land_direct_penalty;
    }
    if effective_range < t.naval_vs_land_range_cutoff {
        return t.naval_vs_land_short_penalty;
    }
    1.0
}

/// `_staticIndirectChannelFactor` (upstream's `_indirectChannelFactor` before TheMasterCreed's
/// 047e10cd moved the stack penalty to the dynamic score): 0 when indirects are banned or the CO
/// shortens this unit's range; `INDIRECT_SPECIALIST_BONUS` when a CO extends it; else
/// `INDIRECT_TAX`. Clamped by `_safeFactor`.
pub fn static_indirect_channel_factor(t: &Tunables, candidate: UnitType, ctx: &ScoreContext) -> f64 {
    let range_delta = ctx.indirect_range_deltas[candidate as usize];
    if ctx.ban_indirects || range_delta < 0.0 {
        return 0.0;
    }
    let factor = if range_delta < 1.0 { t.indirect_tax } else { t.indirect_specialist_bonus };
    t.safe_factor(factor)
}

/// `_offenseCounterFactor`: `HARD_COUNTER_FACTOR` from `HARD_COUNTER_DAMAGE` up, or
/// `EXPENSIVE_COUNTER_FACTOR` when the candidate costs over `EXPENSIVE_COUNTER_COST_RATIO` times
/// the target.
pub fn offense_counter_factor(t: &Tunables, damage: f64, value_ratio: f64) -> f64 {
    if damage < t.hard_counter_damage {
        return 1.0;
    }
    if value_ratio > t.expensive_counter_cost_ratio { t.expensive_counter_factor } else { t.hard_counter_factor }
}

/// `_defenseCounterFactor`.
pub fn defense_counter_factor(t: &Tunables, damage: f64) -> f64 {
    if damage >= t.hard_counter_damage { t.hard_counter_factor } else { 1.0 }
}

/// `_enemyChannelDefense`: the worse of the enemy's two channels against the candidate,
/// `hp * damage * threat * defenseCounterFactor`, the direct one scaled by adjacency and the
/// indirect one by `TANK_VS_INDIRECT_DEF_MUL` for a tank.
pub fn enemy_channel_defense<E: UnitView + ?Sized>(t: &Tunables, enemy: &E, candidate: UnitType, enemy_hp: f64, threat_factor: f64, adjacency_scale: f64, candidate_is_tank: bool) -> f64 {
    let direct_damage = direct_damage_against(enemy, candidate);
    let direct_defense = enemy_hp * adjacency_scale * direct_damage * threat_factor * defense_counter_factor(t, direct_damage);
    let indirect_damage = indirect_damage_against(enemy, candidate);
    let mut indirect_defense = enemy_hp * indirect_damage * threat_factor * defense_counter_factor(t, indirect_damage);
    if candidate_is_tank {
        indirect_defense *= t.tank_vs_indirect_def_mul;
    }
    direct_defense.max(indirect_defense)
}

/// `_hybridMatchupChoice`'s result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HybridChoice {
    pub indirect: bool,
    pub offense: f64,
    pub raw_defense: f64,
    pub defense: f64,
}

/// `_hybridMatchupChoice`: for a unit with both channels, whether to count the matchup as direct
/// or indirect. The indirect side's defense is discounted by `INDIRECT_DEFENSE_FACTOR` (raw when the
/// discounted score is not positive); its contribution and defenses are multiplied by the channel
/// factor when its score is positive and divided by it otherwise; indirect wins when
/// `flipFactor(indirectScore, factor)` beats the direct score (ties go direct).
pub fn hybrid_matchup_choice(t: &Tunables, direct_offense: f64, indirect_offense: f64, offense_scale: f64, base_defense: f64, indirect_factor: f64) -> HybridChoice {
    let direct_contribution = direct_offense * offense_scale;
    let mut indirect_contribution = indirect_offense * offense_scale;
    if indirect_offense <= 0.0 || indirect_factor <= 0.0 {
        return HybridChoice { indirect: false, offense: direct_contribution, raw_defense: base_defense, defense: base_defense };
    }
    let mut indirect_raw_defense = base_defense;
    let mut indirect_defense = base_defense * t.indirect_defense_factor;
    let direct_score = direct_contribution - base_defense;
    let discounted = indirect_contribution - indirect_defense;
    let indirect_score = if discounted > 0.0 { discounted } else { indirect_contribution - indirect_raw_defense };
    let contribution_factor = if indirect_score > 0.0 { indirect_factor } else { 1.0 / indirect_factor };
    indirect_contribution *= contribution_factor;
    indirect_raw_defense *= contribution_factor;
    indirect_defense *= contribution_factor;
    let indirect = t.flip_factor(indirect_score, indirect_factor) > direct_score;
    HybridChoice {
        indirect,
        offense: if indirect { indirect_contribution } else { direct_contribution },
        raw_defense: if indirect { indirect_raw_defense } else { base_defense },
        defense: if indirect { indirect_defense } else { base_defense },
    }
}

/// `_hybridChannelOffense`: one channel's damage times the counter, naval and mobility factors
/// (0 without damage). `_ownCount` is passed upstream but unused.
pub fn hybrid_channel_offense<C: UnitView + ?Sized, E: UnitView + ?Sized>(t: &Tunables, candidate: &C, enemy: &E, damage: f64, indirect_channel: bool, value_ratio: f64, ctx: &ScoreContext) -> f64 {
    if damage <= 0.0 {
        return 0.0;
    }
    let factor = offense_counter_factor(t, damage, value_ratio)
        * naval_offense_factor(t, candidate, enemy.domain(), ctx, indirect_channel)
        * offense_mobility_factor(t, indirect_channel, candidate.movement().max(0.0), enemy.movement().max(0.0));
    damage * factor
}

/// `_offenseMobilityFactor`: a direct unit chasing a faster target gets
/// `MOBILITY_BASE_FACTOR + MOBILITY_RATIO_FACTOR * own / target`; otherwise 1.
pub fn offense_mobility_factor(t: &Tunables, is_indirect: bool, candidate_movement: f64, target_movement: f64) -> f64 {
    if is_indirect || candidate_movement <= 0.0 {
        return 1.0;
    }
    if target_movement > candidate_movement {
        return t.mobility_base_factor + t.mobility_ratio_factor * candidate_movement / target_movement;
    }
    1.0
}

/// `_intrinsicMobilityFactor`: `(move / reference) ^ MOBILITY_VALUE_SLOPE`, clamped to
/// `MOBILITY_VALUE_FLOOR..MOBILITY_VALUE_CEIL`; the floor with no movement; a non-positive
/// reference falls back to `MOBILITY_VALUE_REFERENCE`.
pub fn intrinsic_mobility_factor(t: &Tunables, candidate_movement: f64, reference: f64) -> f64 {
    let mv = finite_number(candidate_movement, 0.0).max(0.0);
    let r = if reference > 0.0 { reference } else { t.mobility_value_reference };
    if r <= 0.0 {
        return 1.0;
    }
    if mv <= 0.0 {
        return t.mobility_value_floor;
    }
    clamp(pow(mv / r, t.mobility_value_slope), t.mobility_value_floor, t.mobility_value_ceil)
}

/// `_medianMovement`: the median positive movement of the candidates (mean of the middle two for
/// an even count), 0 with none.
pub fn median_movement<C: UnitView + ?Sized>(candidates: &[&C]) -> f64 {
    let mut moves: Vec<f64> = candidates.iter().map(|c| c.movement().max(0.0)).filter(|&m| m > 0.0).collect();
    if moves.is_empty() {
        return 0.0;
    }
    moves.sort_by(|l, r| l.partial_cmp(r).unwrap_or(core::cmp::Ordering::Equal));
    let mid = moves.len() / 2;
    if moves.len() % 2 == 0 { (moves[mid - 1] + moves[mid]) / 2.0 } else { moves[mid] }
}

/// One threat of `_evaluateStaticCombat`'s `threatProfile`: a threat the candidate scores
/// against, what covering it takes, the coverage one candidate adds and its contribution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticThreat {
    /// The key is `"#" + id` since TheMasterCreed's 681d94ff.
    pub id: UnitType,
    /// `coverageKey`: the entry's or phantom's own key, for its fielded coverage.
    pub coverage_key: UnitKey,
    pub need: f64,
    pub coverage_delta: f64,
    pub static_contribution: f64,
    pub phantom: bool,
}

/// `_evaluateStaticCombat`'s result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StaticEvaluation {
    pub base_combat_score: f64,
    pub threat_profile: Vec<StaticThreat>,
    pub air_coverage_delta: f64,
    pub air_need: f64,
}

/// `_evaluateStaticCombat(candidate, enemyComposition, staticContext)` (TheMasterCreed's
/// 047e10cd): the part of the score that does not depend on what is already fielded, with the
/// threats behind it.
///
/// Order of operations, as upstream:
/// 1. Nothing with no enemies and no phantoms.
/// 2. On island maps a ground carrier (a transporter that takes a buildable ground unit) scores
///    `COST_SCALE * TRANSPORT_BASE_SCORE_FACTOR`, times `ISLAND_NAVAL_TRANSPORT_BONUS` for naval,
///    hover and air hulls; nothing else.
/// 3. Adjacency: the enemy direct attackers' HP (capturers soft-capped), each weighted by
///    `min(1, its direct damage / ADJACENCY_DAMAGE_NORM)`; above `ADJACENCY_RETAL_CAP` the direct
///    retaliation scales by cap / HP.
/// 4. Per enemy entry: offense (damage, counter, naval and mobility factors; for hybrids the
///    better channel), role factor (air, naval shares, times `ISLAND_ROLE_NUDGE_MULTIPLIER` on
///    islands; indirect share), defense (`_enemyChannelDefense`), and the contributions (indirect
///    defense discounted by `INDIRECT_DEFENSE_FACTOR`). A positive offense contribution is a
///    threat of the profile; air threats add to the air need and the best air damage.
/// 5. Phantoms: the worst phantom retaliation (raw and discounted) times `PHANTOM_RETAL_WEIGHT`
///    and the best phantom hit times `PHANTOM_OFFENSE_WEIGHT` join the contributions; each
///    positive phantom hit is a threat (contribution times `PHANTOM_OFFENSE_WEIGHT`).
/// 6. `_sumTopN` of offense, discounted and raw defense by `TOP_N_WEIGHTS`; the score is offense
///    minus discounted defense when positive, else offense minus raw defense.
/// 7. Factors, each through `_flipFactor`: `INDIRECT_TAX` or `INDIRECT_SPECIALIST_BONUS`,
///    `TANK_BONUS`, `AA_NO_AIR_DISCOUNT` with no attacking air, island domain factors.
/// 8. A non-finite score is 0; the air coverage delta is the coverage damage of the best air
///    damage, at most `COVERAGE_DAMAGE_SCALE`.
pub fn evaluate_static_combat<C: UnitView + ?Sized, E: UnitView>(t: &Tunables, candidate: &C, enemies: &[E], ctx: &ScoreContext) -> StaticEvaluation {
    if enemies.is_empty() && ctx.phantom_threats.is_empty() {
        return StaticEvaluation::default();
    }
    let candidate_id = candidate.id();
    let candidate_value = strategic_value(candidate);
    let candidate_movement = candidate.movement().max(0.0);
    let direct_channel = has_direct_channel(candidate);
    let indirect_channel = has_indirect_channel(candidate);
    let is_hybrid = direct_channel && indirect_channel;
    let is_indirect = indirect_channel && !direct_channel;
    let is_tank = is_tank_class(t, candidate);

    if ctx.island_mode && candidate.is_transporter() && read_flag(ctx.ground_carriers, candidate_id) {
        let mut transport_score = t.cost_scale * t.transport_base_score_factor;
        if matches!(candidate.domain(), Domain::Naval | Domain::Hover | Domain::Air) {
            transport_score *= t.safe_factor(t.island_naval_transport_bonus);
        }
        return StaticEvaluation { base_combat_score: finite_number(transport_score, 0.0), ..StaticEvaluation::default() };
    }

    // Weak attackers must not dilute hard-counter retaliation.
    let adjacency_damage_norm = t.adjacency_damage_norm.max(1.0);
    let mut direct_hp = 0.0;
    for enemy in enemies {
        if !has_direct_channel(enemy) {
            continue;
        }
        let mut hp = enemy.hp_sum().max(0.0);
        if enemy.can_capture() {
            hp = softcap_capper_hp(t, hp);
        }
        direct_hp += hp * (direct_damage_against(enemy, candidate_id) / adjacency_damage_norm).min(1.0);
    }
    let adjacency_scale = if direct_hp > t.adjacency_retal_cap { t.adjacency_retal_cap / direct_hp } else { 1.0 };
    let mut offense_contributions: Vec<f64> = Vec::with_capacity(enemies.len() + 1);
    let mut defense_contributions: Vec<f64> = Vec::with_capacity(enemies.len() + 1);
    let mut raw_defense_contributions: Vec<f64> = Vec::with_capacity(enemies.len() + 1);
    let mut static_threats: Vec<StaticThreat> = Vec::new();
    let analyzed;
    let enemy_roles = match ctx.threat_profile {
        Some(p) => p,
        None => {
            analyzed = analyze_enemy_comp(enemies);
            &analyzed
        }
    };
    let mut air_need_total = 0.0;
    let mut best_air_damage = 0.0f64;

    for enemy in enemies {
        let enemy_id = enemy.id();
        let mut enemy_hp = enemy.hp_sum().max(0.0);
        if enemy.can_capture() {
            enemy_hp = softcap_capper_hp(t, enemy_hp);
        }
        let mut offense = damage_against(candidate, enemy_id);
        let enemy_value = strategic_value(enemy);
        let mut threat_factor = enemy_value.max(t.threat_value_floor) / t.cost_scale;
        if enemy.can_capture() && enemy_value <= t.cheap_capper_max_cost {
            threat_factor *= t.cap_threat_multiplier;
        }
        let base_defense = enemy_channel_defense(t, enemy, candidate_id, enemy_hp, threat_factor, adjacency_scale, is_tank);
        let value_ratio = candidate_value / enemy_value;
        let mut hybrid_direct_offense = 0.0;
        let mut hybrid_indirect_offense = 0.0;
        let mut offense_counter = offense_counter_factor(t, offense, value_ratio);
        let mut mobility = offense_mobility_factor(t, is_indirect, candidate_movement, enemy.movement().max(0.0));
        if is_hybrid {
            hybrid_direct_offense = hybrid_channel_offense(t, candidate, enemy, direct_damage_against(candidate, enemy_id), false, value_ratio, ctx);
            hybrid_indirect_offense = hybrid_channel_offense(t, candidate, enemy, indirect_damage_against(candidate, enemy_id), true, value_ratio, ctx);
            offense = hybrid_direct_offense.max(hybrid_indirect_offense);
            offense_counter = 1.0;
            mobility = 1.0;
        } else if offense > 0.0 {
            offense *= naval_offense_factor(t, candidate, enemy.domain(), ctx, is_indirect);
        }

        let mut role_factor = 1.0;
        let role_coefficient = if ctx.island_mode { t.role_share_factor * t.safe_factor(t.island_role_nudge_multiplier) } else { t.role_share_factor };
        if enemy.domain() == Domain::Air {
            role_factor += role_coefficient * enemy_roles.air_share;
        }
        if enemy.domain() == Domain::Naval {
            role_factor += role_coefficient * enemy_roles.naval_share;
        }
        if is_pure_indirect(enemy) {
            role_factor += t.indirect_role_share_factor * enemy_roles.indirect_share;
        }

        let threat_need = enemy_hp * t.coverage_damage_scale;
        if is_air_threat(enemy) {
            air_need_total += threat_need;
            best_air_damage = best_air_damage.max(damage_against(candidate, enemy_id));
        }

        let mut offense_contribution = 0.0;
        let mut defense_contribution = 0.0;
        let mut raw_defense_contribution = 0.0;
        if is_hybrid {
            let channel_factor = static_indirect_channel_factor(t, candidate_id, ctx);
            let choice = hybrid_matchup_choice(t, hybrid_direct_offense, hybrid_indirect_offense, enemy_hp * threat_factor * role_factor, base_defense, channel_factor);
            offense_contribution = choice.offense;
            raw_defense_contribution = choice.raw_defense;
            defense_contribution = choice.defense;
        } else if offense > 0.0 {
            offense_contribution = enemy_hp * offense * threat_factor * offense_counter * role_factor * mobility;
        }
        offense_contributions.push(offense_contribution);
        if offense_contribution > 0.0 {
            static_threats.push(StaticThreat {
                id: enemy_id,
                coverage_key: enemy.unit_key(),
                need: threat_need,
                coverage_delta: coverage_damage(damage_against(candidate, enemy_id), t.coverage_quality_damage),
                static_contribution: offense_contribution,
                phantom: false,
            });
        }

        if !is_hybrid && base_defense > 0.0 {
            raw_defense_contribution = base_defense;
            defense_contribution = raw_defense_contribution * if is_indirect { t.indirect_defense_factor } else { 1.0 };
        }
        defense_contributions.push(defense_contribution);
        raw_defense_contributions.push(raw_defense_contribution);
    }

    // Phantoms prevent the current roster from hiding an affordable counter-buy.
    let phantoms = ctx.phantom_threats;
    let phantom_weight = t.phantom_retal_weight;
    let phantom_offense_weight = t.phantom_offense_weight;
    if (phantom_weight > 0.0 || phantom_offense_weight > 0.0) && !phantoms.is_empty() {
        let mut phantom_worst = 0.0f64;
        let mut phantom_discounted_worst = 0.0f64;
        let mut phantom_best = 0.0f64;
        for phantom in phantoms {
            let phantom_value = strategic_value(phantom);
            let mut phantom_threat = phantom_value.max(t.threat_value_floor) / t.cost_scale;
            if phantom.can_capture && phantom_value <= t.cheap_capper_max_cost {
                phantom_threat *= t.cap_threat_multiplier;
            }
            let phantom_defense = enemy_channel_defense(t, phantom, candidate_id, PHANTOM_RETAL_HP, phantom_threat, 1.0, is_tank);
            let mut choice = HybridChoice { indirect: false, offense: 0.0, raw_defense: phantom_defense, defense: phantom_defense };
            let mut phantom_offense_value = 0.0;
            if !phantom.is_transporter {
                let direct_offense = phantom_damage_taken(phantom, candidate, false);
                let indirect_offense = phantom_damage_taken(phantom, candidate, true);
                if is_hybrid {
                    let direct_value = hybrid_channel_offense(t, candidate, phantom, direct_offense, false, candidate_value / phantom_value, ctx);
                    let indirect_value = hybrid_channel_offense(t, candidate, phantom, indirect_offense, true, candidate_value / phantom_value, ctx);
                    choice = hybrid_matchup_choice(
                        t,
                        direct_value,
                        indirect_value,
                        PHANTOM_RETAL_HP * phantom_threat,
                        enemy_channel_defense(t, phantom, candidate_id, PHANTOM_RETAL_HP, phantom_threat, 1.0, is_tank),
                        static_indirect_channel_factor(t, candidate_id, ctx),
                    );
                    phantom_offense_value = choice.offense;
                } else {
                    let phantom_offense = if is_indirect { indirect_offense } else { direct_offense };
                    phantom_offense_value = phantom_offense
                        * offense_counter_factor(t, phantom_offense, candidate_value / phantom_value)
                        * naval_offense_factor(t, candidate, phantom.domain, ctx, is_indirect)
                        * offense_mobility_factor(t, is_indirect, candidate_movement, phantom.movement.max(0.0));
                }
            }
            let phantom_contribution;
            if is_hybrid {
                phantom_worst = phantom_worst.max(choice.raw_defense);
                phantom_discounted_worst = phantom_discounted_worst.max(choice.defense);
                phantom_contribution = phantom_offense_value;
            } else {
                phantom_worst = phantom_worst.max(phantom_defense);
                phantom_discounted_worst = phantom_discounted_worst.max(phantom_defense * if is_indirect { t.indirect_defense_factor } else { 1.0 });
                phantom_contribution = PHANTOM_RETAL_HP * phantom_threat * phantom_offense_value;
            }
            phantom_best = phantom_best.max(phantom_contribution);
            if phantom_contribution > 0.0 {
                static_threats.push(StaticThreat {
                    id: phantom.id,
                    coverage_key: phantom.unit_key(),
                    need: PHANTOM_RETAL_HP * t.coverage_damage_scale,
                    coverage_delta: coverage_damage(phantom_all_damage_taken(phantom, candidate), t.coverage_quality_damage),
                    static_contribution: phantom_contribution * phantom_offense_weight,
                    phantom: true,
                });
            }
        }
        if phantom_weight > 0.0 && phantom_worst > 0.0 {
            raw_defense_contributions.push(phantom_worst * phantom_weight);
            defense_contributions.push(phantom_discounted_worst * phantom_weight);
        }
        if phantom_offense_weight > 0.0 && phantom_best > 0.0 {
            offense_contributions.push(phantom_best * phantom_offense_weight);
        }
    }

    let offense_score = sum_top_n(&offense_contributions, &t.top_n_weights);
    let defense_score = sum_top_n(&defense_contributions, &t.top_n_weights);
    let raw_defense_score = sum_top_n(&raw_defense_contributions, &t.top_n_weights);
    let discounted_score = offense_score - defense_score;
    let mut score = if discounted_score > 0.0 { discounted_score } else { offense_score - raw_defense_score };
    let indirect_range_delta = ctx.indirect_range_deltas[candidate_id as usize];
    if is_indirect && indirect_range_delta < 1.0 {
        score = t.flip_factor(score, t.indirect_tax);
    } else if is_indirect {
        score = t.flip_factor(score, t.indirect_specialist_bonus);
    }
    if is_tank {
        score = t.flip_factor(score, t.tank_bonus);
    }
    if is_aa_specialist(t, candidate) && enemy_roles.attack_air_share <= 0.0 && !ctx.phantom_air_present {
        score = t.flip_factor(score, t.aa_no_air_discount);
    }
    if ctx.island_mode {
        let domain = candidate.domain();
        if domain == Domain::Ground && !candidate.can_capture() && !candidate.is_transporter() {
            score = t.flip_factor(score, if is_tank { t.island_ground_tank_penalty } else { t.island_ground_support_penalty });
        } else if domain == Domain::Naval && !candidate.is_transporter() {
            score = t.flip_factor(score, t.island_naval_bonus);
        } else if domain == Domain::Air && !candidate.is_transporter() {
            score = t.flip_factor(score, t.island_air_bonus);
        }
    }
    StaticEvaluation {
        base_combat_score: finite_number(score, 0.0),
        threat_profile: static_threats,
        air_coverage_delta: t.coverage_damage_scale.min(coverage_damage(best_air_damage, t.coverage_quality_damage)),
        air_need: air_need_total,
    }
}

/// `_legacyThreatCoverage(context, threat)`: the coverage already fielded against the threat.
pub fn legacy_threat_coverage(ctx: &ScoreContext, threat: &StaticThreat) -> f64 {
    let table = if threat.phantom { ctx.phantom_coverage } else { ctx.own_coverage };
    table.get(&threat.coverage_key).copied().unwrap_or(0.0)
}

/// `_legacyCoverageFactor(evaluation, candidateValue, context)`: the coverage gap factor of the
/// strongest `TOP_N_WEIGHTS.length` threats (ties by key), averaged by contribution; 1 without
/// any.
pub fn legacy_coverage_factor(t: &Tunables, evaluation: &StaticEvaluation, candidate_value: f64, ctx: &ScoreContext) -> f64 {
    let mut threats: Vec<&StaticThreat> = evaluation.threat_profile.iter().collect();
    threats.sort_by(|l, r| {
        if l.static_contribution != r.static_contribution {
            return r.static_contribution.partial_cmp(&l.static_contribution).unwrap_or(core::cmp::Ordering::Equal);
        }
        threat_key_cmp(l.id, r.id)
    });
    let mut total_weight = 0.0;
    let mut weighted_factor = 0.0;
    for threat in threats.iter().take(t.top_n_weights.len()) {
        let weight = threat.static_contribution.max(0.0);
        total_weight += weight;
        weighted_factor += weight * coverage_gap_factor(t, legacy_threat_coverage(ctx, threat), threat.need, candidate_value);
    }
    if total_weight > 0.0 { weighted_factor / total_weight } else { 1.0 }
}

/// `_legacyDynamicCombatScore(candidate, evaluation, context)`: the static score with what
/// depends on the fielded army, each through `_flipFactor`: the coverage factor, intrinsic
/// mobility (air movement times `MOBILITY_AIR_REACH_BONUS`), the anti-air coverage boost; for an
/// island ground carrier `ISLAND_TANK_FERRY_DEMAND_BOOST` while tanks outnumber ferry capacity and
/// `ISLAND_TRANSPORT_DIVERSITY ^ ownCount`, and nothing else; otherwise
/// `UNIT_DIVERSITY_FACTOR ^ ownCount`, then for an owned pure indirect without a range bonus the
/// stack penalty and the saturation deduction.
pub fn legacy_dynamic_combat_score<C: UnitView + ?Sized>(t: &Tunables, candidate: &C, evaluation: &StaticEvaluation, ctx: &ScoreContext) -> f64 {
    let candidate_id = candidate.id();
    let candidate_value = strategic_value(candidate);
    let own = own_count(ctx, candidate_id);
    let mut score = t.flip_factor(evaluation.base_combat_score, legacy_coverage_factor(t, evaluation, candidate_value, ctx));
    let mut movement = candidate.movement().max(0.0);
    if candidate.domain() == Domain::Air {
        movement *= t.mobility_air_reach_bonus;
    }
    score = t.flip_factor(score, intrinsic_mobility_factor(t, movement, ctx.mobility_reference));
    if is_aa_specialist(t, candidate) && evaluation.air_need > 0.0 {
        let shortfall = clamp(1.0 - ctx.own_air_coverage.max(0.0) / evaluation.air_need, 0.0, 1.0);
        if shortfall > 0.0 {
            let air_share = AA_SHARE_FLOOR.max(ctx.threat_profile.map_or(0.0, |p| p.attack_air_share));
            score = t.flip_factor(score, t.aa_coverage_boost_max.min(1.0 + t.aa_coverage_urgency * shortfall / air_share));
        }
    }
    if ctx.island_mode && candidate.is_transporter() && read_flag(ctx.ground_carriers, candidate_id) {
        let ferry = ctx.tank_ferry_stats;
        if is_tank_capable_transport(candidate) && ferry.tanks > ferry.capacity {
            score = t.flip_factor(score, t.island_tank_ferry_demand_boost);
        }
        if own > 0.0 {
            score = t.flip_factor(score, pow(t.island_transport_diversity, own));
        }
        return finite_number(score, 0.0);
    }
    if own > 0.0 {
        score = t.flip_factor(score, pow(t.unit_diversity_factor, own));
    }
    let range_delta = ctx.indirect_range_deltas[candidate_id as usize];
    if is_pure_indirect(candidate) && range_delta < 1.0 && own > 0.0 {
        score = t.flip_factor(score, pow(t.indirect_stack_penalty, own));
        // Deduct saturation so indirect scores can fall below negative alternatives.
        let surplus_copies = own - t.indirect_saturation_free_count;
        if surplus_copies > 0.0 {
            score -= t.indirect_saturation_cost_weight * surplus_copies * (candidate_value / t.cost_scale).max(1.0);
        }
    }
    finite_number(score, 0.0)
}

/// `_scoreUnitAgainstEnemies(candidate, enemyComposition, context)`: since TheMasterCreed's
/// 047e10cd, `_legacyDynamicCombatScore` of `_evaluateStaticCombat`.
pub fn score_unit_against_enemies<C: UnitView + ?Sized, E: UnitView>(t: &Tunables, candidate: &C, enemies: &[E], ctx: &ScoreContext) -> f64 {
    let evaluation = evaluate_static_combat(t, candidate, enemies, ctx);
    legacy_dynamic_combat_score(t, candidate, &evaluation, ctx)
}

/// `_normalizeWeights`: turns raw weights into whole numbers summing to at most
/// `_randomWeightLimit` (with every positive weight at least 1).
///
/// Infinite positive weights read as `Number.MAX_VALUE`; NaN, infinite negative and negative ones
/// as 0 and count as invalid. With no positive weight: all-zero weights (total 0) unless every
/// weight was invalid, in which case rank weights `n, n-1, ..., 1` are normalized instead. Else
/// each positive weight gets 1 plus `floor(relative * bonusBudget / relativeTotal)` of the
/// `limit - positiveCount` bonus budget, taken in order and capped by what is left, where
/// `relative` is the weight over the largest.
pub fn normalize_weights(t: &Tunables, raw_weights: &[f64]) -> NormalizedWeights {
    let length = raw_weights.len();
    if length == 0 || length > t.candidate_limit() {
        return NormalizedWeights::default();
    }
    let mut sanitized: Vec<f64> = Vec::with_capacity(length);
    let mut largest = 0.0f64;
    let mut positive_count = 0usize;
    let mut invalid_count = 0usize;
    for &raw in raw_weights {
        let mut value = raw;
        if raw > 0.0 && !raw.is_finite() {
            value = f64::MAX;
        } else if !raw.is_finite() || raw < 0.0 {
            value = 0.0;
            invalid_count += 1;
        }
        sanitized.push(value);
        if value > 0.0 {
            positive_count += 1;
            largest = largest.max(value);
        }
    }
    if positive_count == 0 {
        if invalid_count != length {
            // Every weight here is 0.
            return NormalizedWeights { weights: alloc::vec![0; length], total: 0 };
        }
        let rank_fallback: Vec<f64> = (0..length).map(|i| (length - i) as f64).collect();
        return normalize_weights(t, &rank_fallback);
    }
    let mut relative_total = 0.0;
    let mut relative: Vec<f64> = Vec::with_capacity(length);
    for &s in &sanitized {
        let r = if s > 0.0 { s / largest } else { 0.0 };
        relative.push(r);
        relative_total += r;
    }
    let weight_limit = (positive_count as f64).max(t.random_weight_limit());
    let bonus_budget = weight_limit - positive_count as f64;
    let mut remaining_bonus = bonus_budget;
    let mut weights: Vec<u64> = Vec::with_capacity(length);
    let mut total: u64 = 0;
    for &r in &relative {
        let mut weight = 0u64;
        if r > 0.0 {
            let mut bonus = floor(r * bonus_budget / relative_total);
            bonus = bonus.min(remaining_bonus);
            remaining_bonus -= bonus;
            weight = 1 + bonus as u64;
        }
        weights.push(weight);
        total += weight;
    }
    NormalizedWeights { weights, total }
}

/// `_costWeights`: `max(1, floor(value ^ COST_WEIGHT_EXPONENT))`, normalized.
pub fn cost_weights<C: UnitView + ?Sized>(t: &Tunables, candidates: &[&C]) -> NormalizedWeights {
    if candidates.len() > t.candidate_limit() {
        return NormalizedWeights::default();
    }
    let raw: Vec<f64> = candidates.iter().map(|c| floor(pow(strategic_value(*c), t.cost_weight_exponent)).max(1.0)).collect();
    normalize_weights(t, &raw)
}

/// `_inverseCostWeights(candidates, turn)`: the capper draw. The cheapest candidate (first of
/// equals) gets the bias share: `CHEAPEST_CAPPER_BIAS_TIGHT` before `CHEAPEST_CAPPER_TURN_GATE`,
/// after it interpolated by pool size (TIGHT at or below `CAPPER_POOL_NARROW`, BROAD at
/// `CAPPER_POOL_WIDE`, FLOOD from `CAPPER_POOL_VERY_WIDE`), floored to whole percents. The others
/// split the rest equally, each keeping `clamp(usefulness ^ CAPPER_VARIETY_MOVE_WEIGHT,
/// CAPPER_VARIETY_MIN_SHARE, 1)` of its share, usefulness being its movement per cost over the
/// cheapest's (cost alone if the cheapest has no movement); the shed share goes to the cheapest.
pub fn inverse_cost_weights<C: UnitView + ?Sized>(t: &Tunables, candidates: &[&C], turn: f64) -> NormalizedWeights {
    let length = candidates.len();
    if length > t.candidate_limit() || length == 0 {
        return NormalizedWeights::default();
    }
    if length == 1 {
        return normalize_weights(t, &[1.0]);
    }
    let mut cheapest_index = 0;
    for index in 1..length {
        if strategic_value(candidates[index]) < strategic_value(candidates[cheapest_index]) {
            cheapest_index = index;
        }
    }

    let current_turn = floor(finite_number(turn, 1.0)).max(1.0);
    let n = length as f64;
    let mut bias = t.cheapest_capper_bias_tight;
    if current_turn >= t.cheapest_capper_turn_gate {
        if n >= t.capper_pool_very_wide {
            bias = t.cheapest_capper_bias_flood;
        } else if n >= t.capper_pool_wide {
            let span = t.capper_pool_very_wide - t.capper_pool_wide;
            let progress = (n - t.capper_pool_wide) / span;
            bias = t.cheapest_capper_bias_broad - progress * (t.cheapest_capper_bias_broad - t.cheapest_capper_bias_flood);
        } else if n > t.capper_pool_narrow {
            let span = t.capper_pool_wide - t.capper_pool_narrow;
            let progress = (n - t.capper_pool_narrow) / span;
            bias = t.cheapest_capper_bias_tight - progress * (t.cheapest_capper_bias_tight - t.cheapest_capper_bias_broad);
        }
    }
    bias = clamp(bias, 0.0, 1.0);
    bias = floor(bias * t.percent_max) / t.percent_max;
    // Return shed variety weight to the cheapest capper so the draw never loses weight.
    let other_weight = (1.0 - bias) / (n - 1.0);
    let cheapest = candidates[cheapest_index];
    let cheapest_movement = cheapest.movement().max(0.0);
    let cheapest_cost = strategic_value(cheapest).max(1.0);
    let mut raw = alloc::vec![0.0; length];
    let mut shed = 0.0;
    for (index, other) in candidates.iter().enumerate() {
        if index == cheapest_index {
            continue;
        }
        let other_movement = other.movement().max(0.0);
        let other_cost = strategic_value(*other).max(1.0);
        // Missing cheapest movement falls back from reach per cost to pure cost.
        let usefulness = if cheapest_movement > 0.0 { (other_movement * cheapest_cost) / (other_cost * cheapest_movement) } else { cheapest_cost / other_cost };
        let keep = clamp(pow(usefulness, t.capper_variety_move_weight), t.capper_variety_min_share, 1.0);
        let share = other_weight * keep;
        shed += other_weight - share;
        raw[index] = share;
    }
    raw[cheapest_index] = bias + shed;
    normalize_weights(t, &raw)
}

/// `_netDamageWeights`: the combat draw. Without enemies or phantoms, `_costWeights`. Else sets
/// the context's `mobilityReference` to the candidates' median movement, scores each candidate,
/// and weights a positive score by `max(1, floor(efficiency ^ SCORE_EFFICIENCY_EXPONENT *
/// valueUnits ^ SCORE_VALUE_EXPONENT)) * (floor(n ^ SCORE_EFFICIENCY_EXPONENT) + 1)` (efficiency =
/// score per `COST_SCALE` of value, value units at least 1), a non-positive one by
/// `floor((n - rank) ^ SCORE_EFFICIENCY_EXPONENT)` (rank by score, high first, ties by index), at
/// least 1; then the temperature step `max(1, floor(w ^ (1 / TEMPERATURE)))` unless 1/T is within
/// `TEMPERATURE_EPSILON` of 1; normalized.
pub fn net_damage_weights<C: UnitView + ?Sized, E: UnitView>(t: &Tunables, candidates: &[&C], enemies: &[E], ctx: &mut ScoreContext) -> NormalizedWeights {
    if !has_valid_composition(enemies) && ctx.phantom_threats.is_empty() {
        return cost_weights(t, candidates);
    }
    let length = candidates.len();
    if length > t.candidate_limit() {
        return NormalizedWeights::default();
    }
    // Share one roster-relative movement reference across this scoring pass.
    ctx.mobility_reference = median_movement(candidates);
    // Scored plan candidates carry their order score (TheMasterCreed's 047e10cd).
    let scores: Vec<f64> = candidates.iter().map(|c| c.order_score().unwrap_or_else(|| score_unit_against_enemies(t, *c, enemies, ctx))).collect();

    let mut indexed: Vec<(usize, f64)> = scores.iter().copied().enumerate().collect();
    indexed.sort_by(|l, r| {
        if r.1 == l.1 {
            return l.0.cmp(&r.0);
        }
        r.1.partial_cmp(&l.1).unwrap_or(core::cmp::Ordering::Equal)
    });
    let mut ranks = alloc::vec![0usize; length];
    for (sorted_index, &(index, _)) in indexed.iter().enumerate() {
        ranks[index] = sorted_index;
    }

    let temperature = clamp(t.temperature, t.temperature_min, t.temperature_max);
    let inverse_temperature = 1.0 / temperature;
    let apply_temperature = (inverse_temperature - 1.0).abs() > t.temperature_epsilon;
    // Distinct nonpositive ranks preserve the least-bad fallback order.
    let rank_ceiling = floor(pow(length as f64, t.score_efficiency_exponent)) + 1.0;
    let mut raw: Vec<f64> = Vec::with_capacity(length);
    for (index, candidate) in candidates.iter().enumerate() {
        let mut w;
        if scores[index] > 0.0 {
            let value_units = (strategic_value(*candidate) / t.cost_scale).max(1.0);
            let efficiency = scores[index] / value_units;
            w = floor(pow(efficiency, t.score_efficiency_exponent) * pow(value_units, t.score_value_exponent)).max(1.0) * rank_ceiling;
        } else {
            let rank_score = (length - ranks[index]) as f64;
            w = floor(pow(rank_score, t.score_efficiency_exponent));
        }
        w = w.max(1.0);
        if apply_temperature {
            w = floor(pow(w, inverse_temperature)).max(1.0);
        }
        raw.push(w);
    }
    normalize_weights(t, &raw)
}

/// `_pickWeightedIndex(normalized, roll)`: the index whose cumulative weight first exceeds the
/// roll (floored, clamped to 0..total-1); the last positive weight's index if none does. `None`
/// (upstream's -1) when the weights are empty, too many, or their total is 0, above
/// `max(n, _randomWeightLimit)` or not their sum.
pub fn pick_weighted_index(t: &Tunables, normalized: &NormalizedWeights, roll: f64) -> Option<usize> {
    let length = normalized.weights.len();
    let total = normalized.total;
    let maximum_total = (length as f64).max(t.random_weight_limit());
    if length == 0 || length > t.candidate_limit() || total == 0 || total as f64 > maximum_total {
        return None;
    }
    let verified: u64 = normalized.weights.iter().sum();
    if verified != total {
        return None;
    }
    let bounded = clamp(floor(finite_number(roll, 0.0)), 0.0, (total - 1) as f64) as u64;
    let mut accumulated = 0u64;
    let mut last_positive = None;
    for (index, &weight) in normalized.weights.iter().enumerate() {
        if weight > 0 {
            last_positive = Some(index);
        }
        accumulated += weight;
        if bounded < accumulated {
            return Some(index);
        }
    }
    last_positive
}
