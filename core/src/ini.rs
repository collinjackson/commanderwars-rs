//! The Normal AI's weights: Commander Wars' `resources/aidata/normal/normal.ini` (Robosturm,
//! LGPL-3.0, at 3205ace), carried unchanged in `data/normal.ini` and read here. Keys the file
//! leaves out take the defaults from `NormalAi::NormalAi`'s table in `ai/normalai.cpp`.
//! The Counterpoint profile reads `data/counterpoint.ini` (upstream's
//! `resources/aidata/normal/counterpoint.ini`, unchanged) over it, as `NormalAi::onGameStart`
//! loads it after normal.ini: only the keys it contains change.

const NORMAL_INI: &str = include_str!("../data/normal.ini");
const COUNTERPOINT_INI: &str = include_str!("../data/counterpoint.ini");

/// The weights the port reads, by upstream's names.
#[derive(Clone, Debug)]
pub struct Weights {
    // General
    pub min_movement_damage: f32,
    pub min_attack_funds: f32,
    pub min_suicide_damage: f32,
    pub own_unit_value: f32,
    pub building_value: f32,
    pub not_attackable_damage: f32,
    pub direct_indirect_ratio: f32,
    pub min_same_island_distance: f32,
    pub slow_unit_speed: f32,
    pub enemy_prune_range: f32,
    // Repairing
    pub min_unit_health: f32,
    pub max_unit_health: f32,
    pub fuel_resupply: f32,
    pub ammo_resupply: f32,
    // Moving
    pub locked_unit_hp: f32,
    pub no_move_attack_hp: f32,
    pub min_terrain_damage: f32,
    pub influence_unit_range: f32,
    // Attacking
    pub own_indirect_attack_value: f32,
    pub enemy_kill_bonus: f32,
    pub enemy_indirect_bonus: f32,
    pub anti_capture_hq_bonus: f32,
    pub anti_capture_bonus: f32,
    pub anti_capture_bonus_score_reduction: f32,
    pub anti_capture_bonus_score_divider: f32,
    pub enemy_counter_damage_multiplier: f32,
    pub enemy_unit_count_damage_reduction_multiplier: f32,
    pub own_prodction_malus: f32,
    pub support_damage_bonus: f32,
    pub influence_ignore_value: f32,
    pub influence_multiplier: f32,
    pub min_hp_damage: f32,
    // Production
    pub cheap_unit_value: f32,
    pub own_building_prune_range: f32,
}

fn lookup(file: &str, name: &str) -> Option<f32> {
    for line in file.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == name {
                return v.trim().parse().ok();
            }
        }
    }
    None
}

impl Weights {
    /// normal.ini, with upstream's defaults for keys it doesn't set.
    pub fn normal() -> Weights {
        Self::read(&[NORMAL_INI])
    }

    /// The Counterpoint profile: normal.ini, then counterpoint.ini over it.
    pub fn counterpoint() -> Weights {
        Self::read(&[NORMAL_INI, COUNTERPOINT_INI])
    }

    /// `files` in load order: a key takes the last file's value that sets it.
    fn read(files: &[&str]) -> Weights {
        let g = |name: &str, default: f32| files.iter().rev().find_map(|f| lookup(f, name)).unwrap_or(default);
        Weights {
            min_movement_damage: g("MinMovementDamage", 0.3),
            min_attack_funds: g("MinAttackFunds", 0.0),
            min_suicide_damage: g("MinSuicideDamage", 0.75),
            own_unit_value: g("OwnUnitValue", 2.0),
            building_value: g("BuildingValue", 1.0),
            not_attackable_damage: g("NotAttackableDamage", 25.0),
            direct_indirect_ratio: g("DirectIndirectRatio", 5.0),
            min_same_island_distance: g("MinSameIslandDistance", 3.0),
            slow_unit_speed: g("SlowUnitSpeed", 2.0),
            enemy_prune_range: g("EnemyPruneRange", 3.0),
            min_unit_health: g("MinUnitHealth", 3.0),
            max_unit_health: g("MaxUnitHealth", 7.0),
            fuel_resupply: g("FuelResupply", 0.33),
            ammo_resupply: g("AmmoResupply", 0.25),
            locked_unit_hp: g("LockedUnitHp", 4.0),
            no_move_attack_hp: g("NoMoveAttackHp", 3.5),
            min_terrain_damage: g("MinTerrainDamage", 20.0),
            influence_unit_range: g("InfluenceUnitRange", 1.75),
            own_indirect_attack_value: g("OwnIndirectAttackValue", 2.0),
            enemy_kill_bonus: g("EnemyKillBonus", 2.0),
            enemy_indirect_bonus: g("EnemyIndirectBonus", 3.0),
            anti_capture_hq_bonus: g("AntiCaptureHqBonus", 50.0),
            anti_capture_bonus: g("AntiCaptureBonus", 21.0),
            anti_capture_bonus_score_reduction: g("AntiCaptureBonusScoreReduction", 6.0),
            anti_capture_bonus_score_divider: g("AntiCaptureBonusScoreDivider", 2.0),
            enemy_counter_damage_multiplier: g("EnemyCounterDamageMultiplier", 10.0),
            enemy_unit_count_damage_reduction_multiplier: g("EnemyUnitCountDamageReductionMultiplier", 0.5),
            own_prodction_malus: g("OwnProdctionMalus", 5000.0),
            support_damage_bonus: g("SupportDamageBonus", 1.0),
            influence_ignore_value: g("InfluenceIgnoreValue", 0.2),
            influence_multiplier: g("InfluenceMultiplier", 2.0),
            min_hp_damage: g("MinHpDamage", -2.0),
            cheap_unit_value: g("CheapUnitValue", 3000.0),
            own_building_prune_range: g("OwnBuildingPruneRange", 10.0),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_normal_ini() {
        let w = super::Weights::normal();
        assert_eq!(w.min_movement_damage, 0.15);
        assert_eq!(w.influence_unit_range, 2.25);
        assert_eq!(w.enemy_unit_count_damage_reduction_multiplier, 6.0);
        assert_eq!(w.min_hp_damage, -2.0);
        assert_eq!(w.cheap_unit_value, 1200.0);
        // not in the file: upstream's default
        assert_eq!(w.own_building_prune_range, 10.0);
    }

    #[test]
    fn counterpoint_ini_overlays_normal_ini() {
        let n = super::Weights::normal();
        let w = super::Weights::counterpoint();
        assert_eq!(w.min_movement_damage, 0.25);
        assert_eq!(w.not_attackable_damage, 20.0);
        assert_eq!(w.enemy_prune_range, 5.0);
        assert_eq!(w.influence_unit_range, 2.5);
        assert_eq!(w.own_indirect_attack_value, 5.0);
        assert_eq!(w.enemy_kill_bonus, 1.4);
        assert_eq!(w.enemy_counter_damage_multiplier, 7.0);
        assert_eq!(w.support_damage_bonus, 1.0);
        assert_eq!(w.influence_multiplier, 0.6);
        // the rest keeps normal.ini's values
        assert_eq!(w.min_hp_damage, n.min_hp_damage);
        assert_eq!(w.cheap_unit_value, n.cheap_unit_value);
        assert_eq!(w.enemy_unit_count_damage_reduction_multiplier, n.enemy_unit_count_damage_reduction_multiplier);
    }
}
