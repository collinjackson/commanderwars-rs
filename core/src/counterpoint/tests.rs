//! Checks of the stage A functions against upstream's JavaScript. The expected numbers were
//! produced by running `__counterpointai.js` and its tunables file under node on the same inputs
//! (the fixture below, dumped by `dump_fixture`): upstream's (3205ace), and for the scores and
//! weights TheMasterCreed's at the newest fork commit ported (see the README).

extern crate std;

use super::combat::*;
use super::types::*;
use super::Tunables;
use alloc::string::String;
use alloc::vec::Vec;
use libaw::data::{tables, UnitType as U};
use std::format;

const ME: u32 = 0;
const ENEMY: u32 = 1;

fn damage(att: U, def: U) -> f64 {
    counterpoint_base_damage(att, def)
}

/// A snapshot as stage B will build it for an AWBW unit: one weapon channel, direct for range 1
/// and indirect otherwise; armored damage the lower median over `armored` (self excluded), air
/// damage the best over `air`.
fn snap(kind: U, value: f64, targets: &[U], armored: &[U], air: &[U]) -> UnitSnapshot {
    let info = tables().unit(kind);
    let (min_range, max_range) = base_range(kind);
    let armed = info.range[1] > 0;
    let direct = min_range <= 1.0;
    let mut maps = DamageMaps::default();
    for &d in targets {
        let v = damage(kind, d).max(0.0);
        maps.all[d as usize] = v;
        if armed {
            if direct {
                maps.direct[d as usize] = v;
            } else {
                maps.indirect[d as usize] = v;
            }
        }
    }
    let (has_direct, has_indirect) = if armed { (direct, !direct) } else { (min_range <= 1.0, min_range > 1.0) };
    if !armed {
        // `_legacyDamageProfile`: everything on the direct table for a range-1 unit.
        maps.direct = maps.all;
    }
    let mut readings: Vec<f64> = armored.iter().filter(|&&a| a != kind).map(|&a| damage(kind, a)).collect();
    readings.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let armored_damage = if readings.is_empty() { 0.0 } else { readings[(readings.len() - 1) / 2].max(0.0) };
    let max_air = air.iter().fold(0.0f64, |m, &a| m.max(damage(kind, a)));
    let cargo: Vec<U> = U::ALL.iter().copied().filter(|&l| libaw::rules::can_carry(kind, l)).collect();
    let is_transporter = libaw::rules::capacity(kind) > 0;
    let mut s = UnitSnapshot::bare(kind);
    s.strategic_value = value.max(1.0);
    s.domain = Domain::of(kind);
    s.movement = info.r#move as f64;
    s.min_range = min_range;
    s.max_range = max_range;
    s.can_capture = libaw::rules::is_foot(kind);
    s.is_transporter = is_transporter;
    s.cargo_ids = if is_transporter { cargo } else { Vec::new() };
    s.loading_place = libaw::rules::capacity(kind) as f64;
    s.armored_damage = Some(armored_damage);
    s.max_damage_vs_air = Some(max_air);
    let has_weapon = armed || maps.all.iter().any(|&d| d > 0.0);
    s.profile = Some(DamageProfile { maps, has_direct_channel: has_direct, has_indirect_channel: has_indirect });
    s.has_attack_weapon = Some(has_weapon);
    s.has_attack_action = Some(unit_type_has_attack_action(kind));
    let t = Tunables::default();
    s.is_aa_specialist = Some(is_aa_specialist(&t, &s));
    s
}

struct Fixture {
    candidates: Vec<UnitSnapshot>,
    own: Vec<UnitSnapshot>,
    enemy: Vec<UnitSnapshot>,
    phantoms: Vec<UnitSnapshot>,
}

