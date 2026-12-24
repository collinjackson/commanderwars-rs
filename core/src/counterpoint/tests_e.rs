//! TheMasterCreed's characterization cases for Counterpoint (his fork's `tests/counterpoint_ai/`
//! at 52760f83: `characterization_init.js`, `fixtures/production_cases.json`,
//! `fixtures/use_building_cases.json`, `test_characterization.py`), as golden tests of the port.
//! Each test names the JS function (or assertion group) it comes from. His tests build stub plans,
//! contexts and engine objects and call the planner's functions directly; here the stubs are the
//! port's types (candidates, plans, contexts, baselines), and his engine stubs (production system,
//! map, players) are small libaw boards. His string unit ids become AWBW unit types (one type per
//! distinct id; only distinctness matters, the units' own stats are not read where his stubs set
//! the fields), and his string plan keys become factory positions ordered as his key strings are.
//! His planner regressions were also run under node against his JS: all pass there.
//!
//! Not applicable to AWBW or to this port, and so not ported:
//! - Black Hole factories, nests, special production plans and menu items
//!   (`plannerSpecialResultHandshake`; in `characterizeCounterpointProduction`:
//!   planner-free-budget-isolation, planner-black-hole-door-plans, planner-handled-skip; in
//!   `characterizeProductionDiscovery`: the nest and Black Hole door cases;
//!   `fixtures/use_building_cases.json` and `prepareUseBuildingActions`, the menu-item decision
//!   sequence; production_cases.json's free_black_hole_fallback and free_nest_fallback): AWBW has
//!   no special factories or factory menus.
//! - Commander Wars' action and building scripts (discovery-base-override-contract,
//!   discovery-custom-contract, discovery-unsupported-action, discovery-non-unit-menu,
//!   discovery-temporary-airport/harbour, planner-unsupported-fallback,
//!   planner-duplicate-menu-identity, discovery-read-only's script-global sentinel): AWBW has one
//!   build action, its menus list each unit once, and libaw's queries take `&State`.
//! - Planner state persistence and its validation (`plannerPhaseActionValidation`,
//!   `plannerRejectsNonConservingBorrow`, the round trip of
//!   `plannerStateReconstructionRegressions`, `_validOffenseProfile` in
//!   `plannerOffenseProfileRegressions`' bounded case, planner-player-isolation's saved states,
//!   planner-deterministic-state's saved JSON, planner-bounded-state's serialized size,
//!   planner-round-trip, planner-global-rng-isolation): the port is stateless per decision and
//!   draws no global randomness (see the README).
//! - Game rules files, mod snapshots, resource loading, UI and dispatch wiring
//!   (`characterizeRules`, test_game_rules_*, test_source_mod_snapshot,
//!   test_counterpoint_strategy_resources_are_isolated_and_system_scoped,
//!   test_ai_behavior_dispatch_resources_*, test_rule_selection_exposes_the_ai_behavior_setting,
//!   `characterizeModeDispatch`'s seams and excluded controllers, strategy-isolated-load,
//!   strategy-coreai-baseline, strategy-stateless-surface, strategy-namespaces-unchanged): Commander
//!   Wars' engine and script loading. His Counterpoint profile values (`COUNTERPOINT_PROFILE_SETTINGS`)
//!   are checked by `ini::tests::counterpoint_ini_overlays_normal_ini`.
//! - His test maps and the AI's script surface (planner-map-size, discovery-map-size,
//!   planner-callback-surface, discovery-system).
//! - The engine's fog (`characterizeFog`, production_cases.json's fog_distance_prune): libaw's view
//!   decides what a bot sees.
//! - JS object shapes the types rule out (null or undefined entries, prototype-named ids,
//!   classification reading a `cost` field, a snapshot's explicit `compositionKey`, a scoring
//!   context's own counts and coverage, which `ScoreContext` does not carry).
//!
//! Translations of his engine stubs to AWBW: a building's cost reduction becomes a CO's price
//! (Colin, Kanbei); his Light Tank and Missile with movement forced to 5 become Artillery
//! (treads) and Rockets (tires), both 5; his terrain costs forced to 3, 6 and 2 become Infantry on
//! Mountains (2 of its 3 points), Infantry facing Sea (impassable, as a cost above the unit's
//! movement is) and Infantry on Plains; the roster's air unit is a B-Copter (his stub copter is
//! no transporter, an AWBW T-Copter is); unit prices are AWBW's where libaw supplies them.

extern crate std;

use super::budget::*;
use super::combat::*;
use super::context::*;
use super::deployment::*;
use super::marginal::*;
use super::plans::*;
use super::select::*;
use super::types::*;
use super::Tunables;
use crate::board::IslandMaps;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::{Co, UnitType as U};
use libaw::{Building, State};

const ME: u32 = super::tests_b::ME;
const ENEMY: u32 = 102;

fn tun() -> Tunables {
    Tunables::default()
}

/// `CounterpointCharacterization.almostEqual`.
fn almost(left: f64, right: f64) -> bool {
    (left - right).abs() <= 0.000001
}

// ----- his planner stubs -----

/// `plannerTestCandidate(id, transactionCost, canCapture)`.
fn cand(id: U, cost: i64, can_capture: bool) -> Candidate {
    Candidate {
        id,
        ordinal: 0,
        transaction_cost: cost,
        strategic_value: cost.max(1),
        enabled: true,
        legal_ignoring_funds: true,
        domain: Domain::Ground,
        can_capture,
        is_transporter: false,
        is_aa_specialist: false,
        counts_toward_aa_target: false,
        is_indirect: false,
        can_transport_tank: false,
        is_ground_ferry: false,
        ferry_capacity: 0.0,
        indirect_stacked: false,
        intrinsic_mobility_factor: 1.0,
        base_combat_score: if can_capture { 0.0 } else { 1.0 },
        static_defense_score: 0.0,
        static_raw_defense_score: 0.0,
        static_combat_factor: 1.0,
        offense_profile: Vec::new(),
        coverage_profile: Vec::new(),
        air_coverage_delta: 0.0,
        deployment_turns: 0.0,
        deployment_known: false,
        deployment_unreachable: false,
        purchase_utility: if can_capture { 0.0 } else { 1.0 },
        turn_one_priority: false,
        urgent_ferry: false,
        score_data: None,
        plan_index: None,
    }
}

/// `plannerTestPlan(key, reservedBudget, candidate)`; the key is the factory position.
fn plan(key: Pos, reserved: i64, candidate: Candidate) -> Plan {
    Plan {
        key,
        x: key.0,
        y: key.1,
        action_id: ACTION_BUILD_UNITS,
        phase: Phase::Ordinary,
        reserved_budget: reserved,
        free_only: candidate.transaction_cost == 0,
        has_paid: candidate.transaction_cost > 0,
        has_free: candidate.transaction_cost == 0,
        skipped: false,
        strategic_hold_eligible: false,
        strategic_hold: false,
        forced_build: false,
        random_surplus_funded: false,
        value_reach: reserved,
        available: true,
        allow_capper_borrow: candidate.can_capture,
        borrowed: Vec::new(),
        candidates: vec![candidate],
        order: vec![0],
        rejected: Vec::new(),
        selected: None,
        executed: false,
        complete: false,
        enemy_distance: None,
    }
}

/// A plan with several candidates and an order, its cost kinds refreshed.
fn plan_of(key: Pos, reserved: i64, candidates: Vec<Candidate>, order: Vec<usize>) -> Plan {
    let mut p = plan(key, reserved, candidates[0].clone());
    p.candidates = candidates;
    p.order = order;
    refresh_plan_cost_kinds(&mut p);
    p
}

/// `plannerTestBaseline()`.
fn baseline() -> DynamicBaseline {
    DynamicBaseline {
        fielded_counts: Vec::new(),
        fielded_roles: RoleCounts::default(),
        threats: Vec::new(),
        base_air_coverage: 0.0,
        air_need: 0.0,
        attack_air_share: 0.0,
        tank_ferry_tanks: 0.0,
        tank_ferry_capacity: 0.0,
    }
}

fn threat(id: U, need: f64, base_coverage: f64, is_air_threat: bool) -> StaticThreatRecord {
    StaticThreatRecord { id, need, base_coverage, is_air_threat }
}

/// `plannerTestState(plans)`: day 1, both phases prepared, the test baseline.
fn state(plans: Vec<Plan>) -> PlannerState {
    let mut st = PlannerState::new(1);
    st.special_prepared = true;
    st.ordinary_prepared = true;
    st.dynamic_baseline = Some(baseline());
    st.plans = plans;
    st
}

/// `plannerTurnTargets()`.
fn no_targets() -> TurnTargets {
    TurnTargets { aa_per_turn: -1.0, indirect_remaining: -1.0 }
}

/// `plannerSelectPlanCandidate(plans, planIndex, funds)`: `_selectPlanCandidate` on a test state.
fn select(plans: &mut [Plan], plan_index: usize, funds: i64) -> bool {
    select_plan_candidate(&tun(), &baseline(), plans, plan_index, funds, Some(&no_targets()))
}

/// `plannerMarginalCandidate(id, cost, score)`.
fn marginal_cand(t: &Tunables, id: U, cost: i64, score: f64) -> Candidate {
    let mut c = cand(id, cost, false);
    c.base_combat_score = score;
    c.purchase_utility = purchase_utility(t, score, cost as f64, &c);
    c
}

/// `plannerExecutedTestPlan(key, candidate)`.
fn executed_plan(key: Pos, candidate: Candidate) -> Plan {
    let mut p = plan(key, 0, candidate);
    p.selected = Some(0);
    p.executed = true;
    p.complete = true;
    p
}

fn offense(threat_index: usize, phantom: bool, contribution: f64) -> OffenseEntry {
    OffenseEntry { threat_index, phantom, offensive_contribution: contribution }
}

fn coverage(threat_index: usize, delta: f64) -> CoverageEntry {
    CoverageEntry { threat_index, coverage_delta: delta, static_weight: 1.0 }
}

/// A planning context with nothing in it (his `{ plans : plans }` contexts).
fn empty_context() -> PlanningContext {
    PlanningContext {
        roster: Roster::default(),
        ground_carriers: NO_FLAGS,
        enemy_composition: Vec::new(),
        own_composition: Vec::new(),
        own_snapshots: Vec::new(),
        own_coverage: BTreeMap::new(),
        own_air_coverage: 0.0,
        threat_profile: ThreatProfile::default(),
        phantom_threats: Vec::new(),
        phantom_coverage: BTreeMap::new(),
        phantom_air_present: false,
        indirect_range_deltas: ZERO_TABLE,
        tank_ferry_stats: TankFerryStats::default(),
        island_mode: false,
        transport_context: TransportContext::default(),
        own_transporters: TransporterCounts::default(),
        ferry: FerryContext::default(),
        ban_indirects: false,
        indirect_co: false,
        fielded_indirects: 0.0,
        static_threats: Vec::new(),
        static_threat_indexes: BTreeMap::new(),
        mobility_reference: 0.0,
        deployment_enemies: Vec::new(),
        deployment_tiles: 0,
        deployment_queries: 0,
        deployment_budget_exhausted: false,
        deployment_cache: BTreeMap::new(),
        deployment_target_cache: BTreeMap::new(),
    }
}

// ----- his strategy descriptors -----

/// `makeStrategyDescriptor(id, domain, strategicValue, movement, minRange, maxRange)` with the
/// fields his tests add (`hpSum`, `purchaseUtility`). His descriptor has a `damageById` table and
/// no channel tables or flags, so the planner reads `damageById` on the channel its range gives;
/// the snapshot's profile holds the table on that channel.
#[derive(Clone, Debug)]
struct Desc {
    s: UnitSnapshot,
    hp_sum: f64,
    utility: Option<f64>,
}

fn desc(id: U, domain: Domain, value: f64, movement: f64, min_range: f64, max_range: f64) -> Desc {
    let mut s = UnitSnapshot::bare(id);
    s.strategic_value = value;
    s.domain = domain;
    s.movement = movement;
    s.min_range = min_range;
    s.max_range = max_range;
    s.profile = Some(DamageProfile { maps: DamageMaps::default(), has_direct_channel: min_range <= 1.0, has_indirect_channel: min_range > 1.0 });
    Desc { s, hp_sum: 0.0, utility: None }
}

impl Desc {
    /// `damageById[defender] = damage`.
    fn damage(mut self, defender: U, damage: f64) -> Desc {
        let p = self.s.profile.as_mut().unwrap();
        p.maps.all[defender as usize] = damage;
        if p.has_direct_channel {
            p.maps.direct[defender as usize] = damage;
        } else {
            p.maps.indirect[defender as usize] = damage;
        }
        self
    }
    fn hp_sum(mut self, hp: f64) -> Desc {
        self.hp_sum = hp;
        self
    }
}

