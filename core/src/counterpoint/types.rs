//! The data Counterpoint passes around, as Rust types: unit snapshots, composition entries,
//! production candidates and plans, damage profiles, and the planning and scoring contexts.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js, LGPL-3.0, upstream 3205ace).
//!
//! Upstream's objects are plain JavaScript objects keyed by unit id strings (`"#" + id`). Here a
//! unit id is libaw's `UnitType`, and an id-keyed table is an array over every unit type
//! ([`UnitTable`], [`UnitFlags`]): a key upstream never wrote reads as 0 or false, which is what
//! upstream's `_readUnitNumber(map, id, 0)` and `_readFlag` answer for a missing key. Fields
//! upstream leaves undefined on some objects are `Option`s, so the classifiers can take the same
//! fallbacks upstream takes.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::{tables, MoveType, UnitType};
use libaw::PlayerId;

/// A number per unit type, 0 where upstream's object has no key.
pub type UnitTable = [f64; UnitType::COUNT];
/// A flag per unit type, false where upstream's object has no key.
pub type UnitFlags = [bool; UnitType::COUNT];

pub const ZERO_TABLE: UnitTable = [0.0; UnitType::COUNT];
pub const NO_FLAGS: UnitFlags = [false; UnitType::COUNT];

/// Upstream's `DOMAIN_*` strings, from `_domainFromUnitType`. `Unknown` is upstream's `""`: a
/// candidate before enrichment, or a unit type with no domain policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Domain {
    #[default]
    Unknown,
    Ground,
    Air,
    Naval,
    Hover,
}

impl Domain {
    /// `_domainFromUnitType(unit.getUnitType())` for an AWBW unit: air units are air, ships and
    /// Landers and Black Boats (libaw's sea and lander movement) naval, the rest ground (Commander
    /// Wars' `UnitType_Ground` and `UnitType_Infantry`). AWBW has no hovercraft, so `Hover` never
    /// comes up.
    pub fn of(kind: UnitType) -> Domain {
        match tables().unit(kind).move_type {
            MoveType::A => Domain::Air,
            MoveType::S | MoveType::L => Domain::Naval,
            _ => Domain::Ground,
        }
    }
}

/// Per-domain flags (upstream's `{ ground, air, naval, hover }` objects).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DomainFlags {
    pub ground: bool,
    pub air: bool,
    pub naval: bool,
    pub hover: bool,
}

impl DomainFlags {
    pub fn get(&self, d: Domain) -> bool {
        match d {
            Domain::Ground => self.ground,
            Domain::Air => self.air,
            Domain::Naval => self.naval,
            Domain::Hover => self.hover,
            Domain::Unknown => false,
        }
    }

    pub fn set(&mut self, d: Domain, v: bool) {
        match d {
            Domain::Ground => self.ground = v,
            Domain::Air => self.air = v,
            Domain::Naval => self.naval = v,
            Domain::Hover => self.hover = v,
            Domain::Unknown => {}
        }
    }
}

/// Commander Wars' `Unit::getBaseMinRange` / `getBaseMaxRange` for an AWBW unit type: libaw's
/// range, except that unarmed units (libaw's range 0..0) have range 1..1, as every Commander Wars
/// unit script without a weapon sets (`apc.js`, `black_bomb.js`, ...).
pub fn base_range(kind: UnitType) -> (f64, f64) {
    let r = tables().unit(kind).range;
    if r[1] == 0 {
        (1.0, 1.0)
    } else {
        (r[0] as f64, r[1] as f64)
    }
}

/// `SimpleProductionSystem::getCounterpointBaseDamage(attackerId, defenderId)`, which upstream
/// answers with `Unit::getBaseDamage`: the better of the attacker's two weapons' base damage
/// against the defender, -1 with no weapon that can hit it, ammo not considered. Here it is
/// libaw's base damage chart (AWBW's chart holds one value per pair, the weapon AWBW uses),
/// -1 where the chart has none. Every caller clamps the result at 0.
pub fn counterpoint_base_damage(attacker: UnitType, defender: UnitType) -> f64 {
    tables().base_damage(attacker, defender).map_or(-1.0, |d| d as f64)
}