const ROSTER: [U; 10] = [U::Infantry, U::Mech, U::Recon, U::Artillery, U::Tank, U::AntiAir, U::Rocket, U::MdTank, U::BCopter, U::Lander];
const ENEMY_UNITS: [(U, f64); 6] = [(U::Infantry, 10.0), (U::Infantry, 10.0), (U::Infantry, 6.0), (U::Tank, 8.0), (U::Artillery, 10.0), (U::BCopter, 10.0)];
const OWN_UNITS: [(U, f64); 4] = [(U::Infantry, 10.0), (U::Infantry, 10.0), (U::Tank, 10.0), (U::Artillery, 7.3)];
const PHANTOM_UNITS: [U; 3] = [U::MdTank, U::BCopter, U::Infantry];

fn fixture() -> Fixture {
    let enemy_ids = [U::Infantry, U::Tank, U::Artillery, U::BCopter];
    let armored = [U::AntiAir, U::MdTank, U::Tank];
    let air = [U::BCopter];
    let cost = |k: U| tables().unit(k).cost as f64;
    let candidates = ROSTER.iter().map(|&k| snap(k, cost(k), &enemy_ids, &armored, &air)).collect();
    let own = OWN_UNITS
        .iter()
        .map(|&(k, hp)| {
            let mut s = snap(k, cost(k), &enemy_ids, &armored, &air);
            s.hp = Some(hp);
            s.owner_id = Some(ME);
            s
        })
        .collect();
    let enemy = ENEMY_UNITS
        .iter()
        .map(|&(k, hp)| {
            let mut s = snap(k, cost(k), &ROSTER, &armored, &air);
            s.hp = Some(hp);
            s.owner_id = Some(ENEMY);
            s
        })
        .collect();
    let phantoms = PHANTOM_UNITS
        .iter()
        .map(|&k| {
            let mut s = snap(k, cost(k), &ROSTER, &armored, &air);
            let mut all = ZERO_TABLE;
            let mut direct = ZERO_TABLE;
            let mut indirect = ZERO_TABLE;
            for &c in &ROSTER {
                let r = snap(c, cost(c), &[k], &armored, &air);
                let m = &r.profile.as_ref().unwrap().maps;
                all[c as usize] = m.all[k as usize];
                direct[c as usize] = m.direct[k as usize];
                indirect[c as usize] = m.indirect[k as usize];
            }
            s.damage_taken_by_id = Some(all);
            s.direct_damage_taken_by_id = Some(direct);
            s.indirect_damage_taken_by_id = Some(indirect);
            s
        })
        .collect();
    Fixture { candidates, own, enemy, phantoms }
}