impl UnitView for Desc {
    fn id(&self) -> U {
        self.s.id
    }
    fn unit_key(&self) -> UnitKey {
        self.s.unit_key()
    }
    fn domain(&self) -> Domain {
        self.s.domain
    }
    fn raw_strategic_value(&self) -> f64 {
        self.s.strategic_value
    }
    fn movement(&self) -> f64 {
        self.s.movement
    }
    fn min_range(&self) -> f64 {
        self.s.min_range
    }
    fn max_range(&self) -> f64 {
        self.s.max_range
    }
    fn can_capture(&self) -> bool {
        self.s.can_capture
    }
    fn is_transporter(&self) -> bool {
        self.s.is_transporter
    }
    fn can_transport_tank(&self) -> bool {
        self.s.can_transport_tank
    }
    fn armored_damage(&self) -> Option<f64> {
        self.s.armored_damage
    }
    fn max_damage_vs_air(&self) -> Option<f64> {
        self.s.max_damage_vs_air
    }
    fn aa_specialist_flag(&self) -> Option<bool> {
        self.s.is_aa_specialist
    }
    fn direct_channel_flag(&self) -> Option<bool> {
        self.s.direct_channel_flag()
    }
    fn indirect_channel_flag(&self) -> Option<bool> {
        self.s.indirect_channel_flag()
    }
    fn attack_weapon_flag(&self) -> Option<bool> {
        self.s.has_attack_weapon
    }
    fn attack_action_flag(&self) -> Option<bool> {
        self.s.has_attack_action
    }
    fn damage_maps(&self) -> Option<&DamageMaps> {
        self.s.damage_maps()
    }
    fn hp_sum(&self) -> f64 {
        self.hp_sum
    }
    fn purchase_utility(&self) -> Option<f64> {
        self.utility
    }
}

/// `normalizedWeightsValid(normalized, expectedLength)`.
fn weights_valid(t: &Tunables, w: &NormalizedWeights, length: usize) -> bool {
    w.weights.len() == length && (w.total as f64) <= t.max_random_weight_total && w.total <= 2_147_483_647 && w.weights.iter().sum::<u64>() == w.total
}

/// A score context like his `scoringContext` (no island, no phantoms, the given threat profile).
fn score_context(profile: &ThreatProfile) -> ScoreContext<'_> {
    let mut c = ScoreContext::empty();
    c.threat_profile = Some(profile);
    c
}

// ----- characterizeCounterpointStrategy -----

/// strategy-classification, strategy-classification-cost-isolation.
#[test]
fn strategy_classification() {
    let t = tun();
    let tank = desc(U::Tank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0);
    let mut anti_air = desc(U::AntiAir, Domain::Ground, 7000.0, 6.0, 1.0, 1.0);
    anti_air.s.is_aa_specialist = Some(true);
    let mut capper = desc(U::Infantry, Domain::Ground, 1000.0, 3.0, 1.0, 1.0);
    capper.s.can_capture = true;
    let indirect = desc(U::Artillery, Domain::Ground, 6000.0, t.tank_min_movement, 2.0, 3.0);
    let mut transport = desc(U::Lander, Domain::Naval, 12000.0, t.tank_min_movement, 1.0, 1.0);
    transport.s.is_transporter = true;
    transport.s.can_transport_tank = true;
    let air = desc(U::Fighter, Domain::Air, 7000.0, 6.0, 1.0, 1.0);
    let (tc, ac, cc, ic, trc, airc) = (classify_unit(&t, &tank), classify_unit(&t, &anti_air), classify_unit(&t, &capper), classify_unit(&t, &indirect), classify_unit(&t, &transport), classify_unit(&t, &air));
    assert!(tc.is_tank && !tc.is_aa_specialist);
    assert!(ac.is_aa_specialist && !ac.is_tank);
    assert!(cc.can_capture && !cc.is_tank);
    assert!(ic.is_indirect && !ic.is_tank);
    assert!(trc.is_transporter && trc.can_transport_tank && !trc.is_tank);
    assert!(airc.domain == Domain::Air && !airc.is_tank);
    // A cheap unit is no tank however much it costs to buy (classification reads no cost here).
    let cost_only = desc(U::Recon, Domain::Ground, 1000.0, 6.0, 1.0, 1.0);
    assert!(!classify_unit(&t, &cost_only).is_tank);
}

fn sampled(id: U, hp: f64, owner: Option<u32>, value: f64) -> UnitSnapshot {
    let mut s = UnitSnapshot::bare(id);
    s.hp = Some(hp);
    s.owner_id = owner;
    s.strategic_value = value;
    s
}

/// strategy-composition, strategy-composition-grouping (the explicit composition key is a field
/// snapshots here do not have).
#[test]
fn strategy_composition() {
    let t = tun();
    // `constructor` and `__proto__` ids: HP 10, 50 (a percent reading) and 5.
    let units = vec![sampled(U::Infantry, 10.0, None, 1.0), sampled(U::Mech, 50.0, None, 1.0), sampled(U::Infantry, 5.0, None, 1.0)];
    let before = units.clone();
    let c = sample_composition(&t, &units);
    assert_eq!(c.len(), 2);
    assert!(c[0].id == U::Infantry && c[0].count == 2.0 && almost(c[0].hp_sum, 1.5));
    assert!(c[1].id == U::Mech && c[1].count == 1.0 && almost(c[1].hp_sum, 0.5));
    assert_eq!(units, before);

    let first = sampled(U::Recon, 10.0, Some(0), 1000.0);
    let first_damaged = sampled(U::Recon, 5.0, Some(0), 1000.0);
    let second = sampled(U::Recon, 10.0, Some(1), 1000.0);
    let multi = sample_composition(&t, &[first.clone(), second.clone(), first_damaged.clone()]);
    let reordered = sample_composition(&t, &[second, first_damaged, first]);
    assert_eq!(multi.len(), 2);
    let entry = |c: &[CompositionEntry], owner| c.iter().find(|e| e.composition_key.owner == Some(owner)).cloned().unwrap();
    assert!(entry(&multi, 0).count == 2.0 && almost(entry(&multi, 0).hp_sum, 1.5));
    assert!(entry(&multi, 1).count == 1.0 && almost(entry(&multi, 1).hp_sum, 1.0));
    let signature = |c: &[CompositionEntry]| {
        let mut rows: Vec<(UnitKey, U, f64, f64, f64)> = c.iter().map(|e| (e.composition_key, e.id, e.count, e.hp_sum, e.strategic_value)).collect();
        rows.sort_by_key(|r| r.0);
        rows
    };
    assert_eq!(signature(&multi), signature(&reordered));
    // Without an owner the strategic value tells entries apart.
    let fallback = sample_composition(&t, &[sampled(U::Recon, 0.0, None, 1000.0), sampled(U::Recon, 0.0, None, 7000.0)]);
    assert!(fallback.len() == 2 && fallback[0].composition_key != fallback[1].composition_key);
}

/// strategy-threat-analysis, strategy-coverage.
#[test]
fn strategy_threat_analysis_and_coverage() {
    let t = tun();
    let enemy_air = desc(U::BCopter, Domain::Air, 7000.0, 6.0, 1.0, 1.0).hp_sum(2.0);
    let enemy_naval = desc(U::Battleship, Domain::Naval, 12000.0, t.tank_min_movement, 2.0, 3.0).hp_sum(1.0);
    let analyzed = vec![enemy_air.clone(), enemy_naval.clone()];
    let profile = analyze_enemy_comp(&analyzed);
    assert!(almost(profile.total, 3.0));
    assert!(almost(profile.air_share, 2.0 / 3.0));
    assert!(almost(profile.naval_share, 1.0 / 3.0));
    assert!(almost(profile.indirect_share, 1.0 / 3.0));

    let own_counter = desc(U::Tank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0).hp_sum(2.0).damage(U::BCopter, 40.0).damage(U::Battleship, 10.0);
    let cov = compute_own_coverage(&t, &[own_counter], &analyzed);
    assert!(almost(cov[&enemy_air.unit_key()], 2.0 * coverage_damage(40.0, t.coverage_quality_damage)));
    assert!(almost(cov[&enemy_naval.unit_key()], 2.0 * coverage_damage(10.0, t.coverage_quality_damage)));
}

/// The counter, weak and enemy descriptors of `characterizeCounterpointStrategy`.
fn scoring_units(t: &Tunables) -> (Desc, Desc, Desc, Desc) {
    let counter = desc(U::MdTank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0).damage(U::Neotank, 80.0);
    let weak = desc(U::Recon, Domain::Ground, 1000.0, t.tank_min_movement, 1.0, 1.0).damage(U::Neotank, 5.0);
    let second_weak = desc(U::Mech, Domain::Ground, 1000.0, t.tank_min_movement, 1.0, 1.0).damage(U::Neotank, 10.0);
    let enemy = desc(U::Neotank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0).hp_sum(1.0).damage(U::MdTank, 20.0).damage(U::Recon, 90.0).damage(U::Mech, 80.0);
    (counter, weak, second_weak, enemy)
}

/// strategy-scoring, strategy-adjacency-dilution.
#[test]
fn strategy_scoring() {
    let t = tun();
    let (counter, weak, second_weak, enemy) = scoring_units(&t);
    let profile = analyze_enemy_comp(core::slice::from_ref(&enemy));
    let ctx = score_context(&profile);
    let enemies = vec![enemy];
    let counter_score = evaluate_static_combat(&t, &counter, &enemies, &ctx).base_combat_score;
    let repeated = evaluate_static_combat(&t, &counter, &enemies, &ctx).base_combat_score;
    let weak_score = evaluate_static_combat(&t, &weak, &enemies, &ctx).base_combat_score;
    let second_weak_score = evaluate_static_combat(&t, &second_weak, &enemies, &ctx).base_combat_score;
    assert!(counter_score.is_finite() && counter_score > 0.0);
    assert!(weak_score < 0.0 && second_weak_score < 0.0 && second_weak_score > weak_score);
    assert!(almost(counter_score, repeated));
    let contributions = vec![1.0, 4.0, 2.0, 3.0];
    assert!(almost(sum_top_n(&contributions, &[1.0, 0.5]), 4.0 + 3.0 * 0.5));
    assert_eq!(contributions, vec![1.0, 4.0, 2.0, 3.0]);

    // Harmless chaff on the board must not make a hard countered candidate look safer.
    let target = desc(U::MegaTank, Domain::Ground, 8000.0, 6.0, 1.0, 1.0).damage(U::Tank, 10.0);
    let hard_counter = desc(U::Tank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0).hp_sum(2.0).damage(U::MegaTank, 75.0);
    let mut chaff = desc(U::Infantry, Domain::Ground, 1000.0, 3.0, 1.0, 1.0).hp_sum(8.0).damage(U::MegaTank, 5.0);
    chaff.s.can_capture = true;
    let alone = vec![hard_counter.clone()];
    let with_chaff = vec![hard_counter, chaff];
    let alone_profile = analyze_enemy_comp(&alone);
    let chaff_profile = analyze_enemy_comp(&with_chaff);
    let alone_score = evaluate_static_combat(&t, &target, &alone, &score_context(&alone_profile)).base_combat_score;
    let chaff_score = evaluate_static_combat(&t, &target, &with_chaff, &score_context(&chaff_profile)).base_combat_score;
    assert!(alone_score.is_finite() && chaff_score.is_finite() && chaff_score <= alone_score);
}

/// strategy-normalization, strategy-no-enemy-fallback, strategy-inverse-cost,
/// strategy-negative-fallback, strategy-mixed-pool-ordering, strategy-weighted-pick,
/// strategy-large-roster.
#[test]
fn strategy_weights() {
    let t = tun();
    let overflow = normalize_weights(&t, &[f64::MAX, f64::MAX / 2.0, 1.0, 0.0]);
    let invalid = normalize_weights(&t, &[f64::NAN, -1.0]);
    let fractional = normalize_weights(&t, &[t.cheapest_capper_bias_tight, 1.0 - t.cheapest_capper_bias_tight]);
    assert!(weights_valid(&t, &overflow, 4));
    let w = &overflow.weights;
    assert!(w[0] > w[1] && w[1] > w[2] && w[2] > 0 && w[3] == 0);
    assert!(weights_valid(&t, &invalid, 2) && invalid.weights[0] > invalid.weights[1]);
    assert!(weights_valid(&t, &fractional, 2) && fractional.weights[0] > fractional.weights[1] && fractional.weights[1] > 0);

    let mut capper = desc(U::Infantry, Domain::Ground, 1000.0, 3.0, 1.0, 1.0);
    capper.s.can_capture = true;
    let tank = desc(U::Tank, Domain::Ground, 7000.0, 6.0, 1.0, 1.0);
    let mut transport = desc(U::Lander, Domain::Naval, 12000.0, t.tank_min_movement, 1.0, 1.0);
    transport.s.is_transporter = true;
    transport.s.can_transport_tank = true;
    let (counter, mut weak, mut second_weak, enemy) = scoring_units(&t);
    let profile = analyze_enemy_comp(core::slice::from_ref(&enemy));
    let costed: Vec<&Desc> = vec![&capper, &tank, &transport];
    let cost = cost_weights(&t, &costed);
    let no_enemy = net_damage_weights::<Desc, Desc>(&t, &costed, &[], &mut score_context(&profile));
    assert!(weights_valid(&t, &cost, 3) && cost.weights[0] < cost.weights[1] && cost.weights[1] < cost.weights[2]);
    assert_eq!(cost, no_enemy);
    let inverse = inverse_cost_weights(&t, &costed, 1.0);
    assert!(weights_valid(&t, &inverse, 3) && inverse.weights[0] > inverse.weights[1] && inverse.weights[1] > inverse.weights[2] && inverse.weights[2] > 0);

    // His candidates carry the purchase utility of their static score.
    let enemies = vec![enemy];
    let ctx = score_context(&profile);
    let utility = |d: &Desc| {
        let score = evaluate_static_combat(&t, d, &enemies, &ctx).base_combat_score;
        let mut c = cand(d.s.id, d.s.strategic_value as i64, false);
        c.domain = d.s.domain;
        purchase_utility(&t, score, d.s.strategic_value, &c)
    };
    let mut counter = counter;
    counter.utility = Some(utility(&counter));
    weak.utility = Some(utility(&weak));
    second_weak.utility = Some(utility(&second_weak));
    let negative = net_damage_weights(&t, &[&weak, &second_weak], &enemies, &mut score_context(&profile));
    let repeated = net_damage_weights(&t, &[&weak, &second_weak], &enemies, &mut score_context(&profile));
    assert!(weights_valid(&t, &negative, 2) && negative.weights[1] > negative.weights[0]);
    assert_eq!(negative, repeated);
    let mixed = net_damage_weights(&t, &[&weak, &counter, &second_weak], &enemies, &mut score_context(&profile));
    assert!(weights_valid(&t, &mixed, 3) && mixed.weights[1] > mixed.weights[2] && mixed.weights[2] > mixed.weights[0]);

    let last_positive = overflow.weights.iter().rposition(|&w| w > 0);
    assert_eq!(pick_weighted_index(&t, &overflow, 0.0), Some(0));
    assert_eq!(pick_weighted_index(&t, &overflow, (overflow.total - 1) as f64), last_positive);
    assert_eq!(pick_weighted_index(&t, &NormalizedWeights { weights: Vec::new(), total: 0 }, 0.0), None);

    let large: Vec<Desc> = (0..4096).map(|i| desc(U::ALL[i % U::COUNT], Domain::Ground, ((i % 127 + 1) * 1000) as f64, 0.0, 1.0, 1.0)).collect();
    let refs: Vec<&Desc> = large.iter().collect();
    let started = std::time::Instant::now();
    let weights = net_damage_weights::<Desc, Desc>(&t, &refs, &[], &mut ScoreContext::empty());
    let elapsed = started.elapsed();
    let pick = pick_weighted_index(&t, &weights, (weights.total / 2) as f64);
    assert!(weights_valid(&t, &weights, 4096));
    assert!(pick.is_some_and(|p| p < 4096));
    assert!(elapsed.as_millis() <= 5000);
}

