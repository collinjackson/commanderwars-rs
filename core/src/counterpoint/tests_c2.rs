//! Checks of the whole decision (stage C2: scoring, ordering, selection, the phase preparation
//! and the build scan) against upstream's JavaScript. On stage B's two positions and both maps'
//! day 1, for several tunables variants and treasuries, the port runs `select::decide`; node runs
//! upstream's own entry points (`prepareProduction`, `onNewBuildQueue`,
//! `buildUnitSimpleProductionSystem`) with `check_stageC2.js`'s stubs, which keep the planner
//! state in a stub game variable and accept exactly the builds libaw calls legal. The day's
//! prepared plans, the state when the build is made (or the scan ends) and the build agree.
//! Node's output is checked in as `core/testdata/counterpoint_c2_<position>.json`, from
//! TheMasterCreed's JavaScript at the newest fork commit ported (see the README).

extern crate std;

use super::plans::PlannerRng;
use super::select::{decide, PhaseInputs};
use super::tests_b::{fixture, inputs, position, same, skirmish_day1, split_day1, ME};
use super::types::*;
use super::budget::PlannerState;
use super::Tunables;
use crate::board::IslandMaps;
use alloc::string::String;
use alloc::vec::Vec;
use libaw::actions::{is_legal, Action, Pos};
use libaw::data::UnitType as U;
use libaw::{fog, State, Unit};
use serde_json::{json, Value};
use std::format;

const POSITIONS: [&str; 5] = ["skirmish", "split", "opening", "splitOpening", "air"];
const VARIANTS: [&str; 9] = ["default", "randomSurplus", "skip", "avoid", "capIndirect", "noBorrow", "noDynamic", "refuseFirst", "hold"];
const FUNDS: [i64; 7] = [0, 1000, 4000, 9000, 16000, 33000, 70000];
const SEED: u32 = 0xC2C2_0001;

fn c2_position(name: &str) -> State {
    match name {
        "opening" => fog::player_view(&skirmish_day1(), ME),
        "splitOpening" => fog::player_view(&split_day1(), ME),
        "air" => air(),
        _ => position(name),
    }
}

/// The split position with its factories cleared (so plans may hold money for a stronger unit)
/// and enemy aircraft added (so the turn wants anti-air).
fn air() -> State {
    let mut s = position("split");
    let mine: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(ME)).map(|(&p, _)| p).collect();
    let parked: Vec<libaw::UnitId> = s.units.values().filter(|u| u.carried_by.is_none() && mine.contains(&(u.x, u.y))).map(|u| u.id).collect();
    for id in parked {
        s.units.remove(&id);
    }
    let enemy = s.players.iter().find(|p| p.id != ME).unwrap().id;
    let mut next = s.units.keys().max().copied().unwrap_or(0) + 1;
    for (kind, x, y) in [(U::BCopter, 12u16, 3u16), (U::Bomber, 13, 6), (U::Fighter, 11, 9), (U::BCopter, 9, 2)] {
        if s.unit_at(x, y).is_some() {
            continue;
        }
        let u = Unit { id: next, owner: enemy, kind, x, y, hp: libaw::state::Hp::exact(100), fuel: 99, ammo: 9, moved: false, stunned: false, carried_by: None, cargo: Vec::new(), dived: false };
        s.units.insert(next, u);
        next += 1;
    }
    s
}

fn variant(name: &str) -> Tunables {
    let mut t = Tunables::default();
    match name {
        "default" => {}
        "randomSurplus" => t.random_surplus_funding = true,
        "skip" => {
            t.random_base_skip_chance = 50.0;
            t.random_base_skip_min_day = 0.0;
            t.random_base_skip_min_funds = 0.0;
        }
        "avoid" => t.avoid_budget_base_skips = true,
        "capIndirect" => {
            t.max_indirect_units = 1.0;
            t.max_indirect_ignore_indirect_co = false;
        }
        "noBorrow" => {
            t.capper_borrow_from_reserve = false;
            t.hold_for_better_ratio = 0.9;
            t.max_strategic_holds_per_turn = 1.0;
        }
        "noDynamic" => {
            t.dynamic_floor = false;
            t.late_factory_rescan = false;
            t.skip_negative_scorers = false;
        }
        "refuseFirst" => {}
        "hold" => {
            t.hold_for_better_ratio = 2.0;
            t.random_surplus_funding = true;
            t.avoid_budget_base_skips = true;
        }
        _ => panic!("unknown variant {name}"),
    }
    t
}

fn with_funds(s: &State, funds: i64) -> State {
    let mut s = s.clone();
    for p in s.players.iter_mut() {
        if p.id == ME {
            p.funds = funds as _;
        }
    }
    s
}

/// The ordinary phase's factory order: nearest an enemy unit first (`sortClosestToEnemy`, as
/// `counterpoint::choose` sorts, with every enemy as the pruned list).
fn ordered_buildings(s: &State, enemies: &[&Unit]) -> Vec<Pos> {
    let mut b: Vec<Pos> = s.buildings.iter().filter(|(_, b)| b.owner == Some(ME)).map(|(&p, _)| p).collect();
    b.sort_by_key(|&p| enemies.iter().map(|e| libaw::rules::dist(p, (e.x, e.y))).min().unwrap_or(u32::MAX));
    b
}

