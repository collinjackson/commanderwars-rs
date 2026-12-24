//! Checks of the stage C1 functions (budgets, floors, saving, the phase allocation, borrowing)
//! against upstream's JavaScript, on stage B's two positions. Each scenario (a tunables variant
//! and a treasury) rebuilds the plans and the planning context, decorates the plans with fixed
//! order scores, threat distances and a strategic-hold candidate (stage C2's scoring is not
//! ported yet), then runs the saving decision, the allocation and a script of borrowing,
//! restoring, completing, rejecting and abandoning. `check_stageC1.js` runs the same script
//! step for step on upstream's `__counterpointai.js`; its output is checked in as
//! `core/testdata/counterpoint_c1_<position>.json`.

extern crate std;

use super::budget::*;
use super::combat::{counts_as_anti_air, is_pure_indirect};
use super::context::*;
use super::plans::*;
use super::tests_b::{fixture, inputs, position, same, ME, POSITIONS};
use super::types::*;
use super::Tunables;
use crate::board::IslandMaps;
use alloc::string::String;
use alloc::vec::Vec;
use libaw::State;
use serde_json::{json, Value};
use std::format;

const VARIANTS: [&str; 7] = ["default", "randomSurplus", "skip", "skipRandom", "floorAll", "noDynamic", "counters"];
const FUNDS: [i64; 8] = [0, 700, 1500, 4000, 9000, 16000, 33000, 70000];
const SEED: u32 = 0x5EED_C001;

fn variant(name: &str) -> Tunables {
    let mut t = Tunables::default();
    match name {
        "default" => {}
        "randomSurplus" => t.random_surplus_funding = true,
        "skip" | "skipRandom" => {
            t.random_base_skip_chance = 50.0;
            t.random_base_skip_min_day = 0.0;
            t.random_base_skip_min_funds = 0.0;
            t.random_surplus_funding = name == "skipRandom";
        }
        "floorAll" => {
            t.floor_all_domains = true;
            t.factory_floor = 2500.0;
        }
        "noDynamic" => {
            t.dynamic_floor = false;
            t.recycle_unused_budget = false;
            t.reserve_blocked_factories = false;
        }
        "counters" => {
            t.counter_gap_ratio = 50.0;
            t.counter_worth_ratio = 1.0;
            t.counter_save_max_turns = 3.0;
            t.save_for_ferry = false;
        }
        _ => panic!("unknown variant {name}"),
    }
    t
}

fn decorate(t: &Tunables, plans: &mut [Plan]) {
    let n = plans.len();
    for (pi, p) in plans.iter_mut().enumerate() {
        p.enemy_distance = if pi % 2 == 0 { Some(p.x as i64 + 2 * p.y as i64) } else { None };
        p.strategic_hold_eligible = n > 1 && pi == n - 1;
        let (x, y) = (p.x as usize, p.y as usize);
        for (ci, c) in p.candidates.iter_mut().enumerate() {
            let Some(data) = c.score_data.as_ref() else { continue };
            c.order_score = Some((((ci * 7 + x * 3 + y) % 6) * 25) as i64);
            c.is_aa = counts_as_anti_air(t, data);
            c.is_indirect = is_pure_indirect(data);
        }
    }
}

fn budgets(plans: &[Plan]) -> Value {
    json!(plans
        .iter()
        .map(|p| json!([p.reserved_budget, p.skipped, p.complete, p.random_surplus_funded, p.borrowed.iter().map(|b| json!([[b.key.0, b.key.1], b.amount])).collect::<Vec<_>>()]))
        .collect::<Vec<_>>())
}