// ----- characterizeCounterpointProduction's planner regressions -----

/// `plannerFundsCheapestFloorsFirst`: reserve each ground factory's capturer before sharing a
/// shortfall with the harbour.
#[test]
fn funds_cheapest_floors_first() {
    let t = tun();
    let mut plans = vec![plan((0, 0), 0, cand(U::Infantry, 1000, true)), plan((1, 0), 0, cand(U::Mech, 1000, true)), plan((2, 0), 0, cand(U::Sub, 4000, true))];
    let mut st = state(Vec::new());
    allocate_phase_budgets(&t, &mut st, &mut PlannerRng::new(0), &mut plans, 5500, &FerryContext::default(), -1);
    let mut funded = 0;
    let mut spent = 0;
    for p in &plans {
        let floor = plan_floor(&t, p);
        if floor > 0 && p.reserved_budget >= floor {
            funded += 1;
        }
        spent += p.reserved_budget;
    }
    assert_eq!(funded, 2);
    assert!(plans[0].reserved_budget >= 1000 && plans[1].reserved_budget >= 1000);
    assert!(plans[2].reserved_budget < 4000);
    assert!(spent <= 5500);
}

/// `plannerFloorCountsGroundCapturersOnly`, `plannerFloorIgnoresAffordabilityFlag`.
#[test]
fn plan_floors() {
    let t = tun();
    let mut naval = cand(U::Sub, 4000, true);
    naval.domain = Domain::Naval;
    assert_eq!(plan_floor(&t, &plan((0, 0), 0, naval)), 0);
    let mut disabled = cand(U::Infantry, 1000, true);
    disabled.enabled = false;
    assert_eq!(plan_floor(&t, &plan((0, 0), 0, disabled)), 1000);
}

/// `plannerFerryHullsAreCapped`: stop ferry urgency once the wanted hull count is owned.
#[test]
fn ferry_hulls_are_capped() {
    let t = tun();
    let cappers: Vec<UnitSnapshot> = (0..20)
        .map(|_| {
            let mut s = UnitSnapshot::bare(U::Infantry);
            s.can_capture = true;
            s.domain = Domain::Ground;
            s
        })
        .collect();
    assert_eq!(ferry_hulls_wanted(&t, &cappers), t.ferry_max_hulls as i64);
    assert_eq!(ferry_hulls_wanted(&t, &[]), 1);
}

/// `plannerCarrierNeedsGroundCargo`: a cruiser transports only copters, so it cannot ferry ground
/// capturers.
#[test]
fn carrier_needs_ground_cargo() {
    let hull = |cargo: U| {
        let mut s = UnitSnapshot::bare(U::Cruiser);
        s.is_transporter = true;
        s.domain = Domain::Naval;
        s.cargo_ids = vec![cargo];
        s
    };
    let mut ground_ids = NO_FLAGS;
    ground_ids[U::Infantry as usize] = true;
    let owned = count_own_transporters(&[hull(U::TCopter), hull(U::Infantry)], &ground_ids);
    assert!(owned.naval == 1 && owned.ground == 0);
}

// ----- small libaw boards for his engine stubs -----

/// A `w` x `h` plains board, no buildings or units, players `ME` and `ENEMY` (Andy, no funds),
/// day 1, `ME` to move, nothing banned.
fn board(w: u16, h: u16) -> State {
    let mut s = super::tests_b::skirmish_day1();
    s.width = w;
    s.height = h;
    s.terrain = vec![1; w as usize * h as usize];
    s.buildings.clear();
    s.units.clear();
    s.day = 1;
    s.current = ME;
    s.fog = false;
    s.partial = false;
    s.banned = Vec::new();
    s.unit_limit = None;
    for p in s.players.iter_mut() {
        p.funds = 0;
        p.co = Co::Andy;
    }
    s
}

/// Puts a building (AWBW terrain id) owned by `owner` at `at`.
fn put_building(s: &mut State, at: Pos, terrain: u16, owner: u32) {
    let w = s.width as usize;
    s.terrain[at.1 as usize * w + at.0 as usize] = terrain;
    s.buildings.insert(at, Building { terrain, owner: Some(owner), capture: 20 });
}

const BASE: u16 = 39;
const AIRPORT: u16 = 40;
const PORT: u16 = 41;

fn put_unit(s: &mut State, owner: u32, kind: U, at: Pos) {
    let id = s.units.keys().next_back().map_or(1, |k| k + 1);
    let mut u = dummy_unit(owner, kind, at);
    u.id = id;
    s.units.insert(id, u);
}

/// Bans everything but `allowed`.
fn allow_only(s: &mut State, allowed: &[U]) {
    s.banned = U::ALL.iter().copied().filter(|k| !allowed.contains(k)).collect();
}

fn funds(s: &mut State, owner: u32, amount: i64) {
    s.player_mut(owner).unwrap().funds = amount;
}

/// `plannerRosterReadsAllFacilities`: derive match-wide buildability from facilities, because plan
/// batches can be partial.
#[test]
fn roster_reads_all_facilities() {
    let t = tun();
    let mut s = board(10, 10);
    put_building(&mut s, (4, 4), BASE, ME);
    put_building(&mut s, (2, 2), PORT, ME);
    put_building(&mut s, (9, 9), AIRPORT, ME);
    allow_only(&mut s, &[U::Infantry, U::Tank, U::Lander, U::Cruiser, U::BCopter]);
    let roster = production_roster(&t, &s, ME, &[(4, 4), (2, 2), (9, 9)]);
    // The harbour adds hulls and a domain, but no ground-capturer floor.
    assert_eq!(roster.capper, Some((U::Infantry, 1000)));
    assert_eq!(roster.homes, vec![(4, 4)]);
    assert_eq!(roster.floor_total, 1000);
    assert!(roster.capper_ids[U::Infantry as usize] && !roster.capper_ids[U::Tank as usize]);
    assert!(roster.ground_ids[U::Tank as usize] && !roster.ground_ids[U::Lander as usize]);
    assert_eq!(roster.unit_ids.len(), 5);
    assert_eq!(roster.cheapest_cost[U::Lander as usize], Some(12000));
    assert!(roster.domains.ground && roster.domains.naval && roster.domains.air);
    // The cruiser is buildable but cannot ferry ground capturers.
    assert!(!roster.carriers[U::Cruiser as usize]);
    // Keep unaffordable port hulls visible so ferry saving can start.
    assert_eq!(roster.transports.len(), 2);
    let lander = &roster.transports[0];
    assert!(lander.id == U::Lander && lander.cost == 12000 && (lander.x, lander.y) == (2, 2) && lander.key == plan_key(2, 2));
    assert!(roster.carriers[U::Lander as usize]);
}

/// `plannerSatisfiedFerryRefused`: fleet sufficiency must override the late-turn urgency ramp.
#[test]
fn satisfied_ferry_refused() {
    let t = tun();
    let mut ctx = empty_context();
    ctx.island_mode = true;
    ctx.ferry.stranded = 10;
    ctx.ferry.measured = true;
    ctx.ferry.urgent = true;
    ctx.ferry.want = 2;
    ctx.ferry.deliverable.naval = true;
    ctx.transport_context.naval = true;
    let mut rng = PlannerRng::new(0);
    for _ in 0..20 {
        assert!(!admit_transports(&t, &ctx, &mut rng, Domain::Naval, 100.0));
    }
    ctx.ferry.needed.naval = true;
    assert!(admit_transports(&t, &ctx, &mut rng, Domain::Naval, 100.0));
}

/// `plannerFerryBindingPromotes`: prioritize an urgent ferry ahead of other transport candidates.
#[test]
fn ferry_binding_promotes() {
    let mut cruiser = cand(U::Cruiser, 12000, false);
    cruiser.domain = Domain::Naval;
    cruiser.is_transporter = true;
    let mut lander = cand(U::Lander, 12000, false);
    lander.domain = Domain::Naval;
    lander.is_transporter = true;
    let mut p = plan_of((0, 0), 0, vec![cruiser, lander], vec![0, 1]);
    let mut ctx = empty_context();
    ctx.island_mode = true;
    ctx.ground_carriers[U::Lander as usize] = true;
    ctx.ferry.urgent = true;
    ctx.ferry.plans = vec![(0, 0)];
    ctx.ferry.needed.naval = true;
    ferry_first_order(&mut p, &ctx);
    assert_eq!(p.order, vec![1, 0]);
    // With the fleet already sufficient the draw's own order must be left alone.
    p.order = vec![0, 1];
    ctx.ferry.needed.naval = false;
    ferry_first_order(&mut p, &ctx);
    assert_eq!(p.order, vec![0, 1]);
}

/// `plannerCounterContext(coverage, weakDamage)`: a plan of Infantry (weak), Tank (strong) and
/// Neotank (elite) against one enemy tank entry (here a Md. Tank).
fn counter_context(t: &Tunables, coverage_now: f64, weak_damage: f64) -> (PlanningContext, Vec<Plan>, DynamicBaseline) {
    let with = |id: U, cost: i64, score: f64| {
        let mut c = cand(id, cost, false);
        c.base_combat_score = score;
        c.offense_profile = vec![offense(0, false, score)];
        c.coverage_profile = vec![coverage(0, score)];
        c
    };
    let p = plan_of((0, 0), 0, vec![with(U::Infantry, 1000, weak_damage), with(U::Tank, 7000, 55.0), with(U::Neotank, 22000, 90.0)], vec![0, 1, 2]);
    let mut ctx = empty_context();
    ctx.roster.unit_ids = vec![U::Infantry, U::Tank, U::Neotank];
    ctx.roster.cheapest_cost[U::Infantry as usize] = Some(1000);
    ctx.roster.cheapest_cost[U::Tank as usize] = Some(7000);
    ctx.roster.cheapest_cost[U::Neotank as usize] = Some(22000);
    ctx.roster.floor_total = 1000;
    let mut b = baseline();
    b.threats = vec![threat(U::MdTank, 10.0 * t.coverage_damage_scale, coverage_now, false)];
    (ctx, vec![p], b)
}

fn counter_tunables() -> Tunables {
    let mut t = tun();
    t.save_for_counters = true;
    t.counter_gap_ratio = 0.5;
    t.counter_utility_worth_ratio = 1.5;
    t.counter_save_max_turns = 1.0;
    t.counter_save_min_day = 3.0;
    t
}

/// `plannerCounterSavingCases`: bank a one-turn shortfall when no affordable unit answers the new
/// tank; existing coverage, a near-equivalent answer or an early day must prevent banking.
#[test]
fn counter_saving_cases() {
    let t = counter_tunables();
    let run = |coverage_now: f64, weak: f64, day: i64| {
        let (ctx, plans, b) = counter_context(&t, coverage_now, weak);
        let projected = projected_turn_context(&b, &plans);
        counter_saving(&t, &ctx, &plans, &projected, 5000, 5000, day, None)
    };
    let banked = run(100.0, 5.0, 5);
    assert_eq!(run(900.0, 5.0, 5), 0);
    assert_eq!(run(100.0, 50.0, 5), 0);
    assert_eq!(run(100.0, 5.0, 1), 0);
    let per_turn = 5000 - 1000;
    assert_eq!(banked, 7000 - per_turn);
    assert!(banked < 5000 - 1000);
}