/// What upstream's `_unitKey` / `_sampleCompositionKey` strings identify, as a value.
///
/// Upstream's keys: a composition entry's `compositionKey`; else `ownerId + ":" + id` for a unit
/// snapshot with an owner; else the id. `_sampleCompositionKey` appends `"@" + weaponProfileKey`,
/// and for a unit with neither owner nor composition key `"@" + strategicValue` before it. The
/// weapon profile key is fixed per unit type for AWBW's units, so it adds nothing here and is
/// left out. Keys are only ever compared with keys made the same way (coverage tables are
/// written and read with the enemy entry's key, phantom coverage with the phantom's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitKey {
    pub owner: Option<PlayerId>,
    pub kind: UnitType,
    /// The strategic value, in `_sampleCompositionKey`'s ownerless form only.
    pub value: Option<i64>,
}

/// The three damage tables of `_damageProfile` (percent base damage against each defender id the
/// profile was asked about; 0 for any other id).
#[derive(Clone, Debug, PartialEq)]
pub struct DamageMaps {
    /// `damageById`: the better of the two channels.
    pub all: UnitTable,
    /// `directDamageById`.
    pub direct: UnitTable,
    /// `indirectDamageById`.
    pub indirect: UnitTable,
}

impl Default for DamageMaps {
    fn default() -> Self {
        DamageMaps { all: ZERO_TABLE, direct: ZERO_TABLE, indirect: ZERO_TABLE }
    }
}

/// `_damageProfile`'s result (and `_legacyDamageProfile`'s). Stage B builds it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct DamageProfile {
    pub maps: DamageMaps,
    pub has_direct_channel: bool,
    pub has_indirect_channel: bool,
}

/// Upstream's unit snapshot (`_snapshotUnit`, plus `hp` and `ownerId` from `_snapshotCollection`
/// and the `*DamageTakenById` tables `_phantomThreats` adds). Also stands for the bare cargo
/// object `_transportCanCarryTank` builds, which has no damage profile and no flags: leave those
/// `None`.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitSnapshot {
    pub id: UnitType,
    /// `max(1, strategicValue)`: base cost for own units, `getUnitCosts` for enemy units, the
    /// transaction cost for candidates and phantoms.
    pub strategic_value: f64,
    pub domain: Domain,
    /// `getBaseMovementPoints`.
    pub movement: f64,
    /// `getBaseMinRange` / `getBaseMaxRange` (see [`base_range`]).
    pub min_range: f64,
    pub max_range: f64,
    pub can_capture: bool,
    pub is_transporter: bool,
    /// `cargoIds`: the unit types it can load.
    pub cargo_ids: Vec<UnitType>,
    /// `loadingPlace`: cargo slots, 0 for a non-transporter.
    pub loading_place: f64,
    /// `armoredDamage` (`_typicalArmoredDamage`).
    pub armored_damage: Option<f64>,
    /// `maxDamageVsAir` (`_maxDamageAgainstIds` over the air probes).
    pub max_damage_vs_air: Option<f64>,
    /// The damage profile; `None` for a bare cargo object.
    pub profile: Option<DamageProfile>,
    pub has_attack_weapon: Option<bool>,
    pub has_attack_action: Option<bool>,
    pub is_aa_specialist: Option<bool>,
    pub can_transport_tank: bool,
    /// Set by `_snapshotCollection`: `getHp()`, 0..10.
    pub hp: Option<f64>,
    /// Set by `_snapshotCollection` when the unit has an owner.
    pub owner_id: Option<PlayerId>,
    /// Phantom threats only (`_phantomThreats`): damage each candidate deals this unit.
    pub damage_taken_by_id: Option<UnitTable>,
    pub direct_damage_taken_by_id: Option<UnitTable>,
    pub indirect_damage_taken_by_id: Option<UnitTable>,
}

impl UnitSnapshot {
    /// A snapshot with only the id set and every optional field missing, as a starting point.
    pub fn bare(id: UnitType) -> UnitSnapshot {
        UnitSnapshot {
            id,
            strategic_value: 1.0,
            domain: Domain::Unknown,
            movement: 0.0,
            min_range: 1.0,
            max_range: 1.0,
            can_capture: false,
            is_transporter: false,
            cargo_ids: Vec::new(),
            loading_place: 0.0,
            armored_damage: None,
            max_damage_vs_air: None,
            profile: None,
            has_attack_weapon: None,
            has_attack_action: None,
            is_aa_specialist: None,
            can_transport_tank: false,
            hp: None,
            owner_id: None,
            damage_taken_by_id: None,
            direct_damage_taken_by_id: None,
            indirect_damage_taken_by_id: None,
        }
    }
}