fn scenario(s: &State, name: &str, funds: i64, index: u32) -> Value {
    let t = variant(name);
    let inp = inputs(s);
    let pi = PlanningInputs { s, me: ME, buildings: &inp.buildings, units: &inp.units, enemy_units: &inp.enemy_units, enemy_buildings: &inp.enemy_buildings };
    let mut islands = IslandMaps::new();
    let mut plans = discover_plans(&t, s, ME, &inp.buildings, Phase::Ordinary, &[]);
    let ctx = planning_context(&t, &pi, &mut islands, &mut plans);
    decorate(&t, &mut plans);
    let day = s.day as i64;
    let income = calc_income(s, ME);
    let mut state = PlannerState::new(day);
    let mut rng = PlannerRng::new(SEED.wrapping_add(index));
    let blocked = blocked_production_status(&t, s, ME, &inp.buildings, &state.plans, &plans);
    let spare = spare_this_turn(&ctx.roster, funds, income);
    let opportunity: Vec<Value> = ctx
        .enemy_composition
        .iter()
        .map(|e| {
            let o = current_counter_opportunity(&t, &ctx, &plans, e.id, spare.surplus);
            let answers = future_counter_answers(&t, &ctx, &plans, e.id, spare.surplus, spare.surplus + 2 * spare.per_turn.max(0));
            json!([o.best, o.total, answers.iter().map(|a| json!([a.damage, a.cost])).collect::<Vec<_>>()])
        })
        .collect();
    let saving = [saving_decision(&t, &ctx, &plans, funds, income, day, blocked.count), saving_decision(&t, &ctx, &plans, funds, income, day, 0)];
    let reach = plan_value_reach(&t, &ctx.roster, funds, income);
    let counter_targets: Vec<i64> = [1.0, 2.0, 3.0].iter().map(|&turns| counter_target(&t, &ctx, &plans, spare.surplus, spare.per_turn, turns)).collect();
    let mut out = json!({
        "variant": name, "funds": funds,
        "blocked": [blocked.count, blocked.capper_reserve],
        "spare": [spare.surplus, spare.per_turn],
        "ferrySaving": ferry_saving(&t, &ctx.roster, &ctx.ferry, funds, income),
        "counterSaving": [counter_saving(&t, &ctx, &plans, funds, income, day), counter_saving(&t, &ctx, &plans, funds, income, 1)],
        "counterTarget": counter_targets,
        "opportunity": opportunity,
        "saving": saving,
        "reach": reach,
        "floors": plans.iter().map(|p| plan_floor(&t, p)).collect::<Vec<_>>(),
        "valueTargets": plans.iter().map(|p| { let v = plan_value_target(&t, p, reach); json!([v.value, v.target]) }).collect::<Vec<_>>(),
        "groundFactory": plans.iter().map(is_ground_factory_plan).collect::<Vec<_>>(),
        "cheapestEnabled": plans.iter().map(cheapest_enabled_plan_cost).collect::<Vec<_>>(),
    });
    // As _preparePlans: hold, then allocate what is left.
    state.held_funds = saving[0];
    let spendable = ((funds - blocked.capper_reserve - strategic_held_funds(&state.plans)).max(0) - state.held_funds.max(0)).max(0);
    let alloc_reach = plan_value_reach(&t, &ctx.roster, spendable, income);
    allocate_phase_budgets(&t, &mut state, &mut rng, &mut plans, spendable, &ctx.ferry, alloc_reach);
    out["allocation"] = json!({ "spendable": spendable, "reach": alloc_reach, "plans": budgets(&plans), "heldFunds": state.held_funds,
                                "jitter": state.ordinary_random_funding_jitter, "draws": rng.draw_counter });
    // Borrowing, then closing plans.
    let mut log: Vec<Value> = Vec::new();
    for pi in 0..plans.len() {
        for ci in 0..plans[pi].candidates.len() {
            if candidate_rejected(&plans[pi], ci) || plans[pi].complete {
                continue;
            }
            let cost = plans[pi].candidates[ci].transaction_cost;
            let ok = borrow_for_candidate(&t, &mut plans, pi, cost);
            log.push(json!([pi, ci, ok, budgets(&plans)]));
            if ok && ci % 2 == 1 {
                restore_borrowed_budget(&mut plans, pi);
                log.push(json!([pi, ci, "restore", budgets(&plans)]));
            }
        }
    }
    plans[0].selected = plans[0].candidates.iter().position(|c| c.is_aa);
    plans[0].strategic_hold = plans.len() == 1;
    let spent = plans[0].reserved_budget / 3;
    complete_plan(&t, &mut plans, 0, spent);
    let player_funds = s.player(ME).unwrap().funds as i64;
    let held_state = PlannerState { held_funds: state.held_funds, plans: plans.clone(), ..PlannerState::new(day) };
    log.push(json!(["complete", 0, budgets(&plans), strategic_held_funds(&plans), spendable_funds(&held_state, player_funds)]));
    let cheapest = |plans: &[Plan], tt: Option<&TurnTargets>| plans.iter().map(|p| cheapest_buildable_candidate(p, plans, tt)).collect::<Vec<_>>();
    out["cheapestBuildable"] = json!([
        cheapest(&plans, None),
        cheapest(&plans, Some(&TurnTargets { aa_per_turn: 1.0, indirect_remaining: -1.0 })),
        cheapest(&plans, Some(&TurnTargets { aa_per_turn: -1.0, indirect_remaining: 0.0 })),
    ]);
    if plans.len() > 1 {
        complete_plan(&t, &mut plans, 1, 1000);
        log.push(json!(["complete", 1, budgets(&plans)]));
        let last = plans.len() - 1;
        let cost = plans[last].reserved_budget + 500;
        borrow_for_candidate(&t, &mut plans, last, cost);
        reject_plan_candidate(&t, &mut plans, last, 0);
        log.push(json!(["reject", last, budgets(&plans), plans[last].rejected]));
        let cost = plans[last].reserved_budget + 300;
        borrow_for_candidate(&t, &mut plans, last, cost);
        abandon_plan(&t, &mut plans, last);
        log.push(json!(["abandon", last, budgets(&plans), plans[last].available, plans[last].selected]));
    }
    out["log"] = json!(log);
    out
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
    let t = Tunables::default();
    let rotate: Vec<Vec<usize>> = [0, 1, 2, 3, 4, 7].iter().map(|&day| rotate_front_slots(&t, alloc::vec![10, 11, 12, 13, 14], day)).collect();
    let rotate_short: Vec<Vec<usize>> = [0, 1].iter().map(|&day| rotate_front_slots(&t, alloc::vec![10], day)).collect();
    let holds: Vec<i64> = [(0, 1000, 5000, 1.0), (3000, 4000, 5000, 1.0), (3000, 1000, 5000, 1.0), (3000, 1000, 5000, 2.0), (6000, 1000, 5000, 1.0), (3000, 6000, 5000, 1.0), (3000, 2000, 5000, 3.0)]
        .iter()
        .map(|&(a, b, c, d)| saving_hold(a, b, c, d))
        .collect();
    let required: Vec<f64> = [(10.0, 30.0, 1.5, 0, 1000), (10.0, 30.0, 1.5, 500, 1000), (10.0, 30.0, 1.5, 2000, 1000), (40.0, 30.0, 0.5, 500, 1000), (10.0, 30.0, 2.0, 500, 0)]
        .iter()
        .map(|&(a, b, c, d, e)| counter_required_damage(a, b, c, d, e))
        .collect();
    let requests: Vec<FundingRequest> = [5, 2, 9, 1].iter().map(|&needed| FundingRequest { plan: 0, needed }).collect();
    let minimum: Vec<i64> = [(0, 2), (1, 2), (3, 2), (0, 0), (0, -1), (2, 1)].iter().map(|&(st, c)| minimum_funding_request_cost(&requests, st, c)).collect();
    json!({
        "scenarios": scenarios,
        "misc": { "rotate": rotate, "rotateShort": rotate_short, "savingHold": holds, "required": required, "minimumCost": minimum },
    })
}