/// `plannerFerryOutranksCounter`: counter saving must not take funds reserved for an urgent ferry.
#[test]
fn ferry_outranks_counter() {
    let t = counter_tunables();
    let (mut ctx, mut plans, b) = counter_context(&t, 100.0, 5.0);
    let elite = &mut plans[0].candidates[2];
    elite.base_combat_score = 300.0;
    elite.offense_profile[0].offensive_contribution = 300.0;
    elite.coverage_profile[0].coverage_delta = 300.0;
    let projected = projected_turn_context(&b, &plans);
    // Do not bank ferry funds once the hull is immediately affordable.
    ctx.ferry.urgent = true;
    ctx.ferry.cost = 12000;
    let with_ferry = saving_decision(&t, &ctx, &plans, &projected, 14000, 12000, 5, 0, None);
    // With no ferry in play the same funds must still bank for the counter.
    ctx.ferry.urgent = false;
    ctx.ferry.cost = 0;
    let without_ferry = saving_decision(&t, &ctx, &plans, &projected, 14000, 12000, 5, 0, None);
    assert_eq!(with_ferry, 0);
    assert_eq!(without_ferry, 22000 - (12000 - 1000));
}

/// `plannerSkippedFerryMoneyStaysBanked`: skipped urgent ferry funding stays banked for the bound
/// harbour.
#[test]
fn skipped_ferry_money_stays_banked() {
    let mut t = tun();
    t.random_base_skip_chance = t.percent_max;
    let run = |ferry: &FerryContext| {
        let mut plans = vec![plan((0, 0), 0, cand(U::Lander, 12000, false)), plan((1, 0), 0, cand(U::Infantry, 1000, true))];
        let mut st = state(Vec::new());
        st.day = t.random_base_skip_min_day as i64;
        allocate_phase_budgets(&t, &mut st, &mut PlannerRng::new(0), &mut plans, 16000, ferry, -1);
        st.held_funds
    };
    let mut ferry = FerryContext::default();
    ferry.urgent = true;
    ferry.cost = 12000;
    ferry.plans = vec![(0, 0)];
    ferry.needed.naval = true;
    assert_eq!(run(&ferry), 12000);
    assert_eq!(run(&FerryContext::default()), 0);
}

/// `plannerFerrySavingCases`: save only the spare shortfall that can accumulate within the horizon.
#[test]
fn ferry_saving_cases() {
    let mut t = tun();
    t.save_for_ferry = true;
    t.ferry_save_max_turns = 2.0;
    let mut roster = Roster::default();
    roster.floor_total = 1000;
    let mut ferry = FerryContext::default();
    ferry.urgent = true;
    ferry.cost = 12000;
    let rich = ferry_saving(&t, &roster, &ferry, 14000, 5000);
    let saving = ferry_saving(&t, &roster, &ferry, 6000, 5000);
    let partial = ferry_saving(&t, &roster, &ferry, 11000, 5000);
    let unreachable = ferry_saving(&t, &roster, &ferry, 6000, 1200);
    ferry.urgent = false;
    let calm = ferry_saving(&t, &roster, &ferry, 6000, 5000);
    assert_eq!((rich, unreachable, calm), (0, 0, 0));
    assert_eq!(saving, 6000 - 1000);
    assert_eq!(partial, 12000 - (5000 - 1000));
    assert!(partial < 11000 - 1000);
}

/// `plannerHasDeferredUnaffordableCandidate` (planner-unaffordable-candidate-order).
#[test]
fn deferred_unaffordable_candidate() {
    let mut t = tun();
    t.avoid_budget_base_skips = false;
    let mut c = cand(U::TCopter, 4000, false);
    c.domain = Domain::Air;
    let mut plans = vec![plan((0, 0), 1000, c)];
    let selected = select_plan_candidate(&t, &baseline(), &mut plans, 0, 5000, Some(&no_targets()));
    let p = &plans[0];
    assert!(!selected && !p.complete && p.selected.is_none() && p.rejected.is_empty() && p.reserved_budget == 1000);
}

/// `plannerRecycledBudgetUnlocks`.
#[test]
fn recycled_budget_unlocks() {
    let t = tun();
    let mut source = plan((0, 0), 5000, cand(U::Infantry, 1000, false));
    source.complete = true;
    let target = plan((1, 0), 1000, cand(U::Tank, 4000, false));
    let mut plans = vec![source, target];
    let initially_deferred = plans[1].selected.is_none() && plans[1].candidates[0].transaction_cost > plans[1].reserved_budget;
    release_plan_budget(&t, &mut plans, 0, 1000);
    assert!(initially_deferred);
    assert!(plans[1].reserved_budget >= 4000);
    assert!(select(&mut plans, 1, 4000));
    assert!(plans[1].selected == Some(0) && !plans[1].complete);
}

/// `plannerOrdinaryRescanUnlocks`: a deferred non-ground plan is retried after an invalid sibling
/// releases its budget. His stub map holds only column 0, so the sibling's factory at (1, 0) is
/// gone; here it has no building. His target is an air unit the stub factory lists alone; here a
/// T-Copter (5000) at an airport, so its budget is 1000 of 5000 until the sibling's 5000 return.
#[test]
fn ordinary_rescan_unlocks() {
    let mut t = tun();
    t.avoid_budget_base_skips = false;
    let mut s = board(2, 1);
    put_building(&mut s, (0, 0), AIRPORT, ME);
    allow_only(&mut s, &[U::TCopter]);
    funds(&mut s, ME, 5000);
    let mut target = cand(U::TCopter, 5000, false);
    target.domain = Domain::Air;
    let source = plan((1, 0), 5000, cand(U::Infantry, 1000, false));
    let mut st = state(vec![plan((0, 0), 1000, target), source]);
    let inp = PhaseInputs { s: &s, me: ME, buildings: &[], units: &[], enemy_units: &[], enemy_buildings: &[] };
    let mut built = None;
    let mut legal = |at: Pos, kind: U, _cost: i64| {
        built = Some((at, kind));
        true
    };
    let build = build_unit_simple_production_system(&t, &inp, &mut IslandMaps::new(), &mut st, &mut PlannerRng::new(0), &mut legal);
    assert_eq!(build, Some(((0, 0), U::TCopter)));
    assert_eq!(built, build);
    assert!(st.plans[0].complete && st.plans[1].complete);
}

/// `plannerFailedBorrowRestoresDonors` (planner-failed-borrow-rollback).
#[test]
fn failed_borrow_restores_donors() {
    let t = tun();
    let mut plans = vec![plan((0, 0), 1000, cand(U::Infantry, 3000, true)), plan((1, 0), 2000, cand(U::Mech, 1000, true)), plan((2, 0), 1500, cand(U::Infantry, 1000, true))];
    let budgets: Vec<i64> = plans.iter().map(|p| p.reserved_budget).collect();
    let cost = plans[0].candidates[0].transaction_cost;
    assert!(!borrow_for_candidate(&t, &mut plans, 0, cost));
    assert_eq!(plans.iter().map(|p| p.reserved_budget).collect::<Vec<_>>(), budgets);
    assert!(plans[0].borrowed.is_empty() && !plans[1].complete && !plans[2].complete);
}

/// `plannerActionData(enabled)`: his factory listing a free unit and a paid one (3000).
fn live_data(enabled: Vec<bool>) -> ProductionActionData {
    ProductionActionData {
        x: 0,
        y: 0,
        action_id: ACTION_BUILD_UNITS,
        action_available: true,
        unit_ids: vec![U::Infantry, U::Tank],
        transaction_costs: vec![0, 3000],
        strategic_values: vec![1, 3000],
        legal_ignoring_funds_list: vec![true; enabled.len()],
        enabled_list: enabled,
    }
}

/// `plannerLiveCostKindsRefresh` (planner-live-cost-kinds).
#[test]
fn live_cost_kinds_refresh() {
    let t = tun();
    let mut p = plan_of((0, 0), 3000, vec![cand(U::Infantry, 0, false), cand(U::Tank, 3000, false)], vec![0]);
    let mixed = p.has_free && p.has_paid && !p.free_only;
    update_plan_from_action_data(&t, &mut p, Some(&live_data(vec![true, false])));
    let first = p.has_free && p.has_paid && !p.free_only && p.candidates[0].enabled && !p.candidates[1].enabled;
    update_plan_from_action_data(&t, &mut p, Some(&live_data(vec![false, true])));
    assert!(mixed && first);
    assert!(p.has_free && p.has_paid && !p.free_only && !p.candidates[0].enabled && p.candidates[1].enabled);
}

/// `plannerAvoidBudgetBaseSkips`.
#[test]
fn avoid_budget_base_skips() {
    let mut t = tun();
    let air = |id: U, cost: i64| {
        let mut c = cand(id, cost, false);
        c.domain = Domain::Air;
        c
    };
    t.avoid_budget_base_skips = true;
    let sel = |t: &Tunables, plans: &mut [Plan]| select_plan_candidate(t, &baseline(), plans, 0, 5000, Some(&no_targets()));
    let mut expensive = vec![plan_of((0, 0), 1000, vec![air(U::BCopter, 3000), air(U::TCopter, 1000)], vec![0, 1])];
    assert!(sel(&t, &mut expensive) && expensive[0].selected == Some(1));
    let mut fallback = vec![plan((0, 0), 1000, air(U::BCopter, 3000))];
    assert!(sel(&t, &mut fallback) && fallback[0].selected == Some(0) && fallback[0].reserved_budget == 1000);
    let mut too_expensive = vec![plan((0, 0), 1000, air(U::BCopter, 6000))];
    assert!(!sel(&t, &mut too_expensive) && !too_expensive[0].complete);
    t.avoid_budget_base_skips = false;
    let mut disabled = vec![plan((0, 0), 1000, air(U::BCopter, 3000))];
    assert!(!sel(&t, &mut disabled) && !disabled[0].complete);
}

/// `plannerDisabledCandidateRevives` (planner-disabled-candidate-revival).
#[test]
fn disabled_candidate_revives() {
    let t = tun();
    let data = |enabled: bool| ProductionActionData {
        x: 0,
        y: 0,
        action_id: ACTION_BUILD_UNITS,
        action_available: true,
        unit_ids: vec![U::Tank],
        transaction_costs: vec![3000],
        strategic_values: vec![3000],
        enabled_list: vec![enabled],
        legal_ignoring_funds_list: Vec::new(),
    };
    let mut plans = vec![new_plan(&t, &data(false), Phase::Ordinary)];
    plans[0].reserved_budget = 3000;
    plans[0].order = vec![0];
    let deferred = plans[0].rejected.is_empty() && !select(&mut plans, 0, 5000) && !plans[0].complete;
    update_plan_from_action_data(&t, &mut plans[0], Some(&data(true)));
    assert!(deferred);
    assert!(select(&mut plans, 0, 5000) && plans[0].selected == Some(0));
}

/// `plannerTerminalLiveFailureReleases` (planner-terminal-live-failure).
#[test]
fn terminal_live_failure_releases() {
    let t = tun();
    let mut p = plan((0, 0), 1000, cand(U::Infantry, 1000, false));
    p.selected = Some(0);
    let mut st = state(vec![p]);
    let empty = ProductionActionData { x: 0, y: 0, action_id: ACTION_BUILD_UNITS, action_available: true, unit_ids: Vec::new(), transaction_costs: Vec::new(), strategic_values: Vec::new(), enabled_list: Vec::new(), legal_ignoring_funds_list: Vec::new() };
    let targets = st.turn_targets;
    let resolved = resolve_live_plan_candidate(&t, &mut st, 0, &empty, 5000, Some(&targets));
    let p = &st.plans[0];
    assert!(resolved.is_none() && p.complete && p.selected.is_none());
    assert_eq!(p.rejected, vec![0]);
    assert!(p.reserved_budget == 0 && !p.executed);
}

/// A composition entry for one of his enemy descriptors.
fn entry(t: &Tunables, d: &Desc) -> CompositionEntry {
    let s = &d.s;
    CompositionEntry {
        id: s.id,
        composition_key: d.unit_key(),
        count: 1.0,
        hp_sum: d.hp_sum,
        domain: s.domain,
        strategic_value: s.strategic_value,
        movement: s.movement,
        min_range: s.min_range,
        max_range: s.max_range,
        can_capture: s.can_capture,
        is_transporter: s.is_transporter,
        can_transport_tank: s.can_transport_tank,
        armored_damage: s.armored_damage,
        max_damage_vs_air: s.max_damage_vs_air,
        has_attack_weapon: has_attack_capability(d),
        has_attack_action: has_attack_action(d),
        is_aa_specialist: is_aa_specialist(t, d),
        maps: s.damage_maps().cloned(),
        has_direct_channel: has_direct_channel(d),
        has_indirect_channel: has_indirect_channel(d),
    }
}

/// `plannerAirBaseline(airNeed)`: one air threat (a B-Copter) the army does not cover.
fn air_baseline(air_need: f64) -> DynamicBaseline {
    let mut b = baseline();
    b.threats = vec![threat(U::BCopter, air_need, 0.0, true)];
    b.air_need = air_need;
    b.attack_air_share = 1.0;
    b
}