fn legal_builds(s: &State) -> Vec<(Pos, U)> {
    libaw::actions::builds(s).into_iter().filter(|&(at, kind)| is_legal(s, &Action::Build { at, kind })).collect()
}

fn js_domain(d: Domain) -> &'static str {
    match d {
        Domain::Ground => "ground",
        Domain::Air => "air",
        Domain::Naval => "naval",
        Domain::Hover => "hover",
        Domain::Unknown => "",
    }
}

fn plan_json(p: &Plan) -> Value {
    json!({
        "key": [p.key.0, p.key.1], "phase": if p.phase == Phase::Ordinary { "ordinary" } else { "special" },
        "reservedBudget": p.reserved_budget, "freeOnly": p.free_only, "hasPaid": p.has_paid, "hasFree": p.has_free,
        "skipped": p.skipped, "strategicHoldEligible": p.strategic_hold_eligible, "strategicHold": p.strategic_hold,
        "forcedBuild": p.forced_build, "randomSurplusFunded": p.random_surplus_funded, "available": p.available,
        "allowCapperBorrow": p.allow_capper_borrow, "valueReach": p.value_reach,
        "borrowed": p.borrowed.iter().map(|b| json!([[b.key.0, b.key.1], b.amount])).collect::<Vec<_>>(),
        "order": p.order, "rejected": p.rejected, "selected": p.selected, "executed": p.executed, "complete": p.complete,
        "candidates": p.candidates.iter().map(|c| json!([c.id.name(), c.ordinal, c.transaction_cost, c.strategic_value, c.enabled,
            js_domain(c.domain), c.can_capture, c.is_transporter, c.is_aa_specialist, c.counts_toward_aa_target, c.is_indirect,
            c.legal_ignoring_funds, c.can_transport_tank, c.is_ground_ferry, c.ferry_capacity, c.base_combat_score,
            c.static_defense_score, c.static_raw_defense_score, c.static_combat_factor,
            c.offense_profile.iter().map(|e| json!([e.threat_index, e.phantom, e.offensive_contribution])).collect::<Vec<_>>(),
            c.coverage_profile.iter().map(|e| json!([e.threat_index, e.coverage_delta, e.static_weight])).collect::<Vec<_>>(),
            c.air_coverage_delta, c.deployment_turns, c.deployment_known, c.deployment_unreachable,
            c.indirect_stacked, c.intrinsic_mobility_factor, c.purchase_utility, c.turn_one_priority, c.urgent_ferry])).collect::<Vec<_>>(),
    })
}

fn roles_json(r: &RoleCounts) -> Value {
    json!([r.indirect])
}

fn baseline_json(b: &DynamicBaseline) -> Value {
    json!({
        "fieldedCounts": b.fielded_counts.iter().map(|(k, c)| json!([k.name(), c])).collect::<Vec<_>>(),
        "fieldedRoles": roles_json(&b.fielded_roles),
        "threats": b.threats.iter().map(|t| json!([t.id.name(), t.need, t.base_coverage, t.is_air_threat])).collect::<Vec<_>>(),
        "baseAirCoverage": b.base_air_coverage, "airNeed": b.air_need, "attackAirShare": b.attack_air_share,
        "tankFerryTanks": b.tank_ferry_tanks, "tankFerryCapacity": b.tank_ferry_capacity,
    })
}

fn state_json(st: &PlannerState, rng: &PlannerRng) -> Value {
    json!({
        "heldFunds": st.held_funds, "specialPrepared": st.special_prepared, "ordinaryPrepared": st.ordinary_prepared,
        "specialJitter": st.special_random_funding_jitter, "ordinaryJitter": st.ordinary_random_funding_jitter,
        "turnTargets": [st.turn_targets.aa_per_turn, st.turn_targets.indirect_remaining],
        "draws": rng.draw_counter, "plans": st.plans.iter().map(plan_json).collect::<Vec<_>>(),
        "baseline": st.dynamic_baseline.as_ref().map(baseline_json),
    })
}

fn scenario(base: &State, name: &str, funds: i64, index: u32) -> Value {
    let t = variant(name);
    let s = with_funds(base, funds);
    let inp = inputs(&s);
    let ordered = ordered_buildings(&s, &inp.enemy_units);
    let special = PhaseInputs { s: &s, me: ME, buildings: &inp.buildings, units: &inp.units, enemy_units: &inp.enemy_units, enemy_buildings: &inp.enemy_buildings };
    let ordinary = PhaseInputs { buildings: &ordered, ..special };
    let mut islands = IslandMaps::new();
    let mut attempts: Vec<Value> = Vec::new();
    // "refuseFirst": the first build is refused (`executeCounterpointBuild` failing), so the
    // scan's rejection path runs.
    let refuse_first = name == "refuseFirst";
    let mut legal = |at: Pos, kind: U, cost: i64| {
        let ok = is_legal(&s, &Action::Build { at, kind }) && !(refuse_first && attempts.is_empty());
        attempts.push(json!([at.0, at.1, kind.name(), cost, ok]));
        ok
    };
    let d = decide(&t, &special, &ordinary, &mut islands, PlannerRng::new(SEED.wrapping_add(index)), &mut legal);
    json!({
        "variant": name, "funds": funds,
        "prepared": state_json(&d.prepared, &d.prepared_rng),
        "final": state_json(&d.state, &d.rng),
        "attempts": attempts,
        "build": d.build.map(|(at, k)| json!([at.0, at.1, k.name()])),
    })
}