/// One entry of `_sampleComposition`: the units sharing a composition key, counted, with their
/// HP fractions summed.
#[derive(Clone, Debug, PartialEq)]
pub struct CompositionEntry {
    pub id: UnitType,
    pub composition_key: UnitKey,
    pub count: f64,
    pub hp_sum: f64,
    pub domain: Domain,
    pub strategic_value: f64,
    pub movement: f64,
    pub min_range: f64,
    pub max_range: f64,
    pub can_capture: bool,
    pub is_transporter: bool,
    pub can_transport_tank: bool,
    pub armored_damage: Option<f64>,
    pub max_damage_vs_air: Option<f64>,
    pub has_attack_weapon: bool,
    pub has_attack_action: bool,
    pub is_aa_specialist: bool,
    pub maps: Option<DamageMaps>,
    pub has_direct_channel: bool,
    pub has_indirect_channel: bool,
}

/// What upstream's helpers read off any unit-like object (snapshot, composition entry, phantom,
/// cargo probe). Each accessor returns what upstream's `_readNumber(unit, key, fallback)` or
/// property test would; the classifiers in `combat` take upstream's fallbacks when a flag is
/// `None`.
pub trait UnitView {
    /// `_unitId`.
    fn id(&self) -> UnitType;
    /// `_unitKey`.
    fn unit_key(&self) -> UnitKey;
    fn domain(&self) -> Domain;
    /// `_readNumber(unit, "strategicValue", 0)`; `_strategicValue` takes max(1, this).
    fn raw_strategic_value(&self) -> f64;
    /// `_readNumber(unit, "movement", 0)`.
    fn movement(&self) -> f64;
    /// `_readNumber(unit, "minRange", 1)`.
    fn min_range(&self) -> f64;
    /// `_readNumber(unit, "maxRange", 1)`.
    fn max_range(&self) -> f64;
    fn can_capture(&self) -> bool;
    fn is_transporter(&self) -> bool;
    fn can_transport_tank(&self) -> bool;
    fn armored_damage(&self) -> Option<f64>;
    fn max_damage_vs_air(&self) -> Option<f64>;
    /// The stored `isAASpecialist`, read only when `maxDamageVsAir` is missing.
    fn aa_specialist_flag(&self) -> Option<bool>;
    fn direct_channel_flag(&self) -> Option<bool>;
    fn indirect_channel_flag(&self) -> Option<bool>;
    fn attack_weapon_flag(&self) -> Option<bool>;
    fn attack_action_flag(&self) -> Option<bool>;
    fn damage_maps(&self) -> Option<&DamageMaps>;
    /// `_readNumber(unit, "hpSum", 0)`.
    fn hp_sum(&self) -> f64 {
        0.0
    }
    /// `_unitHp`: `hp`, else 0.
    fn hp(&self) -> f64 {
        0.0
    }
    /// `cargoIds`.
    fn cargo_ids(&self) -> &[UnitType] {
        &[]
    }
    /// The `*DamageTakenById` tables of a phantom: (all, direct, indirect).
    fn damage_taken(&self) -> (Option<&UnitTable>, Option<&UnitTable>, Option<&UnitTable>) {
        (None, None, None)
    }
    /// `purchaseUtility`, when the object is a plan candidate.
    fn purchase_utility(&self) -> Option<f64> {
        None
    }
}

/// A plan candidate read as a unit, as `_netDamageWeights` reads the candidates handed to it since
/// TheMasterCreed's 047e10cd: its own fields only (no snapshot fields, so no damage tables).
impl UnitView for Candidate {
    fn id(&self) -> UnitType {
        self.id
    }
    fn unit_key(&self) -> UnitKey {
        UnitKey { owner: None, kind: self.id, value: None }
    }
    fn domain(&self) -> Domain {
        self.domain
    }
    fn raw_strategic_value(&self) -> f64 {
        self.strategic_value as f64
    }
    /// Candidates carry no movement since TheMasterCreed's f8855346.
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
        self.can_capture
    }
    fn is_transporter(&self) -> bool {
        self.is_transporter
    }
    fn can_transport_tank(&self) -> bool {
        self.can_transport_tank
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
        None
    }
    fn purchase_utility(&self) -> Option<f64> {
        Some(self.purchase_utility)
    }
}