/// `plannerClassifiedAACandidate(id, domain, indirect, score, airCoverage)`: a candidate whose
/// anti-air roles `_scorePlanCandidates` classifies against one air threat, then given his static
/// score and coverage.
fn classified_aa(t: &Tunables, id: U, domain: Domain, indirect: bool, score: f64, air_coverage: f64) -> Candidate {
    let mut c = marginal_cand(t, id, 10000, score);
    c.domain = domain;
    let mut data = desc(id, domain, 10000.0, 5.0, if indirect { 2.0 } else { 1.0 }, if indirect { 3.0 } else { 1.0 }).damage(U::BCopter, 100.0);
    data.s.max_damage_vs_air = Some(100.0);
    data.s.armored_damage = Some(0.0);
    data.s.has_attack_weapon = Some(true);
    c.score_data = Some(data.s);
    let mut plans = vec![plan((0, 0), 10000, c)];
    let mut enemy = desc(U::BCopter, Domain::Air, 10000.0, 5.0, 1.0, 1.0).hp_sum(1.0);
    enemy.s.has_attack_weapon = Some(true);
    let mut ctx = empty_context();
    ctx.enemy_composition = vec![entry(t, &enemy)];
    ctx.threat_profile = analyze_enemy_comp(&ctx.enemy_composition);
    ctx.static_threats = vec![threat(U::BCopter, 100.0, 0.0, true)];
    ctx.static_threat_indexes = static_threat_indexes(&ctx.static_threats);
    let b = air_baseline(100.0);
    let projected = projected_turn_context(&b, &plans);
    score_plan_candidates(t, &mut plans, &mut ctx, 2, &projected, None);
    let mut c = plans.remove(0).candidates.remove(0);
    c.base_combat_score = score;
    c.static_defense_score = 0.0;
    c.static_raw_defense_score = 0.0;
    c.static_combat_factor = 1.0;
    c.offense_profile = vec![offense(0, false, score)];
    c.coverage_profile = vec![coverage(0, air_coverage)];
    c.air_coverage_delta = air_coverage;
    c
}

fn adjusted(t: &Tunables, c: &Candidate, plan: Option<&Plan>, projected: &ProjectedTurn) -> f64 {
    evaluate_marginal_purchase(t, c, plan, projected, c.transaction_cost as f64).adjusted_combat_score
}

/// `plannerAAClassificationRegressions` (planner-fighter-aa-specialist, planner-ground-aa-quota).
#[test]
fn aa_classification() {
    let t = tun();
    let fighter = classified_aa(&t, U::Fighter, Domain::Air, false, 100.0, 100.0);
    let missile = classified_aa(&t, U::Missile, Domain::Ground, true, 100.0, 100.0);
    let short = air_baseline(100.0);
    let mut covered = air_baseline(100.0);
    covered.base_air_coverage = 100.0;
    let short_projected = projected_turn_context(&short, &[]);
    let covered_projected = projected_turn_context(&covered, &[]);
    let completed_missile = executed_plan((1, 0), missile.clone());
    let targets = TurnTargets { aa_per_turn: 1.0, indirect_remaining: -1.0 };
    assert!(fighter.is_aa_specialist && !fighter.counts_toward_aa_target);
    assert!(adjusted(&t, &fighter, None, &short_projected) > adjusted(&t, &fighter, None, &covered_projected));
    assert!(!turn_saturated_skipped(&fighter, core::slice::from_ref(&completed_missile), Some(&targets)));
    assert!(missile.is_aa_specialist && missile.counts_toward_aa_target);
    assert!(adjusted(&t, &missile, None, &short_projected) > adjusted(&t, &missile, None, &covered_projected));
    assert!(turn_saturated_skipped(&missile, core::slice::from_ref(&completed_missile), Some(&targets)));
}

/// `plannerNegativeUtilityRegressions` (planner-negative-cost-ordering).
#[test]
fn negative_utility() {
    let t = tun();
    let cheap = marginal_cand(&t, U::Infantry, 10000, -100.0);
    let expensive = marginal_cand(&t, U::Mech, 30000, -100.0);
    let mut equal = vec![plan_of((0, 0), 30000, vec![cheap.clone(), expensive.clone()], vec![1, 0])];
    assert!(select(&mut equal, 0, 30000) && equal[0].selected == Some(0));
    let less_bad = marginal_cand(&t, U::Recon, 30000, -50.0);
    let worse = marginal_cand(&t, U::Tank, 10000, -100.0);
    let mut ranked = vec![plan_of((0, 0), 30000, vec![worse.clone(), less_bad.clone()], vec![0, 1])];
    assert!(select(&mut ranked, 0, 30000) && ranked[0].selected == Some(1));
    assert_eq!((cheap.purchase_utility, expensive.purchase_utility, less_bad.purchase_utility, worse.purchase_utility), (-100.0, -100.0, -50.0, -100.0));
}

/// `plannerCoverageBeforeDefenseRegression` (planner-coverage-before-defense).
#[test]
fn coverage_before_defense() {
    let t = tun();
    let mut c = marginal_cand(&t, U::Tank, 10000, 10.0);
    c.static_defense_score = 90.0;
    c.static_raw_defense_score = 90.0;
    c.offense_profile = vec![offense(0, false, 100.0)];
    c.coverage_profile = vec![coverage(0, 100.0)];
    let mut unsaturated = baseline();
    unsaturated.threats = vec![threat(U::MdTank, 100.0, 0.0, false)];
    let mut saturated = unsaturated.clone();
    saturated.threats[0].base_coverage = 1000.0;
    assert!(adjusted(&t, &c, None, &projected_turn_context(&unsaturated, &[])) > 0.0);
    assert!(adjusted(&t, &c, None, &projected_turn_context(&saturated, &[])) < 0.0);
}

fn static_threat(id: U, coverage_delta: f64, static_contribution: f64, phantom: bool) -> StaticThreat {
    StaticThreat { id, coverage_key: UnitKey { owner: None, kind: id, value: None }, need: 0.0, coverage_delta, static_contribution, phantom }
}

/// `plannerOffenseProfileRegressions` (planner-offense-phantoms-one-slot,
/// -duplicate-composition-slots, -real-survives-phantom-cap, -independent-profile-bounds (the
/// length bound; `_validOffenseProfile` is state validation), -fourth-enters-top-three,
/// -neutral-gap-reconstruction).
#[test]
fn offense_profiles() {
    let t = tun();
    // "#duplicate", "#other", "#third", "#fourth", "#phantom-a", "#phantom-b".
    let ids = [U::Infantry, U::Mech, U::Recon, U::Tank, U::Artillery, U::Rocket];
    let indexes: BTreeMap<U, usize> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let evaluation = StaticEvaluation {
        threat_profile: vec![
            static_threat(ids[0], 30.0, 100.0, false),
            static_threat(ids[0], 20.0, 90.0, false),
            static_threat(ids[1], 25.0, 80.0, false),
            static_threat(ids[2], 15.0, 70.0, false),
            static_threat(ids[3], 10.0, 60.0, false),
            static_threat(ids[4], 20.0, 85.0, true),
            static_threat(ids[5], 20.0, 75.0, true),
        ],
        ..StaticEvaluation::default()
    };
    let offense_profile = compact_offense_profile(&t, &evaluation, &indexes);
    let coverage_profile = compact_coverage_profile(&t, &evaluation, &indexes);
    let limit = coverage_profile_limit(&t);

    let real = [100.0, 90.0, 80.0, 70.0];
    let phantom_count = limit + 3;
    assert!(real.len() + phantom_count <= U::COUNT);
    let mut overflow = StaticEvaluation::default();
    let mut overflow_indexes = BTreeMap::new();
    for (i, &r) in real.iter().enumerate() {
        overflow_indexes.insert(U::ALL[i], i);
        overflow.threat_profile.push(static_threat(U::ALL[i], r, r, false));
    }
    for p in 0..phantom_count {
        let id = U::ALL[real.len() + p];
        overflow_indexes.insert(id, real.len() + p);
        overflow.threat_profile.push(static_threat(id, 1000.0 + p as f64, 1000.0 + p as f64, true));
    }
    let overflow_offense = compact_offense_profile(&t, &overflow, &overflow_indexes);
    let overflow_real = overflow_offense.iter().filter(|e| !e.phantom).count();
    let retained_phantoms = overflow_offense.iter().filter(|e| e.phantom).count();
    let mut overflow_candidate = marginal_cand(&t, U::Neotank, 10000, 1.0);
    overflow_candidate.offense_profile = overflow_offense.clone();
    let mut overflow_baseline = baseline();
    overflow_baseline.threats = (0..real.len() + phantom_count).map(|i| threat(U::ALL[i], 100.0, 100.0, false)).collect();
    let overflow_projected = projected_turn_context(&overflow_baseline, &[]);
    let mut top: Vec<f64> = real.to_vec();
    top.push(1000.0 + phantom_count as f64 - 1.0);
    overflow_candidate.base_combat_score = sum_top_n(&top, &t.top_n_weights);
    let overflow_neutral = projected_combat_score(&t, &overflow_candidate, &overflow_projected);

    let mut candidate = marginal_cand(&t, U::Neotank, 10000, 1.0);
    candidate.offense_profile = offense_profile.clone();
    candidate.coverage_profile = coverage_profile.clone();
    candidate.static_defense_score = 20.0;
    candidate.static_raw_defense_score = 20.0;
    let mut b = baseline();
    b.threats = (0..6).map(|i| threat(U::ALL[i], 100.0, 100.0, false)).collect();
    let mut projected = projected_turn_context(&b, &[]);
    let canonical_offense = sum_top_n(&[100.0, 90.0, 80.0, 70.0, 60.0, 85.0], &t.top_n_weights);
    candidate.base_combat_score = combat_score_from_components(canonical_offense, 20.0, 20.0);
    let neutral = projected_combat_score(&t, &candidate, &projected);
    let mut phantom_only = candidate.clone();
    phantom_only.static_defense_score = 0.0;
    phantom_only.static_raw_defense_score = 0.0;
    phantom_only.offense_profile = vec![offense(0, false, 100.0), offense(4, true, 85.0), offense(5, true, 75.0)];
    let phantom_score = projected_combat_score(&t, &phantom_only, &projected);
    let mut saturated = candidate.clone();
    saturated.static_defense_score = 0.0;
    saturated.static_raw_defense_score = 0.0;
    saturated.offense_profile = vec![offense(0, false, 100.0), offense(1, false, 90.0), offense(2, false, 80.0), offense(3, false, 70.0)];
    projected.coverage_by_threat[0] = 10000.0;
    let adjusted_first = 100.0 * coverage_gap_factor(&t, 10000.0, 100.0, saturated.strategic_value as f64);
    let saturated_score = projected_combat_score(&t, &saturated, &projected);
    let expected_saturated = sum_top_n(&[adjusted_first, 90.0, 80.0, 70.0], &t.top_n_weights);
    let truncated = sum_top_n(&[adjusted_first, 90.0, 80.0], &t.top_n_weights);
    let duplicate_slots = offense_profile.iter().filter(|e| e.threat_index == 0 && !e.phantom).count();
    let duplicate_coverage = coverage_profile.iter().filter(|e| e.threat_index == 0).count();

    assert!(almost(phantom_score, sum_top_n(&[100.0, 85.0], &t.top_n_weights)), "phantoms");
    assert!(duplicate_slots == 2 && duplicate_coverage == 1, "duplicates");
    assert!(overflow_real == real.len() && retained_phantoms == limit, "realCapacity");
    assert!(overflow_offense.len() <= limit * 2, "bounded");
    assert!(offense_profile.len() > t.top_n_weights.len() && offense_profile.len() as f64 <= t.max_coverage_profile_entries, "lateMatchup");
    assert!(almost(saturated_score, expected_saturated) && saturated_score > truncated, "lateMatchup");
    assert!(almost(neutral, candidate.base_combat_score) && almost(overflow_neutral, overflow_candidate.base_combat_score), "neutral");
}

/// `plannerThirdIndirectRegression` (planner-third-indirect-penalty).
#[test]
fn third_indirect() {
    let t = tun();
    let mut c = marginal_cand(&t, U::Artillery, 6000, 100.0);
    c.is_indirect = true;
    let mut second = baseline();
    second.fielded_roles.indirect = 1.0;
    let mut third = baseline();
    third.fielded_roles.indirect = 2.0;
    assert!(almost(adjusted(&t, &c, None, &projected_turn_context(&second, &[])), 100.0));
    assert!(almost(adjusted(&t, &c, None, &projected_turn_context(&third, &[])), 100.0 * t.indirect_role_stack_factor));
}

/// `plannerFerryMarginalRegressions` (planner-canonical-ferry-modifiers).
#[test]
fn ferry_marginal() {
    let t = tun();
    let mut ferry = marginal_cand(&t, U::Lander, 12000, 100.0);
    ferry.is_transporter = true;
    ferry.can_transport_tank = true;
    ferry.is_ground_ferry = true;
    ferry.ferry_capacity = 1.0;
    let mut demand = baseline();
    demand.tank_ferry_tanks = 2.0;
    let first = adjusted(&t, &ferry, None, &projected_turn_context(&demand, &[]));
    let second = adjusted(&t, &ferry, None, &projected_turn_context(&demand, &[executed_plan((0, 0), ferry.clone())]));
    let expected_first = 100.0 * t.island_tank_ferry_demand_boost;
    assert!(almost(first, expected_first));
    assert!(almost(second, expected_first * t.island_transport_diversity * t.same_turn_duplicate_factor));
}