fn context(t: &Tunables, f: &Fixture, island: bool) -> PlanningContext {
    let own_composition = sample_composition(t, &f.own);
    let enemy_composition = sample_composition(t, &f.enemy);
    let mut own_counts = ZERO_TABLE;
    for e in &own_composition {
        own_counts[e.id as usize] += e.count;
    }
    let mut carriers = NO_FLAGS;
    carriers[U::Lander as usize] = true;
    let mut ground_ids = NO_FLAGS;
    for k in ROSTER {
        ground_ids[k as usize] = Domain::of(k) == Domain::Ground;
    }
    let mut roster = Roster::default();
    roster.ground_ids = ground_ids;
    roster.carriers = carriers;
    PlanningContext {
        own_coverage: compute_own_coverage(t, &own_composition, &enemy_composition),
        own_air_coverage: compute_air_coverage(t, &own_composition, &enemy_composition),
        threat_profile: analyze_enemy_comp(&enemy_composition),
        phantom_coverage: compute_phantom_coverage(t, &own_composition, &f.phantoms),
        phantom_air_present: composition_has_air_threat(&f.phantoms),
        phantom_threats: f.phantoms.clone(),
        roster,
        ground_carriers: carriers,
        own_snapshots: f.own.clone(),
        own_counts,
        enemy_composition,
        own_composition,
        indirect_range_deltas: ZERO_TABLE,
        tank_ferry_stats: TankFerryStats { tanks: 2.0, tank_trans: 0.0, capacity: 0.0 },
        island_mode: island,
        transport_context: TransportContext::default(),
        own_transporters: TransporterCounts::default(),
        ferry: FerryContext::default(),
        ban_indirects: false,
        indirect_co: false,
        fielded_indirects: count_pure_indirects(&f.own),
        static_threats: Vec::new(),
        static_threat_indexes: alloc::collections::BTreeMap::new(),
        mobility_reference: 0.0,
        deployment_enemies: Vec::new(),
        deployment_tiles: 0,
        deployment_queries: 0,
        deployment_cache: alloc::collections::BTreeMap::new(),
        deployment_target_cache: alloc::collections::BTreeMap::new(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn assert_all_close(got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
    for (g, w) in got.iter().zip(want) {
        assert!(close(*g, *w), "{got:?} vs {want:?}");
    }
}

// ----- the fixture as JSON, for the node check -----

fn js_domain(d: Domain) -> &'static str {
    match d {
        Domain::Ground => "ground",
        Domain::Air => "air",
        Domain::Naval => "naval",
        Domain::Hover => "hover",
        Domain::Unknown => "",
    }
}

fn js_table(t: &UnitTable, ids: &[U]) -> String {
    let parts: Vec<String> = ids.iter().map(|&k| format!("\"#{}\":{}", k.name(), t[k as usize])).collect();
    format!("{{{}}}", parts.join(","))
}

fn js_snap(s: &UnitSnapshot, targets: &[U]) -> String {
    let m = &s.profile.as_ref().unwrap().maps;
    let p = s.profile.as_ref().unwrap();
    let cargo: Vec<String> = s.cargo_ids.iter().map(|k| format!("\"{}\"", k.name())).collect();
    let mut out = format!(
        "{{\"id\":\"{}\",\"strategicValue\":{},\"domain\":\"{}\",\"movement\":{},\"minRange\":{},\"maxRange\":{},\"canCapture\":{},\"isTransporter\":{},\"cargoIds\":[{}],\"loadingPlace\":{},\"armoredDamage\":{},\"maxDamageVsAir\":{},\"damageById\":{},\"directDamageById\":{},\"indirectDamageById\":{},\"hasDirectChannel\":{},\"hasIndirectChannel\":{},\"hasAttackWeapon\":{},\"hasAttackAction\":{},\"weaponProfileKey\":\"{}\",\"isAASpecialist\":{},\"canTransportTank\":{}",
        s.id.name(), s.strategic_value, js_domain(s.domain), s.movement, s.min_range, s.max_range, s.can_capture, s.is_transporter, cargo.join(","), s.loading_place,
        s.armored_damage.unwrap(), s.max_damage_vs_air.unwrap(), js_table(&m.all, targets), js_table(&m.direct, targets), js_table(&m.indirect, targets),
        p.has_direct_channel, p.has_indirect_channel, s.has_attack_weapon.unwrap(), s.has_attack_action.unwrap(), s.id.name(), s.is_aa_specialist.unwrap(), s.can_transport_tank
    );
    if let Some(hp) = s.hp {
        out += &format!(",\"hp\":{hp}");
    }
    if let Some(o) = s.owner_id {
        out += &format!(",\"ownerId\":{o}");
    }
    if let (Some(a), Some(d), Some(i)) = (&s.damage_taken_by_id, &s.direct_damage_taken_by_id, &s.indirect_damage_taken_by_id) {
        out += &format!(",\"damageTakenById\":{},\"directDamageTakenById\":{},\"indirectDamageTakenById\":{}", js_table(a, &ROSTER), js_table(d, &ROSTER), js_table(i, &ROSTER));
    }
    out + "}"
}

/// `cargo test -p commanderwars-core dump_fixture -- --ignored --nocapture` prints the fixture
/// for the node check.
#[test]
#[ignore]
fn dump_fixture() {
    let f = fixture();
    let enemy_ids = [U::Infantry, U::Tank, U::Artillery, U::BCopter];
    let list = |v: &[UnitSnapshot], targets: &[U]| -> String { v.iter().map(|s| js_snap(s, targets)).collect::<Vec<_>>().join(",") };
    let mut chart = Vec::new();
    for a in U::ALL {
        for d in U::ALL {
            chart.push(format!("\"{}|{}\":{}", a.name(), d.name(), damage(a, d)));
        }
    }
    std::println!(
        "{{\"candidates\":[{}],\"own\":[{}],\"enemy\":[{}],\"phantoms\":[{}],\"chart\":{{{}}}}}",
        list(&f.candidates, &enemy_ids),
        list(&f.own, &enemy_ids),
        list(&f.enemy, &ROSTER),
        list(&f.phantoms, &ROSTER),
        chart.join(",")
    );
}

/// Prints what the Rust port computes on the fixture, to compare with node's output.
#[test]
#[ignore]
fn dump_results() {
    let t = Tunables::default();
    let f = fixture();
    for island in [false, true] {
        let c = context(&t, &f, island);
        let mut sc = c.score_context();
        let cands: Vec<&UnitSnapshot> = f.candidates.iter().collect();
        let w = net_damage_weights(&t, &cands, &c.enemy_composition, &mut sc);
        let scores: Vec<f64> = f.candidates.iter().map(|s| score_unit_against_enemies(&t, s, &c.enemy_composition, &sc)).collect();
        std::println!("island {island}: scores {scores:?}\nweights {:?} total {}", w.weights, w.total);
        std::println!("coverage {:?} air {} phantom {:?} profile {:?}", c.own_coverage.values().collect::<Vec<_>>(), c.own_air_coverage, c.phantom_coverage.values().collect::<Vec<_>>(), c.threat_profile);
    }
}

// ----- checks -----

#[test]
fn tunables_match_the_file() {
    let t = Tunables::default();
    assert_eq!(t.capture_base_chance, 30.0);
    assert!(t.turn1_force_cappers);
    assert!(!t.planner_deterministic_seed);
    assert_eq!(t.top_n_weights, alloc::vec![1.0, 0.7, 0.4]);
    assert_eq!(t.indirect_tax, 0.7);
    assert_eq!(t.connected_transport_many_chance, 1.0);
    assert_eq!(t.candidate_limit(), 65536);
    assert_eq!(t.random_weight_limit(), 1e9);
    assert_eq!(t.plan_candidate_limit(), 512);
    assert_eq!(t.capture_base_chance(), 30.0);
}

#[test]
fn flip_and_safe_factor() {
    let t = Tunables::default();
    assert_eq!(t.flip_factor(10.0, 2.0), 20.0);
    assert_eq!(t.flip_factor(-10.0, 2.0), -5.0);
    assert_eq!(t.flip_factor(0.0, 2.0), 0.0);
    assert_eq!(t.safe_factor(f64::NAN), 0.001);
    assert_eq!(t.safe_factor(5000.0), 1000.0);
}

#[test]
fn normalize_and_pick() {
    let t = Tunables::default();
    // node: _normalizeWeights([3, 1, 0, 2])
    let w = normalize_weights(&t, &[3.0, 1.0, 0.0, 2.0]);
    assert_eq!(w.weights, alloc::vec![499_999_999, 166_666_667, 0, 333_333_333]);
    assert_eq!(w.total, 999_999_999);
    assert_eq!(pick_weighted_index(&t, &w, 0.0), Some(0));
    assert_eq!(pick_weighted_index(&t, &w, 499_999_998.9), Some(0));
    assert_eq!(pick_weighted_index(&t, &w, 499_999_999.0), Some(1));
    assert_eq!(pick_weighted_index(&t, &w, 666_666_666.0), Some(3));
    assert_eq!(pick_weighted_index(&t, &w, 5e9), Some(3));
    assert_eq!(pick_weighted_index(&t, &w, -4.0), Some(0));
    // Every weight invalid: ranks n..1.
    let r = normalize_weights(&t, &[f64::NAN, -1.0, f64::NEG_INFINITY]);
    assert_eq!(r.weights, alloc::vec![499_999_999, 333_333_333, 166_666_667]);
    // Zeros and an invalid one: all zero, nothing to pick.
    let z = normalize_weights(&t, &[0.0, -1.0]);
    assert_eq!((z.weights.clone(), z.total), (alloc::vec![0, 0], 0));
    assert_eq!(pick_weighted_index(&t, &z, 0.0), None);
    // A total that is not the sum is refused.
    assert_eq!(pick_weighted_index(&t, &NormalizedWeights { weights: alloc::vec![1, 2], total: 4 }, 0.0), None);
    // Infinity reads as the largest double.
    let i = normalize_weights(&t, &[f64::INFINITY, 1.0]);
    assert_eq!(i.weights, alloc::vec![999_999_999, 1]);
}

#[test]
fn cost_and_inverse_cost_weights() {
    let t = Tunables::default();
    let f = fixture();
    let c: Vec<&UnitSnapshot> = f.candidates.iter().take(5).collect();
    let w = cost_weights(&t, &c);
    assert_eq!(w.weights, alloc::vec![21_090_614, 109_592_221, 168_728_907, 309_975_055, 390_613_202]);
    let cappers: Vec<&UnitSnapshot> = f.candidates.iter().take(2).collect();
    assert_eq!(inverse_cost_weights(&t, &cappers, 1.0).weights, alloc::vec![977_777_776, 22_222_223]);
    let five: Vec<&UnitSnapshot> = f.candidates.iter().take(5).collect();
    assert_eq!(inverse_cost_weights(&t, &five, 1.0).weights, alloc::vec![963_690_472, 5_555_556, 16_666_667, 6_944_445, 7_142_858]);
    assert_eq!(inverse_cost_weights(&t, &five, 5.0).weights, alloc::vec![865_654_758, 20_555_556, 61_666_667, 25_694_445, 26_428_572]);
}

#[test]
fn factors() {
    let t = Tunables::default();
    assert_eq!(coverage_gap_factor(&t, 0.0, 0.0, 7000.0), 1.0);
    assert!(close(coverage_gap_factor(&t, 0.0, 1000.0, 7000.0), 1.5));
    assert!(close(coverage_gap_factor(&t, 500.0, 1000.0, 7000.0), 1.25));
    assert!(close(coverage_gap_factor(&t, 1200.0, 1000.0, 7000.0), 0.9));
    assert!(close(coverage_gap_factor(&t, 2000.0, 1000.0, 7000.0), 0.5));
    assert!(close(coverage_gap_factor(&t, 2000.0, 1000.0, 1000.0), 0.5));
    assert!(close(coverage_gap_factor(&t, 3000.0, 1000.0, 7000.0), 0.07));
    assert!(close(coverage_gap_factor(&t, 3000.0, 1000.0, 1000.0), 0.05));
    assert!(close(intrinsic_mobility_factor(&t, 6.0, 5.0), libm::sqrt(1.2)));
    assert_eq!(intrinsic_mobility_factor(&t, 1.0, 5.0), 0.5);
    assert_eq!(intrinsic_mobility_factor(&t, 30.0, 5.0), 1.5);
    assert_eq!(intrinsic_mobility_factor(&t, 0.0, 5.0), 0.5);
    assert!(close(intrinsic_mobility_factor(&t, 5.0, 0.0), 1.0));
    assert!(close(offense_mobility_factor(&t, false, 3.0, 6.0), 0.75));
    assert_eq!(offense_mobility_factor(&t, true, 3.0, 6.0), 1.0);
    assert!(close(softcap_capper_hp(&t, 9.0), 4.0 + libm::log(6.0) * 1.5));
    assert_eq!(softcap_capper_hp(&t, 3.0), 3.0);
    assert_eq!(transport_chance(&t, 0.0, 1.0, Domain::Ground, false), 12.0);
    assert_eq!(transport_chance(&t, 0.0, 20.0, Domain::Ground, false), 75.0);
    assert_eq!(transport_chance(&t, 3.0, 1.0, Domain::Naval, true), 25.0);
    assert_eq!(transport_chance(&t, 0.0, 0.0, Domain::Ground, true), 5.0);
    assert_eq!(transport_chance(&t, 9.0, 4.0, Domain::Air, true), 8.0);
    assert!(close(sum_top_n(&[1.0, 5.0, 3.0, 4.0], &t.top_n_weights), 5.0 + 0.7 * 4.0 + 0.4 * 3.0));
    let h = hybrid_matchup_choice(&t, 50.0, 80.0, 2.0, 30.0, 0.7);
    assert!(h.indirect);
    assert!(close(h.offense, 112.0) && close(h.raw_defense, 21.0) && close(h.defense, 16.8));
    let d = hybrid_matchup_choice(&t, 50.0, 10.0, 2.0, 30.0, 0.7);
    assert!(!d.indirect && d.offense == 100.0 && d.defense == 30.0);
}

#[test]
fn composition_groups_by_owner_and_type() {
    let t = Tunables::default();
    let f = fixture();
    let enemy = sample_composition(&t, &f.enemy);
    let ids: Vec<U> = enemy.iter().map(|e| e.id).collect();
    assert_eq!(ids, alloc::vec![U::Infantry, U::Tank, U::Artillery, U::BCopter]);
    assert_eq!(enemy[0].count, 3.0);
    assert!(close(enemy[0].hp_sum, 2.6));
    assert!(close(enemy[1].hp_sum, 0.8));
    // Candidates (no owner) key on id and value.
    let cands = sample_composition(&t, &f.candidates);
    assert_eq!(cands[0].composition_key, UnitKey { owner: None, kind: U::Infantry, value: Some(1000) });
    let profile = analyze_enemy_comp(&enemy);
    assert!(close(profile.air_share, 1.0 / 5.4));
    assert!(close(profile.indirect_share, 1.0 / 5.4));
    let classes: Vec<(bool, bool)> = f.candidates.iter().map(|c| (is_tank_class(&t, c), is_aa_specialist(&t, c))).collect();
    assert_eq!(
        classes,
        alloc::vec![(false, false), (false, false), (false, false), (false, false), (true, false), (false, true), (false, false), (true, false), (false, true), (false, false)]
    );
}

#[test]
fn counts_transporters_that_carry_ground_units() {
    let armored = [U::Tank];
    let lander = snap(U::Lander, 12000.0, &[], &armored, &[]);
    let cruiser = snap(U::Cruiser, 18000.0, &[], &armored, &[]);
    let apc = snap(U::APC, 5000.0, &[], &armored, &[]);
    let mut ground = NO_FLAGS;
    ground[U::Infantry as usize] = true;
    ground[U::Tank as usize] = true;
    let c = count_own_transporters(&[lander, cruiser, apc], &ground);
    assert_eq!(c, TransporterCounts { ground: 1, air: 0, naval: 1, hover: 0 });
}

/// Scores and draw weights on the fixture, from node running upstream's JS.
#[test]
fn scores_and_weights_match_upstream() {
    let t = Tunables::default();
    let f = fixture();
    for (island, want_scores, want_weights) in EXPECTED {
        let c = context(&t, &f, *island);
        let mut sc = c.score_context();
        let cands: Vec<&UnitSnapshot> = f.candidates.iter().collect();
        let w = net_damage_weights(&t, &cands, &c.enemy_composition, &mut sc);
        let scores: Vec<f64> = f.candidates.iter().map(|s| score_unit_against_enemies(&t, s, &c.enemy_composition, &sc)).collect();
        assert_all_close(&scores, want_scores);
        assert_eq!(&w.weights[..], &want_weights[..], "island {island}");
    }
}

/// (island mode, scores per roster unit, net damage weights): filled from node.
const EXPECTED: &[(bool, &[f64], &[u64])] = &[
    (
        false,
        &[-24919.284555985807, -20098.733627446065, -11303.345674265947, -36462.84062890407, -7233.190386562545, -146.67620888809455, -14413.276386567284, 1956.4731761006003, 6848.01336912886, -2988.1300033075313],
        &[716, 3577, 5724, 1431, 10016, 15739, 7870, 71103938, 928838107, 12878],
    ),
    (
        true,
        &[-24553.41535320318, -20098.733627446065, -222585.64797684338, -729256.8125780815, -14466.38077312509, -2605.9657047781075, -288265.52773134573, 978.2365880503002, 18913.865977908245, 313.3397807202561],
        &[1333, 1833, 334, 167, 2332, 2999, 833, 5852166, 992640312, 1497686],
    ),
];