impl UnitView for UnitSnapshot {
    fn id(&self) -> UnitType {
        self.id
    }
    fn unit_key(&self) -> UnitKey {
        UnitKey { owner: self.owner_id, kind: self.id, value: None }
    }
    fn domain(&self) -> Domain {
        self.domain
    }
    fn raw_strategic_value(&self) -> f64 {
        self.strategic_value
    }
    fn movement(&self) -> f64 {
        self.movement
    }
    fn min_range(&self) -> f64 {
        self.min_range
    }
    fn max_range(&self) -> f64 {
        self.max_range
    }
    fn can_capture(&self) -> bool {
        self.can_capture
    }
    fn is_transporter(&self) -> bool {
        self.is_transporter
    }
    fn can_transport_tank(&self) -> bool {
        self.can_transport_tank
    }
    fn armored_damage(&self) -> Option<f64> {
        self.armored_damage
    }
    fn max_damage_vs_air(&self) -> Option<f64> {
        self.max_damage_vs_air
    }
    fn aa_specialist_flag(&self) -> Option<bool> {
        self.is_aa_specialist
    }
    fn direct_channel_flag(&self) -> Option<bool> {
        self.profile.as_ref().map(|p| p.has_direct_channel)
    }
    fn indirect_channel_flag(&self) -> Option<bool> {
        self.profile.as_ref().map(|p| p.has_indirect_channel)
    }
    fn attack_weapon_flag(&self) -> Option<bool> {
        self.has_attack_weapon
    }
    fn attack_action_flag(&self) -> Option<bool> {
        self.has_attack_action
    }
    fn damage_maps(&self) -> Option<&DamageMaps> {
        self.profile.as_ref().map(|p| &p.maps)
    }
    fn hp(&self) -> f64 {
        self.hp.unwrap_or(0.0)
    }
    fn cargo_ids(&self) -> &[UnitType] {
        &self.cargo_ids
    }
    fn damage_taken(&self) -> (Option<&UnitTable>, Option<&UnitTable>, Option<&UnitTable>) {
        (self.damage_taken_by_id.as_ref(), self.direct_damage_taken_by_id.as_ref(), self.indirect_damage_taken_by_id.as_ref())
    }
}

impl UnitView for CompositionEntry {
    fn id(&self) -> UnitType {
        self.id
    }
    fn unit_key(&self) -> UnitKey {
        self.composition_key
    }
    fn domain(&self) -> Domain {
        self.domain
    }
    fn raw_strategic_value(&self) -> f64 {
        self.strategic_value
    }
    fn movement(&self) -> f64 {
        self.movement
    }
    fn min_range(&self) -> f64 {
        self.min_range
    }
    fn max_range(&self) -> f64 {
        self.max_range
    }
    fn can_capture(&self) -> bool {
        self.can_capture
    }
    fn is_transporter(&self) -> bool {
        self.is_transporter
    }
    fn can_transport_tank(&self) -> bool {
        self.can_transport_tank
    }
    fn armored_damage(&self) -> Option<f64> {
        self.armored_damage
    }
    fn max_damage_vs_air(&self) -> Option<f64> {
        self.max_damage_vs_air
    }
    fn aa_specialist_flag(&self) -> Option<bool> {
        Some(self.is_aa_specialist)
    }
    fn direct_channel_flag(&self) -> Option<bool> {
        Some(self.has_direct_channel)
    }
    fn indirect_channel_flag(&self) -> Option<bool> {
        Some(self.has_indirect_channel)
    }
    fn attack_weapon_flag(&self) -> Option<bool> {
        Some(self.has_attack_weapon)
    }
    fn attack_action_flag(&self) -> Option<bool> {
        Some(self.has_attack_action)
    }
    fn damage_maps(&self) -> Option<&DamageMaps> {
        self.maps.as_ref()
    }
    fn hp_sum(&self) -> f64 {
        self.hp_sum
    }
}