/// `plannerMarginalRegressions` (planner-same-turn-duplicate-damping,
/// -duplicate-demand-survives, -projected-aa-coverage, -cross-type-indirect-saturation,
/// -exact-indirect-stack).
#[test]
fn marginal_regressions() {
    let t = tun();
    let first = classified_aa(&t, U::Fighter, Domain::Air, false, 100.0, 100.0);
    let second = classified_aa(&t, U::Fighter, Domain::Air, false, 100.0, 100.0);
    let alternative = marginal_cand(&t, U::Bomber, 10000, 70.0);
    let mut choice = plan_of((1, 0), 10000, vec![second.clone(), alternative], vec![0, 1]);
    choice.value_reach = 10000;
    let air = air_baseline(100.0);
    let mut plans = vec![executed_plan((0, 0), first), choice];
    let mut before_plans = plans.clone();
    before_plans[0].executed = false;
    before_plans[0].complete = false;
    before_plans[0].selected = None;
    let before_projected = projected_turn_context(&air, &before_plans);
    let after_projected = projected_turn_context(&air, &plans);
    let aa_before = adjusted(&t, &second, Some(&plans[1]), &before_projected);
    let aa_after = adjusted(&t, &second, Some(&plans[1]), &after_projected);
    let duplicate_damped = select_plan_candidate(&t, &air, &mut plans, 1, 10000, Some(&no_targets())) && plans[1].selected == Some(1) && !plans[1].rejected.contains(&0);
    assert!(duplicate_damped, "duplicateDamped");

    let demanded_first = classified_aa(&t, U::Fighter, Domain::Air, false, 500.0, 100.0);
    let demanded_second = classified_aa(&t, U::Fighter, Domain::Air, false, 500.0, 100.0);
    let weak_alternative = marginal_cand(&t, U::Bomber, 10000, 10.0);
    let mut demanded_choice = plan_of((1, 0), 10000, vec![demanded_second, weak_alternative], vec![0, 1]);
    demanded_choice.value_reach = 10000;
    let demand = air_baseline(1000.0);
    let mut demanded = vec![executed_plan((0, 0), demanded_first), demanded_choice];
    assert!(select_plan_candidate(&t, &demand, &mut demanded, 1, 10000, Some(&no_targets())) && demanded[1].selected == Some(0), "duplicatePossible");

    assert!(after_projected.air_coverage == 100.0 && aa_after < aa_before, "projectedAA");

    let mut roles = baseline();
    roles.fielded_roles.indirect = t.indirect_role_free_count;
    let mut artillery = marginal_cand(&t, U::Artillery, 6000, 100.0);
    artillery.is_indirect = true;
    let mut missile = marginal_cand(&t, U::Missile, 6000, 100.0);
    missile.is_indirect = true;
    let role_after = projected_turn_context(&roles, &[executed_plan((0, 0), artillery)]);
    let before = adjusted(&t, &missile, None, &projected_turn_context(&roles, &[]));
    let after = adjusted(&t, &missile, None, &role_after);
    assert!(role_after.built_this_turn_by_id[U::Missile as usize] == 0.0 && after < before, "crossIndirect");

    let mut exact_first = marginal_cand(&t, U::Rocket, 6000, 100.0);
    exact_first.is_indirect = true;
    exact_first.indirect_stacked = true;
    let exact_second = exact_first.clone();
    let b = baseline();
    let exact_projected = projected_turn_context(&b, &[executed_plan((0, 0), exact_first)]);
    let exact_after = adjusted(&t, &exact_second, None, &exact_projected);
    assert!(exact_projected.built_this_turn_by_id[U::Rocket as usize] == 1.0, "exactIndirect");
    assert!(almost(exact_after, exact_second.base_combat_score * t.same_turn_duplicate_factor * t.indirect_stack_penalty), "exactIndirect");
}

/// `plannerSavingContext(futureScore, futureDeploymentTurns, immediateCoverage, futureCoverage,
/// futureEnabled)`: one air plan with an immediate buy (22000, here a Bomber) and a future one
/// (28000, here a Stealth) against one armored threat (a Tank) nothing covers.
fn saving_context(t: &Tunables, future_score: f64, future_turns: f64, immediate_coverage: f64, future_coverage: f64, future_enabled: bool) -> (Vec<Plan>, DynamicBaseline, PlanningContext) {
    let mut immediate = marginal_cand(t, U::Bomber, 22000, 300.0);
    immediate.domain = Domain::Air;
    immediate.deployment_known = true;
    immediate.deployment_turns = 1.0;
    immediate.offense_profile = vec![offense(0, false, 300.0)];
    immediate.coverage_profile = vec![coverage(0, immediate_coverage)];
    let mut future = marginal_cand(t, U::Stealth, 28000, future_score);
    future.domain = Domain::Air;
    future.enabled = future_enabled;
    future.legal_ignoring_funds = true;
    future.deployment_known = true;
    future.deployment_turns = future_turns;
    future.offense_profile = vec![offense(0, false, future_score)];
    future.coverage_profile = vec![coverage(0, future_coverage)];
    let mut p = plan_of((0, 0), 22000, vec![immediate, future], vec![1, 0]);
    p.value_reach = 28000;
    let mut b = baseline();
    b.threats = vec![threat(U::Tank, 100.0, 0.0, false)];
    (vec![p], b, empty_context())
}

/// `plannerSharedFutureBudgetRegression`.
fn shared_future_budget(t: &Tunables) -> (bool, bool) {
    let mut forced = marginal_cand(t, U::MegaTank, 28000, 1000.0);
    forced.domain = Domain::Air;
    forced.enabled = false;
    forced.legal_ignoring_funds = true;
    forced.offense_profile = vec![offense(0, false, 1000.0)];
    forced.coverage_profile = vec![coverage(0, 100.0)];
    let mut first_sibling = marginal_cand(t, U::BCopter, 3000, 100.0);
    first_sibling.domain = Domain::Air;
    let mut second_sibling = first_sibling.clone();
    second_sibling.id = U::TCopter;
    let plans = vec![plan((0, 0), 0, forced.clone()), plan((1, 0), 0, first_sibling), plan((2, 0), 0, second_sibling)];
    let mut b = baseline();
    b.threats = vec![threat(U::Neotank, 100.0, 0.0, false)];
    let ctx = empty_context();
    let projected = projected_turn_context(&b, &plans);
    let answer = CounterAnswer { plan_index: 0, candidate_index: 0, cost: 28000, coverage_gain: 0.0, turns_needed: 0.0, utility: 0.0 };
    let opportunity = counter_lineup_opportunity(t, &ctx, &plans, 32000, &projected, 0, Some(&answer), None);
    let answers = future_counter_answers(t, &ctx, &plans, 0, 4000, 32000, &projected, 28000, 1.0, 100.0, None);
    (
        opportunity.feasible && opportunity.total_spent <= 32000 && opportunity.total_spent - forced.transaction_cost <= 4000,
        !forced.enabled && answers.len() == 1 && answers[0].candidate_index == 0,
    )
}

/// `plannerCanonicalSavingRegressions` (planner-counter-buys-better-now,
/// -counter-heavy-remains-valid, -counter-shared-future-budget,
/// -counter-future-legal-unaffordable, -counter-relevant-future-coverage).
#[test]
fn canonical_saving() {
    let mut t = tun();
    t.save_for_counters = true;
    t.counter_save_min_day = 1.0;
    t.counter_save_max_turns = 1.0;
    t.counter_utility_worth_ratio = 1.25;
    t.save_delay_utility_tax = 0.25;
    let hold = |plans: &[Plan], b: &DynamicBaseline, ctx: &PlanningContext| counter_saving(&t, ctx, plans, &projected_turn_context(b, plans), 22000, 6000, 5, None);
    let target = |plans: &[Plan], b: &DynamicBaseline, ctx: &PlanningContext| counter_target(&t, ctx, plans, &projected_turn_context(b, plans), 22000, 6000, 1.0, None);

    let (mut plans, b, ctx) = saving_context(&t, 330.0, 4.0, 30.0, 100.0, true);
    let immediate_hold = hold(&plans, &b, &ctx);
    let immediate_selected = select_plan_candidate(&t, &b, &mut plans, 0, 22000, Some(&no_targets())) && plans[0].selected == Some(0);
    assert!(immediate_hold == 0 && immediate_selected, "immediate");
    let (plans, b, ctx) = saving_context(&t, 1000.0, 1.0, 30.0, 100.0, true);
    assert!(hold(&plans, &b, &ctx) > 0, "heavy");
    let (shared_budget, future_legal) = shared_future_budget(&t);
    assert!(shared_budget, "sharedBudget");
    assert!(future_legal, "futureLegal");
    let (plans, b, ctx) = saving_context(&t, 1000.0, 1.0, 60.0, 60.0, false);
    let generic = target(&plans, &b, &ctx);
    let (plans, b, ctx) = saving_context(&t, 1000.0, 1.0, 60.0, 100.0, false);
    let relevant = target(&plans, &b, &ctx);
    assert!(generic == 0 && relevant == 28000 && !plans[0].candidates[1].enabled, "relevantCoverage");
}

/// `plannerCounterPlanOrderRegression` (planner-counter-plan-order-invariant). His keys
/// "order-best" < "order-first" become (0, 0) and (1, 0).
#[test]
fn counter_plan_order() {
    let t = tun();
    let make = |key: Pos, ids: [U; 3], current_score: f64| {
        let mut current = marginal_cand(&t, ids[0], 7000, current_score);
        current.coverage_profile = vec![coverage(0, 10.0)];
        let cheap = marginal_cand(&t, ids[1], 3000, -10.0);
        let mut future = marginal_cand(&t, ids[2], 10000, 1000.0);
        future.enabled = false;
        future.legal_ignoring_funds = true;
        future.coverage_profile = vec![coverage(0, 100.0)];
        plan_of(key, 0, vec![current, cheap, future], vec![0, 2, 1])
    };
    let evaluate = |plans: &[Plan]| {
        let mut b = baseline();
        b.threats = vec![threat(U::Battleship, 100.0, 0.0, false)];
        let projected = projected_turn_context(&b, plans);
        let ctx = empty_context();
        let targets = no_targets();
        (counter_lineup_opportunity(&t, &ctx, plans, 4000, &projected, 0, None, Some(&targets)), counter_target(&t, &ctx, plans, &projected, 4000, 6000, 1.0, Some(&targets)))
    };
    let first = make((1, 0), [U::Tank, U::Infantry, U::Neotank], 100.0);
    let best = make((0, 0), [U::MdTank, U::Mech, U::MegaTank], 200.0);
    let (forward, forward_target) = evaluate(&[first.clone(), best.clone()]);
    let (reverse, reverse_target) = evaluate(&[best, first]);
    assert!(forward.lineup.len() == 1 && forward.lineup[0].0 == (0, 0));
    assert_eq!(forward.lineup, reverse.lineup);
    assert!(almost(forward.total_utility, reverse.total_utility) && forward.total_spent == reverse.total_spent);
    assert!(forward_target == 10000 && reverse_target == forward_target);
}

/// `plannerCounterCostTieRegressions` (planner-counter-same-plan-cheaper-tie,
/// -counter-cross-plan-cheaper-tie, -counter-cheaper-preserves-sibling,
/// -counter-cost-tie-order-invariant). His keys become positions in his keys' string order.
#[test]
fn counter_cost_ties() {
    let t = tun();
    let targets = no_targets();
    let b = baseline();
    let evaluate = |plans: &[Plan], surplus: i64| counter_lineup_opportunity(&t, &empty_context(), plans, surplus, &projected_turn_context(&b, plans), 0, None, Some(&targets));
    let mc = |id: U, cost: i64, score: f64| marginal_cand(&t, id, cost, score);

    let same = plan_of((0, 0), 0, vec![mc(U::Tank, 1000, 100.0), mc(U::Recon, 500, 100.0)], vec![0, 1]);
    let same_plans = vec![same];
    let projected = projected_turn_context(&b, &same_plans);
    let same_best = counter_best_plan_candidate(&t, &empty_context(), &same_plans[0], 1000, &projected, true, Some(&targets));
    assert!(same_best.candidate_index == Some(1) && same_best.cost == 500, "samePlan");

    // "cross-cheap-plan" < "cross-expensive-plan".
    let cross_cheap = plan_of((0, 0), 0, vec![mc(U::Mech, 500, 100.0)], vec![0]);
    let cross_expensive = plan_of((1, 0), 0, vec![mc(U::MdTank, 1000, 100.0)], vec![0]);
    let cross_forward = evaluate(&[cross_expensive.clone(), cross_cheap.clone()], 0);
    let cross_reverse = evaluate(&[cross_cheap, cross_expensive], 0);
    let expected_cross = vec![((0, 0), U::Mech), ((1, 0), U::MdTank)];
    assert_eq!(cross_forward.lineup, expected_cross, "crossPlan");

    // "sibling-choice-plan" < "sibling-positive-plan".
    let choice = plan_of((0, 0), 0, vec![mc(U::Tank, 1000, 100.0), mc(U::Recon, 500, 100.0)], vec![0, 1]);
    let positive = plan_of((1, 0), 0, vec![mc(U::Infantry, 500, -10.0), mc(U::Neotank, 1000, 50.0)], vec![1, 0]);
    let sibling_forward = evaluate(&[choice.clone(), positive.clone()], 500);
    let sibling_reverse = evaluate(&[positive, choice], 500);
    let expected_sibling = vec![((0, 0), U::Recon), ((1, 0), U::Neotank)];
    assert!(sibling_forward.lineup == expected_sibling && sibling_forward.total_spent == 1500, "sibling");
    assert!(cross_reverse.lineup == expected_cross && sibling_reverse.lineup == expected_sibling, "orderInvariant");
    assert!(almost(cross_forward.total_utility, cross_reverse.total_utility) && almost(sibling_forward.total_utility, sibling_reverse.total_utility), "orderInvariant");
}