/// `STAGE_C1_OUT=<dir> cargo test -p commanderwars-core dump_stage_c1 -- --ignored` writes
/// `<dir>/fixture_c1_<position>.json` (for node) and `<dir>/rust_c1_<position>.json`.
#[test]
#[ignore]
fn dump_stage_c1() {
    let dir = std::env::var("STAGE_C1_OUT").expect("STAGE_C1_OUT");
    for name in POSITIONS {
        let s = position(name);
        let mut f = fixture(&s);
        f["c1Funds"] = json!(FUNDS);
        f["c1Seed"] = json!(SEED);
        let mut occupied: Vec<(u16, u16)> = s.buildings.keys().copied().filter(|&(x, y)| s.unit_at(x, y).is_some()).collect();
        occupied.sort_by_key(|p| (p.1, p.0));
        f["occupied"] = json!(occupied.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>());
        std::fs::write(format!("{dir}/fixture_c1_{name}.json"), serde_json::to_string(&f).unwrap()).unwrap();
        std::fs::write(format!("{dir}/rust_c1_{name}.json"), serde_json::to_string_pretty(&results(&s)).unwrap()).unwrap();
    }
}

fn check(name: &str, want: &str) {
    let s = position(name);
    let got = results(&s);
    let want: Value = serde_json::from_str(want).unwrap();
    let mut errors: Vec<String> = Vec::new();
    same(name, &got, &want, &mut errors);
    assert!(errors.is_empty(), "{} differences:\n{}", errors.len(), errors.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// The skirmish position, from node running upstream's JS (`core/testdata/counterpoint_c1_skirmish.json`).
#[test]
fn skirmish_budgets_match_upstream() {
    check("skirmish", include_str!("../../testdata/counterpoint_c1_skirmish.json"));
}

/// The split (island, urgent ferry) position, from node running upstream's JS.
#[test]
fn split_budgets_match_upstream() {
    check("split", include_str!("../../testdata/counterpoint_c1_split.json"));
}

#[test]
fn spreading_and_borrowing_keep_the_total() {
    let t = Tunables::default();
    let s = position("split");
    let inp = inputs(&s);
    let mut plans = discover_plans(&t, &s, ME, &inp.buildings, Phase::Ordinary, &[]);
    let pi = PlanningInputs { s: &s, me: ME, buildings: &inp.buildings, units: &inp.units, enemy_units: &inp.enemy_units, enemy_buildings: &inp.enemy_buildings };
    let ctx = planning_context(&t, &pi, &mut IslandMaps::new(), &mut plans);
    let mut state = PlannerState::new(s.day as i64);
    let mut rng = PlannerRng::new(1);
    allocate_phase_budgets(&t, &mut state, &mut rng, &mut plans, 20_000, &ctx.ferry, 20_000);
    let total = |p: &[Plan]| p.iter().map(|p| p.reserved_budget).sum::<i64>();
    assert_eq!(total(&plans) + state.held_funds, 20_000);
    let before = total(&plans);
    let cost = plans[0].reserved_budget + 100;
    assert!(borrow_for_candidate(&t, &mut plans, 0, cost) || plans[0].borrowed.is_empty());
    assert_eq!(total(&plans), before);
    restore_borrowed_budget(&mut plans, 0);
    assert_eq!(total(&plans), before);
}