/// `_analyzeEnemyComp`'s result: HP shares of the enemy army.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ThreatProfile {
    pub air_share: f64,
    pub attack_air_share: f64,
    pub naval_share: f64,
    pub indirect_share: f64,
    pub total: f64,
}

/// `_tankFerryStats`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TankFerryStats {
    pub tanks: f64,
    pub tank_trans: f64,
    pub capacity: f64,
}

/// `_countOwnTransporters`: own transporters that carry a buildable ground unit, by domain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransporterCounts {
    pub ground: i64,
    pub air: i64,
    pub naval: i64,
    pub hover: i64,
}

impl TransporterCounts {
    pub fn get(&self, d: Domain) -> i64 {
        match d {
            Domain::Ground => self.ground,
            Domain::Air => self.air,
            Domain::Naval => self.naval,
            Domain::Hover => self.hover,
            Domain::Unknown => 0,
        }
    }
}

/// `_classifyUnit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnitClass {
    pub id: UnitType,
    pub domain: Domain,
    pub can_capture: bool,
    pub is_transporter: bool,
    pub is_indirect: bool,
    pub is_aa_specialist: bool,
    pub is_tank: bool,
    pub can_transport_tank: bool,
}

/// `_mapPlanningContext`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapPlanningContext {
    /// `CoreAI::shareIslandWithEnemy`.
    pub share_island: bool,
    /// `CoreAI::getBuildingCountsOnEnemyIslands`.
    pub enemy_island_buildings: f64,
    /// `_hasGroundVehicle(units)`.
    pub ground_probe: bool,
}

/// `_transportContext`: which transport domains production may consider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransportContext {
    pub ground: bool,
    pub air: bool,
    pub naval: bool,
    pub hover: bool,
}

/// A hull some factory can build (`roster.transports` entries).
#[derive(Clone, Debug, PartialEq)]
pub struct RosterTransport {
    pub id: UnitType,
    pub cost: i64,
    pub domain: Domain,
    pub move_type: MoveType,
    pub cargo_ids: Vec<UnitType>,
    pub x: u16,
    pub y: u16,
    pub key: PlanKey,
}

/// `_productionRoster`'s result: what every own factory can build. Stage B fills it.
#[derive(Clone, Debug, PartialEq)]
pub struct Roster {
    /// `unitIds`, in first-seen order.
    pub unit_ids: Vec<UnitType>,
    pub ground_ids: UnitFlags,
    pub capper_ids: UnitFlags,
    /// `carriers`: transports that carry one of `ground_ids`.
    pub carriers: UnitFlags,
    /// `cheapestCost`, `None` where upstream has no key.
    pub cheapest_cost: [Option<i64>; UnitType::COUNT],
    pub domains: DomainFlags,
    /// `capper`: the cheapest capturer, (id, cost).
    pub capper: Option<(UnitType, i64)>,
    pub homes: Vec<Pos>,
    pub transports: Vec<RosterTransport>,
    pub floor_total: i64,
}

impl Default for Roster {
    fn default() -> Self {
        Roster {
            unit_ids: Vec::new(),
            ground_ids: NO_FLAGS,
            capper_ids: NO_FLAGS,
            carriers: NO_FLAGS,
            cheapest_cost: [None; UnitType::COUNT],
            domains: DomainFlags::default(),
            capper: None,
            homes: Vec::new(),
            transports: Vec::new(),
            floor_total: 0,
        }
    }
}

/// `_ferryContext`'s result. Stage B fills it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FerryContext {
    pub stranded_share: f64,
    pub stranded: i64,
    pub urgent: bool,
    pub measured: bool,
    pub cost: i64,
    pub want: i64,
    pub deliverable: DomainFlags,
    pub needed: DomainFlags,
    /// `plans`: keys of plans whose hull can deliver a stranded capturer.
    pub plans: Vec<PlanKey>,
    /// `unitsByPlan`: per such plan, the hull ids that can.
    pub units_by_plan: BTreeMap<PlanKey, UnitFlags>,
}

/// `_planKey(x, y, actionId)`. Every plan here is `ACTION_BUILD_UNITS` (AWBW has no other
/// production action), so the position is the key; upstream's plan sort (`_sortPlans`: x, then y,
/// then action id) is this key's order.
pub type PlanKey = Pos;