fn results(s: &State) -> Value {
    let mut scenarios = Vec::new();
    let mut index = 0;
    for name in VARIANTS {
        for f in FUNDS {
            scenarios.push(scenario(s, name, f, index));
            index += 1;
        }
    }
    json!({ "scenarios": scenarios })
}

/// `STAGE_C2_OUT=<dir> cargo test --release -p commanderwars-core dump_stage_c2 -- --ignored`
/// writes `<dir>/fixture_c2_<position>.json` (for node) and `<dir>/rust_c2_<position>.json`.
#[test]
#[ignore]
fn dump_stage_c2() {
    let dir = std::env::var("STAGE_C2_OUT").expect("STAGE_C2_OUT");
    for name in POSITIONS {
        let s = c2_position(name);
        let inp = inputs(&s);
        let mut f = fixture(&s);
        f["day"] = json!(s.day);
        f["c2Seed"] = json!(SEED);
        f["c2Funds"] = json!(FUNDS);
        // Commander Wars' unit ids, for the harness to hand upstream (its id strings order keys).
        f["cwIds"] = json!(U::ALL.iter().map(|&k| (k.name(), super::plans::cw_id(k))).collect::<std::collections::BTreeMap<_, _>>());
        // For the harness's deployment query (TheMasterCreed's 29a2ba88): per unit, this turn's
        // movement and the cost to enter each tile (row by row, -1 impassable), and whether it can
        // move and fire.
        f["deploy"] = json!(U::ALL
            .iter()
            .map(|&k| {
                let u = super::deployment::dummy_unit(ME, k, (0, 0));
                let costs: Vec<i64> = (0..s.height).flat_map(|y| (0..s.width).map(move |x| (x, y))).map(|(x, y)| libaw::rules::step_cost(&s, &u, s.terrain_at(x, y)).map_or(-1, |c| c as i64)).collect();
                (k.name(), json!({ "mp": libaw::rules::movement_range(&s, &u), "moveAndFire": !libaw::rules::is_indirect(k), "costs": costs }))
            })
            .collect::<std::collections::BTreeMap<_, _>>());
        let mut occupied: Vec<(u16, u16)> = s.buildings.keys().copied().filter(|&(x, y)| s.unit_at(x, y).is_some()).collect();
        occupied.sort_by_key(|p| (p.1, p.0));
        f["occupied"] = json!(occupied.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>());
        f["orderedBuildings"] = json!(ordered_buildings(&s, &inp.enemy_units).iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>());
        f["legalBuilds"] = json!(FUNDS
            .iter()
            .map(|&funds| legal_builds(&with_funds(&s, funds)).iter().map(|(at, k)| json!([at.0, at.1, k.name()])).collect::<Vec<_>>())
            .collect::<Vec<_>>());
        std::fs::write(format!("{dir}/fixture_c2_{name}.json"), serde_json::to_string(&f).unwrap()).unwrap();
        std::fs::write(format!("{dir}/rust_c2_{name}.json"), serde_json::to_string_pretty(&results(&s)).unwrap()).unwrap();
    }
}

fn check(name: &str, want: &str) {
    let s = c2_position(name);
    let got = results(&s);
    let want: Value = serde_json::from_str(want).unwrap();
    let mut errors: Vec<String> = Vec::new();
    same(name, &got, &want, &mut errors);
    assert!(errors.is_empty(), "{} differences:\n{}", errors.len(), errors.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// Skirmish day 8, from node running upstream's JS (`core/testdata/counterpoint_c2_skirmish.json`).
#[test]
fn skirmish_decision_matches_upstream() {
    check("skirmish", include_str!("../../testdata/counterpoint_c2_skirmish.json"));
}

/// The split (island) position, day 9.
#[test]
fn split_decision_matches_upstream() {
    check("split", include_str!("../../testdata/counterpoint_c2_split.json"));
}

/// Skirmish day 1 (the opening's capper rules).
#[test]
fn opening_decision_matches_upstream() {
    check("opening", include_str!("../../testdata/counterpoint_c2_opening.json"));
}

/// The split map's day 1 (island opening: ferries count as cappers).
#[test]
fn split_opening_decision_matches_upstream() {
    check("splitOpening", include_str!("../../testdata/counterpoint_c2_splitOpening.json"));
}

/// The split position with aircraft and cleared factories (anti-air targets, strategic holds).
#[test]
fn air_decision_matches_upstream() {
    check("air", include_str!("../../testdata/counterpoint_c2_air.json"));
}