/// `plannerCounterSaturationRegressions` (planner-counter-indirect-turn-saturation,
/// -counter-ground-aa-turn-saturation).
#[test]
fn counter_saturation() {
    let t = tun();
    let (mut plans, b, ctx) = saving_context(&t, 1000.0, 1.0, 0.0, 100.0, false);
    plans[0].candidates[1].is_indirect = true;
    let projected = projected_turn_context(&b, &plans);
    let indirect_target = counter_target(&t, &ctx, &plans, &projected, 22000, 6000, 1.0, Some(&TurnTargets { aa_per_turn: -1.0, indirect_remaining: 0.0 }));
    let exempt_target = counter_target(&t, &ctx, &plans, &projected, 22000, 6000, 1.0, Some(&no_targets()));
    assert!(indirect_target == 0 && exempt_target == 28000, "indirect");

    let (mut plans, b, ctx) = saving_context(&t, 1000.0, 1.0, 0.0, 100.0, false);
    plans[0].candidates[1].counts_toward_aa_target = true;
    let mut completed = marginal_cand(&t, U::AntiAir, 8000, 100.0);
    completed.counts_toward_aa_target = true;
    plans.push(executed_plan((1, 0), completed));
    let projected = projected_turn_context(&b, &plans);
    let aa_target = counter_target(&t, &ctx, &plans, &projected, 22000, 6000, 1.0, Some(&TurnTargets { aa_per_turn: 1.0, indirect_remaining: -1.0 }));
    assert!(projected.completed_build_counts.ground_aa == 1.0 && aa_target == 0, "antiAir");
}

/// `plannerFutureLegalityRegression` (planner-counter-explicit-future-legality).
#[test]
fn future_legality() {
    let t = tun();
    let data = |explicit: Vec<bool>| ProductionActionData {
        x: 0,
        y: 0,
        action_id: ACTION_BUILD_UNITS,
        action_available: true,
        unit_ids: vec![U::Battleship],
        transaction_costs: vec![28000],
        strategic_values: vec![28000],
        enabled_list: vec![false],
        legal_ignoring_funds_list: explicit,
    };
    assert!(!copy_production_candidates(&t, &data(Vec::new()))[0].legal_ignoring_funds);
    assert!(copy_production_candidates(&t, &data(vec![true]))[0].legal_ignoring_funds);
    assert!(!copy_production_candidates(&t, &data(vec![false]))[0].legal_ignoring_funds);
}

/// `plannerStateReconstructionRegressions` (planner-executed-counted-once; the round trip is
/// state persistence): an executed build counts once in the projection, and selection on the same
/// plans is repeatable.
#[test]
fn executed_counted_once() {
    let t = tun();
    let mut first = marginal_cand(&t, U::AntiAir, 1000, 100.0);
    first.is_aa_specialist = true;
    first.air_coverage_delta = 50.0;
    first.offense_profile = vec![offense(0, false, 100.0)];
    first.coverage_profile = vec![coverage(0, 50.0)];
    let mut first_plan = plan((0, 0), 0, first.clone());
    first_plan.value_reach = 1000;
    first_plan.selected = Some(0);
    first_plan.executed = true;
    first_plan.complete = true;
    let alternative = marginal_cand(&t, U::Recon, 1000, 80.0);
    let second_plan = plan_of((1, 0), 1000, vec![first, alternative], vec![0, 1]);
    let mut b = baseline();
    b.threats = vec![threat(U::BCopter, 50.0, 0.0, true)];
    b.air_need = 50.0;
    b.attack_air_share = 1.0;
    let plans = vec![first_plan, second_plan];
    let projected = projected_turn_context(&b, &plans);
    assert!(projected.built_this_turn_by_id[U::AntiAir as usize] == 1.0 && projected.counts_by_id[U::AntiAir as usize] == 1.0 && projected.air_coverage == 50.0);
    let (mut a, mut c) = (plans.clone(), plans);
    assert!(select_plan_candidate(&t, &b, &mut a, 1, 1000, Some(&no_targets())));
    assert!(select_plan_candidate(&t, &b, &mut c, 1, 1000, Some(&no_targets())));
    assert_eq!(a[1].selected, c[1].selected);
}

/// `plannerLateRescanRegression` (planner-late-rescan-baseline): a later batch keeps the day's
/// baseline, and the day's executed build counts on top of it.
#[test]
fn late_rescan_baseline() {
    let t = tun();
    let c = marginal_cand(&t, U::Infantry, 1000, 100.0);
    let mut st = state(vec![executed_plan((0, 0), c)]);
    st.dynamic_baseline.as_mut().unwrap().fielded_counts = vec![(U::Infantry, 1.0)];
    let before = st.dynamic_baseline.clone();
    let mut ctx = empty_context();
    let infantry = |t: &Tunables| entry(t, &desc(U::Infantry, Domain::Ground, 1000.0, 3.0, 1.0, 1.0));
    ctx.own_composition = vec![infantry(&t), infantry(&t)];
    ensure_dynamic_baseline(&t, &mut st, &ctx);
    assert_eq!(st.dynamic_baseline, before);
    let projected = projected_turn_context(st.dynamic_baseline.as_ref().unwrap(), &st.plans);
    assert!(projected.counts_by_id[U::Infantry as usize] == 2.0 && projected.built_this_turn_by_id[U::Infantry as usize] == 1.0);
}

/// `plannerPolicyRegressions` (planner-turn-one-capturer-precedence, -urgent-ferry-precedence,
/// -negative-scorer-skip, -max-indirect-cap, -blocked-capturer-reserve).
#[test]
fn policy() {
    let t = tun();
    let mut capper = cand(U::Infantry, 1000, true);
    capper.turn_one_priority = true;
    let mut plans = vec![plan_of((0, 0), 1000, vec![capper, marginal_cand(&t, U::Recon, 1000, 1000.0)], vec![1, 0])];
    assert!(select(&mut plans, 0, 1000) && plans[0].selected == Some(0), "capper");

    let mut ferry = cand(U::APC, 1000, false);
    ferry.is_transporter = true;
    ferry.urgent_ferry = true;
    let mut plans = vec![plan_of((0, 0), 1000, vec![ferry, marginal_cand(&t, U::Recon, 1000, 1000.0)], vec![1, 0])];
    assert!(select(&mut plans, 0, 1000) && plans[0].selected == Some(0), "ferry");

    let mut plans = vec![plan_of((0, 0), 1000, vec![marginal_cand(&t, U::Tank, 1000, -100.0), marginal_cand(&t, U::Recon, 1000, 10.0)], vec![0, 1])];
    assert!(select(&mut plans, 0, 1000) && plans[0].selected == Some(1), "negative");

    let mut built = marginal_cand(&t, U::Artillery, 1000, 100.0);
    built.is_indirect = true;
    let mut capped = marginal_cand(&t, U::Rocket, 1000, 1000.0);
    capped.is_indirect = true;
    let mut plans = vec![executed_plan((0, 0), built), plan_of((1, 0), 1000, vec![capped, marginal_cand(&t, U::Recon, 1000, 10.0)], vec![0, 1])];
    let targets = TurnTargets { aa_per_turn: -1.0, indirect_remaining: 1.0 };
    assert!(select_plan_candidate(&t, &baseline(), &mut plans, 1, 1000, Some(&targets)) && plans[1].selected == Some(1), "hardCap");

    // His stub factory at (4, 4) lists one ground capturer (1000) and has a unit on it.
    let mut t = tun();
    t.reserve_blocked_factories = true;
    let mut s = board(6, 6);
    put_building(&mut s, (4, 4), BASE, ME);
    put_unit(&mut s, ME, U::Infantry, (4, 4));
    allow_only(&mut s, &[U::Infantry]);
    let status = blocked_production_status(&t, &s, ME, &[(4, 4)], &[], &[]);
    assert!(status.count == 1 && status.capper_reserve == 1000, "blockedReserve");
}

/// `plannerDeploymentOrderRegression` (planner-deployment-order-independent): with one path query
/// allowed, no candidate keeps a deployment estimate whatever the order, and the cheaper of two
/// equal scorers wins. His fast and slow units (9000, 10000) are a Recon and a Tank; the threat a
/// Md. Tank at (5, 5) on a 6 x 6 board.
#[test]
fn deployment_order_independent() {
    let mut t = tun();
    t.max_deployment_path_queries = 1.0;
    let mut s = board(6, 6);
    put_unit(&mut s, ENEMY, U::MdTank, (5, 5));
    let run = |ids: [U; 2]| {
        let candidates: Vec<Candidate> = ids
            .iter()
            .map(|&id| {
                let mut c = marginal_cand(&t, id, if id == U::Recon { 9000 } else { 10000 }, 100.0);
                c.strategic_value = 10000;
                let mut data = desc(id, Domain::Ground, 10000.0, 5.0, 1.0, 1.0).damage(U::MdTank, 100.0);
                data.s.has_attack_weapon = Some(true);
                c.score_data = Some(data.s);
                c
            })
            .collect();
        let mut plans = vec![plan_of((0, 0), 10000, candidates, vec![0, 1])];
        let mut b = baseline();
        b.threats = vec![threat(U::MdTank, 100.0, 0.0, false)];
        let enemy = desc(U::MdTank, Domain::Ground, 10000.0, 5.0, 1.0, 1.0).hp_sum(1.0);
        let mut ctx = empty_context();
        ctx.enemy_composition = vec![entry(&t, &enemy)];
        ctx.threat_profile = analyze_enemy_comp(&ctx.enemy_composition);
        ctx.static_threats = b.threats.clone();
        ctx.static_threat_indexes = static_threat_indexes(&ctx.static_threats);
        ctx.deployment_enemies = vec![(U::MdTank, 5, 5)];
        ctx.deployment_tiles = 36;
        let projected = projected_turn_context(&b, &plans);
        score_plan_candidates(&t, &mut plans, &mut ctx, 2, &projected, Some(&DeploymentSystem { s: &s, me: ME }));
        let selected = select_plan_candidate(&t, &b, &mut plans, 0, 10000, Some(&no_targets()));
        let id = if selected { plans[0].selected.map(|i| plans[0].candidates[i].id) } else { None };
        let fallback = ctx.deployment_budget_exhausted && !plans[0].candidates[0].deployment_known && !plans[0].candidates[1].deployment_known;
        (id, fallback)
    };
    let forward = run([U::Recon, U::Tank]);
    let reverse = run([U::Tank, U::Recon]);
    assert!(forward.1 && reverse.1);
    assert!(forward.0 == reverse.0 && forward.0 == Some(U::Recon));
}