/// Upstream's `ACTION_BUILD_UNITS`, the only production action AWBW has.
pub const ACTION_BUILD_UNITS: &str = "ACTION_BUILD_UNITS";

/// `PHASE_SPECIAL` / `PHASE_ORDINARY`. AWBW has no special production (Black Hole factories,
/// nests), so every plan here is ordinary; the enum is kept so later stages read like upstream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Phase {
    Special,
    #[default]
    Ordinary,
}

/// A production candidate (`_copyProductionCandidates`, enriched by `_enrichPlanCandidates` and
/// scored by `_setCandidateOrderScore`).
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: UnitType,
    /// How many earlier candidates of the plan have the same id.
    pub ordinal: usize,
    /// What the factory charges; -1 when unknown (such candidates start rejected).
    pub transaction_cost: i64,
    /// `max(1, floor(value))`.
    pub strategic_value: i64,
    pub enabled: bool,
    pub domain: Domain,
    pub can_capture: bool,
    pub is_transporter: bool,
    /// `isAASpecialist` (TheMasterCreed's f8855346; `isAA` before).
    pub is_aa_specialist: bool,
    /// `countsTowardAATarget`: `_countsAsAntiAir` of the snapshot.
    pub counts_toward_aa_target: bool,
    pub is_indirect: bool,
    /// `legalIgnoringFunds`: the factory lists it, whatever the treasury (f8855346).
    pub legal_ignoring_funds: bool,
    /// `canTransportTank` (`_isTankCapableTransport` of the snapshot).
    pub can_transport_tank: bool,
    /// `isGroundFerry`: on an island map, a transport that carries a buildable ground unit.
    pub is_ground_ferry: bool,
    /// `ferryCapacity`: a tank ferry's loading places, else 0.
    pub ferry_capacity: f64,
    /// `indirectStacked`: a pure indirect without a range bonus (TheMasterCreed's 681d94ff).
    pub indirect_stacked: bool,
    /// `intrinsicMobilityFactor` against the context's mobility reference.
    pub intrinsic_mobility_factor: f64,
    /// `baseCombatScore`: `_evaluateStaticCombat`'s score, clamped to the planner's value range.
    pub base_combat_score: f64,
    /// `staticDefenseScore`, `staticRawDefenseScore`, `staticCombatFactor`: the static score's
    /// components (f8855346).
    pub static_defense_score: f64,
    pub static_raw_defense_score: f64,
    pub static_combat_factor: f64,
    /// `offenseProfile` (`_compactOffenseProfile`).
    pub offense_profile: Vec<OffenseEntry>,
    /// `coverageProfile` (`_compactCoverageProfile`).
    pub coverage_profile: Vec<CoverageEntry>,
    /// `airCoverageDelta`: what one of these adds to the anti-air coverage.
    pub air_coverage_delta: f64,
    /// `deploymentTurns`, `deploymentKnown`, `deploymentUnreachable`.
    pub deployment_turns: f64,
    pub deployment_known: bool,
    pub deployment_unreachable: bool,
    /// `purchaseUtility` (`_evaluateMarginalPurchase`, 681d94ff).
    pub purchase_utility: f64,
    /// `turnOnePriority`: a capper on day 1 with `TURN1_FORCE_CAPPERS` (TheMasterCreed's e7ace903).
    pub turn_one_priority: bool,
    /// `urgentFerry`: a wanted hull at an urgent ferry dock.
    pub urgent_ferry: bool,
    /// `scoreData`: the snapshot, once enriched.
    pub score_data: Option<UnitSnapshot>,
    /// `planIndex`: its index in the plan's candidates, once enriched.
    pub plan_index: Option<usize>,
}

/// One entry of a candidate's `offenseProfile` (TheMasterCreed's f8855346): a threat (index in
/// the context's static threats), whether a phantom, and the candidate's offensive contribution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OffenseEntry {
    pub threat_index: usize,
    pub phantom: bool,
    pub offensive_contribution: f64,
}

/// One entry of a candidate's `coverageProfile`: a threat (by its index in the context's
/// `staticThreats`), the coverage one unit adds against it, and its share of the candidate's
/// static combat value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverageEntry {
    pub threat_index: usize,
    pub coverage_delta: f64,
    pub static_weight: f64,
}

/// Upstream's comparison of two plan keys as strings (`_planKey`: `x + "," + y + ":" + actionId`,
/// the same action for every plan here).
pub fn plan_key_string_cmp(left: PlanKey, right: PlanKey) -> core::cmp::Ordering {
    let key = |k: PlanKey| alloc::format!("{},{}:", k.0, k.1);
    key(left).as_bytes().cmp(key(right).as_bytes())
}

/// Upstream's comparison of the threat keys `"#" + id` (TheMasterCreed's 681d94ff): by
/// Commander Wars' unit id strings.
pub fn threat_key_cmp(left: UnitType, right: UnitType) -> core::cmp::Ordering {
    super::plans::cw_id(left).cmp(super::plans::cw_id(right))
}

/// One record of `_staticThreatRecords`: a unit type the context's army and phantoms pose as a
/// threat (key `"#" + id`), what it takes to cover it, and the coverage already fielded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StaticThreatRecord {
    pub id: UnitType,
    pub need: f64,
    pub base_coverage: f64,
    pub is_air_threat: bool,
}

/// `_roleCounts`' result: units per role.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoleCounts {
    /// Only the indirect count since TheMasterCreed's f8855346.
    pub indirect: f64,
}

/// `dynamicBaseline` (TheMasterCreed's 681d94ff): the day's fielded army and threats, taken from
/// the day's first planning context.
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicBaseline {
    /// `fieldedCounts`: own units per type, by Commander Wars' id string.
    pub fielded_counts: Vec<(UnitType, f64)>,
    pub fielded_roles: RoleCounts,
    pub threats: Vec<StaticThreatRecord>,
    pub base_air_coverage: f64,
    pub air_need: f64,
    pub attack_air_share: f64,
    /// `tankFerryTanks`, `tankFerryCapacity`: the context's tank ferry stats (f8855346).
    pub tank_ferry_tanks: f64,
    pub tank_ferry_capacity: f64,
}

/// One `{ key, amount }` entry of a plan's `borrowed` list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Borrow {
    pub key: PlanKey,
    pub amount: i64,
}

/// A factory's production plan for the day (`_newPlan`).
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub key: PlanKey,
    pub x: u16,
    pub y: u16,
    pub action_id: &'static str,
    pub phase: Phase,
    pub reserved_budget: i64,
    pub free_only: bool,
    pub has_paid: bool,
    pub has_free: bool,
    pub skipped: bool,
    pub strategic_hold_eligible: bool,
    pub strategic_hold: bool,
    pub forced_build: bool,
    pub random_surplus_funded: bool,
    /// `valueReach`: the allocation's value reach, the most a saving target may cost
    /// (TheMasterCreed's e7ace903).
    pub value_reach: i64,
    pub available: bool,
    pub allow_capper_borrow: bool,
    pub borrowed: Vec<Borrow>,
    pub candidates: Vec<Candidate>,
    /// Candidate indexes in build order.
    pub order: Vec<usize>,
    /// Rejected candidate indexes, in rejection order.
    pub rejected: Vec<usize>,
    /// The selected candidate index; upstream's -1 is `None`.
    pub selected: Option<usize>,
    /// `executed`: the plan's build was confirmed (TheMasterCreed's 16e354f7).
    pub executed: bool,
    pub complete: bool,
    /// `enemyDistance`, set by `_designateStrategicHolders`; `None` while upstream's is undefined.
    pub enemy_distance: Option<i64>,
}