/// `plannerDeploymentRegressions` (planner-factory-specific-deployment,
/// -terrain-aware-deployment, -deployment-turn-boundaries, -indirect-setup-delay,
/// -deployment-unknown-fallback), on his cleared all-plains map (8 x 8 here), with the
/// translations named at the top of this file.
#[test]
fn deployment_regressions() {
    let t = tun();
    let (w, h) = (8u16, 8u16);
    let s = board(w, h);
    let nodes = (w as usize) * (h as usize);
    let est = |s: &State, start: Pos, kind: U, target: Pos, min: i64, max: i64, indirect: bool, nodes: usize| estimate_counterpoint_deployment_turns(s, ME, start, kind, target, min, max, indirect, nodes);
    let rear_turns = est(&s, (0, 0), U::Neotank, (w - 1, h - 1), 1, 1, false, nodes);
    let front_turns = est(&s, (w - 3, h - 2), U::Neotank, (w - 1, h - 1), 1, 1, false, nodes);
    let b = baseline();
    let projected = projected_turn_context(&b, &[]);
    let mut rear = marginal_cand(&t, U::Neotank, 22000, 300.0);
    rear.deployment_known = rear_turns > 0;
    rear.deployment_turns = rear_turns.max(0) as f64;
    let mut front = rear.clone();
    front.deployment_known = front_turns > 0;
    front.deployment_turns = front_turns.max(0) as f64;
    let utility = |c: &Candidate| evaluate_marginal_purchase(&t, c, None, &projected, c.transaction_cost as f64).purchase_utility;
    assert!(rear_turns > front_turns && front_turns > 0 && utility(&front) > utility(&rear), "factorySpecific");

    // Tires against treads at the same movement (5): Rockets and Artillery.
    let tire_turns = est(&s, (0, 1), U::Rocket, (w - 1, 1), 1, 1, false, nodes);
    let tread_turns = est(&s, (0, 1), U::Artillery, (w - 1, 1), 1, 1, false, nodes);
    assert!(tire_turns > tread_turns && tread_turns > 0, "terrainMovement");

    // Infantry (3 points) over Mountains (2 each, the whole board as his stub's terrain): one
    // tile a turn.
    let mut mountains = board(w, h);
    mountains.terrain = vec![2; w as usize * h as usize];
    let boundary_three = est(&mountains, (0, 0), U::Infantry, (4, 0), 1, 1, false, nodes);
    // A wall Infantry cannot cross.
    let mut walled = board(w, h);
    for y in 0..h as usize {
        walled.terrain[y * w as usize + 1] = 28;
    }
    let boundary_blocked = est(&walled, (0, 0), U::Infantry, (2, 0), 1, 1, false, nodes);
    let boundary_two = est(&s, (0, 0), U::Infantry, (3, 0), 1, 1, false, nodes);
    assert!(boundary_three == 3 && boundary_blocked == DEPLOYMENT_UNREACHABLE && boundary_two == 1, "turnBoundaries {boundary_three} {boundary_blocked} {boundary_two}");

    let moved_indirect = est(&s, (0, 2), U::Artillery, (w - 1, 2), 2, 3, true, nodes);
    let moved_direct = est(&s, (0, 2), U::Artillery, (w - 1, 2), 2, 3, false, nodes);
    let already_in_range = est(&s, (w - 3, 2), U::Artillery, (w - 1, 2), 2, 3, true, nodes);
    assert!(moved_indirect == moved_direct + 1 && moved_direct > 0 && already_in_range == 1, "indirectSetup");

    let unknown = est(&s, (0, 1), U::Neotank, (w - 1, 1), 1, 1, false, 1);
    let mut fallback = marginal_cand(&t, U::Tank, 10000, 100.0);
    fallback.intrinsic_mobility_factor = 0.6;
    fallback.deployment_known = false;
    let evaluation = evaluate_marginal_purchase(&t, &fallback, None, &projected, 10000.0);
    assert!(unknown == DEPLOYMENT_UNKNOWN && evaluation.adjusted_combat_score.is_finite() && evaluation.purchase_utility.is_finite(), "unknownFallback");
    assert!(almost(evaluation.adjusted_combat_score, fallback.base_combat_score * 0.6), "unknownFallback");
}

// ----- the board cases: characterizeProductionDiscovery, characterizeCounterpointProduction's
// engine cases and fixtures/production_cases.json -----

/// One decision on a board, as `choose` runs it, with the given random stream; returns the
/// decision and every build the scan tried.
fn decide_on(s: &State, rng: PlannerRng) -> (Decision, Vec<(Pos, U, i64)>) {
    let t = tun();
    let units: Vec<&libaw::Unit> = crate::board::on_map(s).filter(|u| u.owner == ME).collect();
    let enemies: Vec<&libaw::Unit> = crate::board::on_map(s).filter(|u| u.owner != ME).collect();
    let buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(ME)).map(|(&p, _)| p).collect();
    let enemy_buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner != Some(ME)).map(|(&p, _)| p).collect();
    let inputs = PhaseInputs { s, me: ME, buildings: &buildings, units: &units, enemy_units: &enemies, enemy_buildings: &enemy_buildings };
    let mut attempts = Vec::new();
    let mut legal = |at: Pos, kind: U, cost: i64| {
        attempts.push((at, kind, cost));
        libaw::actions::is_legal(s, &libaw::actions::Action::Build { at, kind })
    };
    let d = decide(&t, &inputs, &inputs, &mut IslandMaps::new(), rng, &mut legal);
    (d, attempts)
}

fn choose_on(s: &State) -> Option<(Pos, U)> {
    let enemies: Vec<&libaw::Unit> = crate::board::on_map(s).filter(|u| u.owner != ME).collect();
    let enemy_buildings: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner != Some(ME)).map(|(&p, _)| p).collect();
    super::choose(s, ME, &enemies, &enemies, &enemy_buildings, &mut IslandMaps::new())
}

/// Builds `kind` at `at` with libaw.
fn build(s: &mut State, at: Pos, kind: U) {
    libaw::sim::step(s, &libaw::actions::Action::Build { at, kind }, &mut |_, _| 0).unwrap();
}

/// `characterizeProductionDiscovery`: his factory with a cost reduction (here Colin's prices),
/// discovery-factory-infantry, -modified-cost, -factory-available, -repeatable,
/// -funds-availability, -future-legality, -unit-limit, -occupied-output, -action-membership (a
/// city and an enemy's base list nothing).
#[test]
fn production_discovery() {
    let mut s = board(8, 8);
    put_building(&mut s, (2, 2), BASE, ME);
    put_building(&mut s, (5, 5), 34, ME);
    put_building(&mut s, (7, 7), BASE, ENEMY);
    put_unit(&mut s, ENEMY, U::Tank, (7, 0));
    s.player_mut(ME).unwrap().co = Co::Colin;
    funds(&mut s, ME, 10000);
    let data = production_action_data(&s, ME, (2, 2)).unwrap();
    let infantry = data.unit_ids.iter().position(|&k| k == U::Infantry).unwrap();
    let menu = libaw::actions::build_menu(&s, (2, 2));
    assert!(data.transaction_costs[infantry] == menu.iter().find(|m| m.0 == U::Infantry).unwrap().1 && data.transaction_costs[infantry] != 1000, "modified-cost");
    assert_eq!(data.strategic_values[infantry], data.transaction_costs[infantry], "modified-cost");
    assert!(data.action_available && data.enabled_list[infantry], "factory-available");
    let repeated = production_action_data(&s, ME, (2, 2)).unwrap();
    assert!(repeated.unit_ids == data.unit_ids && repeated.transaction_costs == data.transaction_costs && repeated.enabled_list == data.enabled_list, "repeatable");

    let mut poor = s.clone();
    funds(&mut poor, ME, 0);
    let no_funds = production_action_data(&poor, ME, (2, 2)).unwrap();
    assert!(!no_funds.action_available && !no_funds.enabled_list[infantry], "funds-availability");
    assert!(no_funds.legal_ignoring_funds_list[infantry], "future-legality");

    let mut limited = s.clone();
    put_unit(&mut limited, ME, U::Infantry, (0, 0));
    limited.unit_limit = Some(1);
    assert!(libaw::rules::at_unit_limit(&limited, ME) && !production_action_data(&limited, ME, (2, 2)).unwrap().action_available, "unit-limit");

    let mut occupied = s.clone();
    put_unit(&mut occupied, ME, U::Infantry, (2, 2));
    assert!(!production_action_data(&occupied, ME, (2, 2)).unwrap().action_available, "occupied-output");

    assert!(production_action_data(&s, ME, (5, 5)).is_none() && production_action_data(&s, ME, (7, 7)).is_none(), "action-membership");
}

/// His production board: each player a factory and an airport (his cost-reducing factory as
/// Colin's prices), the enemy's mirrored in the far corner, starting funds.
fn production_board() -> State {
    let mut s = board(10, 10);
    put_building(&mut s, (1, 1), BASE, ME);
    put_building(&mut s, (1, 3), AIRPORT, ME);
    put_building(&mut s, (9, 9), BASE, ENEMY);
    put_building(&mut s, (9, 8), AIRPORT, ENEMY);
    put_unit(&mut s, ENEMY, U::Tank, (8, 9));
    put_unit(&mut s, ENEMY, U::BCopter, (9, 7));
    for p in s.players.iter_mut() {
        p.co = Co::Colin;
        p.funds = 20000;
    }
    s
}

/// `characterizeCounterpointProduction`: planner-deferred-selection, -authoritative-actions,
/// -modified-cost, -deterministic-state (a decision's state, not its saved JSON),
/// -exact-coordinate-build, -successful-build-tracking.
#[test]
fn production_characterization() {
    let t = tun();
    let s = production_board();
    let (d, attempts) = decide_on(&s, PlannerRng::from_state(&s));
    assert!(d.prepared.special_prepared && d.prepared.ordinary_prepared);
    assert!(d.prepared.plans.iter().all(|p| p.complete || p.selected.is_none()), "deferred-selection");

    let factory = production_action_data(&s, ME, (1, 1)).unwrap();
    let airport = production_action_data(&s, ME, (1, 3)).unwrap();
    let find = |key: Pos| d.prepared.plans.iter().find(|p| p.key == key && p.phase == Phase::Ordinary).unwrap();
    let matches = |p: &Plan, data: &ProductionActionData| {
        let c = copy_production_candidates(&t, data);
        p.candidates.len() == c.len() && p.candidates.iter().zip(&c).all(|(a, b)| a.id == b.id && a.transaction_cost == b.transaction_cost && a.enabled == b.enabled)
    };
    assert!(matches(find((1, 1)), &factory) && matches(find((1, 3)), &airport), "authoritative-actions");
    assert!(factory.unit_ids.contains(&U::Infantry) && !factory.unit_ids.contains(&U::TCopter), "authoritative-actions");
    assert!(airport.unit_ids.contains(&U::TCopter) && !airport.unit_ids.contains(&U::Infantry), "authoritative-actions");
    let infantry = factory.unit_ids.iter().position(|&k| k == U::Infantry).unwrap();
    let menu_cost = libaw::actions::build_menu(&s, (1, 1)).iter().find(|m| m.0 == U::Infantry).unwrap().1;
    let factory_plan = find((1, 1));
    let plan_infantry = factory_plan.candidates.iter().find(|c| c.id == U::Infantry).unwrap();
    assert!(factory.transaction_costs[infantry] == menu_cost && menu_cost != 1000 && plan_infantry.transaction_cost == menu_cost, "modified-cost");

    let (again, again_attempts) = decide_on(&s, PlannerRng::from_state(&s));
    assert!(again.prepared == d.prepared && again.state == d.state && again.build == d.build && again_attempts == attempts, "deterministic-state");

    let (at, kind) = d.build.expect("a build");
    assert_eq!(attempts.last().map(|a| (a.0, a.1)), Some((at, kind)), "exact-coordinate-build");
    let completed = d.state.plans.iter().find(|p| p.key == at && p.phase == Phase::Ordinary && p.executed && p.complete).expect("successful-build-tracking");
    assert_eq!(completed.selected.map(|i| completed.candidates[i].id), Some(kind), "exact-coordinate-build");
    assert!(!d.prepared.plans.iter().any(|p| p.key == at && p.phase == Phase::Ordinary && p.executed), "successful-build-tracking");
}

/// production_cases.json ordinary_factory: Andy, a factory building only Infantry, 2000 funds:
/// Infantry, 1000 left.
#[test]
fn case_ordinary_factory() {
    let mut s = board(8, 8);
    put_building(&mut s, (2, 2), BASE, ME);
    put_unit(&mut s, ENEMY, U::Infantry, (7, 7));
    allow_only(&mut s, &[U::Infantry]);
    funds(&mut s, ME, 2000);
    let pick = choose_on(&s);
    assert_eq!(pick, Some(((2, 2), U::Infantry)));
    build(&mut s, (2, 2), U::Infantry);
    assert_eq!(s.player(ME).unwrap().funds, 1000);
}

/// production_cases.json modified_cost_boundary: Kanbei's Infantry costs 1200; 1200 funds build
/// it and spend everything, 1100 leave the factory empty; the transaction cost decides.
#[test]
fn case_modified_cost_boundary() {
    let mut s = board(8, 8);
    put_building(&mut s, (2, 2), BASE, ME);
    put_unit(&mut s, ENEMY, U::Infantry, (7, 7));
    allow_only(&mut s, &[U::Infantry]);
    s.player_mut(ME).unwrap().co = Co::Kanbei;
    let mut legal = s.clone();
    funds(&mut legal, ME, 1200);
    let data = production_action_data(&legal, ME, (2, 2)).unwrap();
    assert!(data.transaction_costs == vec![1200] && data.strategic_values == vec![1200] && data.enabled_list == vec![true]);
    assert_eq!(choose_on(&legal), Some(((2, 2), U::Infantry)));
    build(&mut legal, (2, 2), U::Infantry);
    assert_eq!(legal.player(ME).unwrap().funds, 0);
    let mut rejected = s.clone();
    funds(&mut rejected, ME, 1100);
    let data = production_action_data(&rejected, ME, (2, 2)).unwrap();
    assert!(!data.action_available && data.enabled_list == vec![false]);
    assert_eq!(choose_on(&rejected), None);
    assert!(rejected.unit_at(2, 2).is_none());
}

/// production_cases.json seeded_selection: Infantry, Mech and Recon, 10000 funds, seed 12648430:
/// the same seed gives the same first build.
#[test]
fn case_seeded_selection() {
    let mut s = board(8, 8);
    put_building(&mut s, (2, 2), BASE, ME);
    put_unit(&mut s, ENEMY, U::Tank, (7, 7));
    allow_only(&mut s, &[U::Infantry, U::Mech, U::Recon]);
    funds(&mut s, ME, 10000);
    let (first, _) = decide_on(&s, PlannerRng::new(12648430));
    let (second, _) = decide_on(&s, PlannerRng::new(12648430));
    assert!(first.build.is_some() && first.build == second.build);
    assert_eq!(choose_on(&s), choose_on(&s));
}