/// `_planningContext`'s result: everything one decision's scoring and budgeting read. Stage B
/// fills it. Upstream also stores `plans` here; the plans live beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanningContext {
    pub roster: Roster,
    /// `groundCarriers` (= `roster.carriers`).
    pub ground_carriers: UnitFlags,
    pub enemy_composition: Vec<CompositionEntry>,
    pub own_composition: Vec<CompositionEntry>,
    pub own_snapshots: Vec<UnitSnapshot>,
    /// `_computeOwnCoverage`, by enemy entry key.
    pub own_coverage: BTreeMap<UnitKey, f64>,
    /// `_computeAirCoverage`.
    pub own_air_coverage: f64,
    pub threat_profile: ThreatProfile,
    /// `_phantomThreats`: units the enemy could build next turn.
    pub phantom_threats: Vec<UnitSnapshot>,
    /// `_computePhantomCoverage`, by phantom key.
    pub phantom_coverage: BTreeMap<UnitKey, f64>,
    pub phantom_air_present: bool,
    /// `_indirectRangeDeltas`: the COs' range bonus per indirect candidate type.
    pub indirect_range_deltas: UnitTable,
    pub tank_ferry_stats: TankFerryStats,
    pub island_mode: bool,
    pub transport_context: TransportContext,
    pub own_transporters: TransporterCounts,
    pub ferry: FerryContext,
    pub ban_indirects: bool,
    pub indirect_co: bool,
    /// `_countPureIndirects(ownSnapshots)`.
    pub fielded_indirects: f64,
    /// `staticThreats` (`_staticThreatRecords`), sorted by key.
    pub static_threats: Vec<StaticThreatRecord>,
    /// `staticThreatIndexes`: each threat's index in `static_threats`.
    pub static_threat_indexes: BTreeMap<UnitType, usize>,
    /// `mobilityReference`: the median movement of the candidates scored (TheMasterCreed's
    /// 681d94ff), 0 until `_scorePlanCandidates` sets it.
    pub mobility_reference: f64,
    /// `deploymentEnemies` (TheMasterCreed's 29a2ba88): the enemy units handed in, as id and
    /// position.
    pub deployment_enemies: Vec<(UnitType, u16, u16)>,
    /// The map's tile count (`deploymentMap`'s width times height).
    pub deployment_tiles: usize,
    /// `deploymentQueries`: fresh path queries so far.
    pub deployment_queries: usize,
    /// `deploymentBudgetExhausted`: a query was refused for the cap in this scoring pass
    /// (TheMasterCreed's f8855346).
    pub deployment_budget_exhausted: bool,
    /// `deploymentCache`.
    pub deployment_cache: BTreeMap<super::deployment::DeploymentKey, i64>,
    /// `deploymentTargetCache`: per factory and enemy type, the nearest such enemy.
    pub deployment_target_cache: BTreeMap<(Pos, UnitType), Option<Pos>>,
}

impl PlanningContext {
    /// `_scoreContext(context)`: the fields scoring reads.
    pub fn score_context(&self) -> ScoreContext<'_> {
        ScoreContext {
            threat_profile: Some(&self.threat_profile),
            phantom_threats: &self.phantom_threats,
            phantom_air_present: self.phantom_air_present,
            indirect_range_deltas: &self.indirect_range_deltas,
            ban_indirects: self.ban_indirects,
            ground_carriers: &self.ground_carriers,
            island_mode: self.island_mode,
            mobility_reference: 0.0,
        }
    }
}

static ZERO: UnitTable = ZERO_TABLE;
static NONE: UnitFlags = NO_FLAGS;

/// The context `_scoreUnitAgainstEnemies` and `_netDamageWeights` read (`_scoreContext`'s
/// object). Upstream builds a fresh one per call and `_netDamageWeights` writes
/// `mobilityReference` into it.
#[derive(Clone, Copy, Debug)]
pub struct ScoreContext<'a> {
    /// `None`: scoring analyzes the enemy list it is given.
    pub threat_profile: Option<&'a ThreatProfile>,
    pub phantom_threats: &'a [UnitSnapshot],
    pub phantom_air_present: bool,
    pub indirect_range_deltas: &'a UnitTable,
    pub ban_indirects: bool,
    pub ground_carriers: &'a UnitFlags,
    pub island_mode: bool,
    /// Upstream's `mobilityReference`, 0 when unset.
    pub mobility_reference: f64,
}

impl ScoreContext<'static> {
    /// Upstream's `context || {}`: nothing known.
    pub fn empty() -> ScoreContext<'static> {
        ScoreContext {
            threat_profile: None,
            phantom_threats: &[],
            phantom_air_present: false,
            indirect_range_deltas: &ZERO,
            ban_indirects: false,
            ground_carriers: &NONE,
            island_mode: false,
            mobility_reference: 0.0,
        }
    }
}

/// `_normalizeWeights`' `{ weights, total }`: whole-number weights and their sum.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NormalizedWeights {
    pub weights: Vec<u64>,
    pub total: u64,
}
