//! Checks of the stage B functions (plans, snapshots, the planning and ferry contexts) against
//! upstream's JavaScript. Two mid-game positions are built from the repo's skirmish map by
//! letting libaw's baseline play both sides: the map as it is, and a copy split in two by a sea
//! column with ports and an airport added (an island map, so the ferry context has work to do).
//! `dump_stage_b` writes, per position, the engine's answers as a fixture for
//! `check_stageB.js` (node runs upstream's `__counterpointai.js` on it, with stubs answering the
//! engine calls from the fixture) and what the port computes; node's output is checked in as
//! `core/testdata/counterpoint_b_<position>.json` and compared here.

extern crate std;

use super::combat::*;
use super::context::*;
use super::plans::*;
use super::snapshots::*;
use super::types::*;
use super::Tunables;
use crate::board::IslandMaps;
use alloc::string::String;
use alloc::vec::Vec;
use libaw::actions::Pos;
use libaw::data::{tables, Co, UnitType as U};
use libaw::{fog, sim, State, Unit};
use serde_json::{json, Map, Value};
use std::format;

pub(super) const ME: u32 = 101;

fn js_domain(d: Domain) -> &'static str {
    match d {
        Domain::Ground => "ground",
        Domain::Air => "air",
        Domain::Naval => "naval",
        Domain::Hover => "hover",
        Domain::Unknown => "",
    }
}

pub(super) fn skirmish_day1() -> State {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/skirmish.json")).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let mut s = libaw::awbw::state_from(&v);
    s.powers = true;
    s
}

/// The skirmish map cut in two by a sea column at x = 7, with an Orange Star port and airport on
/// the west half and a Blue Moon port on the east half; Grit (indirect range) against Colin
/// (cheap units).
pub(super) fn split_day1() -> State {
    let mut s = skirmish_day1();
    let w = s.width as usize;
    for y in 0..s.height {
        s.terrain[y as usize * w + 7] = 28;
        s.buildings.remove(&(7, y));
        let ids: Vec<_> = s.units.values().filter(|u| u.x == 7 && u.y == y).map(|u| u.id).collect();
        for id in ids {
            s.units.remove(&id);
        }
    }
    for (at, terrain, owner) in [((6u16, 1u16), 41u16, 101u32), ((4, 2), 40, 101), ((8, 7), 46, 102)] {
        s.terrain[at.1 as usize * w + at.0 as usize] = terrain;
        s.buildings.insert(at, libaw::Building { terrain, owner: Some(owner), capture: 20 });
    }
    for p in s.players.iter_mut() {
        p.co = if p.id == ME { Co::Grit } else { Co::Colin };
    }
    s
}

/// Plays libaw's baseline for both seats until the start of `ME`'s turn on `day`, and returns
/// `ME`'s view.
fn mid_game(mut s: State, day: u32) -> State {
    let mut x: u64 = 7;
    let mut roll = move |lo: i32, hi: i32| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + ((x >> 33) % (hi - lo + 1) as u64) as i32
    };
    let mut this_turn = 0;
    while !(s.day >= day && s.current == ME && this_turn == 0) {
        assert!(sim::winner(&s).is_none(), "game ended before day {day}");
        let view = fog::player_view(&s, s.current);
        let a = libaw::baseline::choose(&view);
        this_turn = if a == libaw::actions::Action::EndTurn { 0 } else { this_turn + 1 };
        let a = if this_turn > 200 { libaw::actions::Action::EndTurn } else { a };
        if a == libaw::actions::Action::EndTurn {
            this_turn = 0;
        }
        sim::step(&mut s, &a, &mut roll).unwrap();
    }
    fog::player_view(&s, ME)
}

pub(super) fn position(name: &str) -> State {
    match name {
        "skirmish" => mid_game(skirmish_day1(), 8),
        "split" => mid_game(split_day1(), 9),
        _ => panic!("unknown position {name}"),
    }
}

pub(super) const POSITIONS: [&str; 2] = ["skirmish", "split"];

/// Row by row, as Commander Wars lists units and buildings.
fn row_order(mut v: Vec<Pos>) -> Vec<Pos> {
    v.sort_by_key(|p| (p.1, p.0));
    v
}

pub(super) struct Inputs<'a> {
    pub(super) buildings: Vec<Pos>,
    pub(super) units: Vec<&'a Unit>,
    pub(super) enemy_units: Vec<&'a Unit>,
    pub(super) enemy_buildings: Vec<Pos>,
}

pub(super) fn inputs(s: &State) -> Inputs<'_> {
    let mut units: Vec<&Unit> = crate::board::on_map(s).filter(|u| u.owner == ME).collect();
    units.sort_by_key(|u| (u.y, u.x));
    let mut enemy_units: Vec<&Unit> = crate::board::on_map(s).filter(|u| !s.allied(u.owner, ME)).collect();
    enemy_units.sort_by_key(|u| (u.y, u.x));
    Inputs {
        buildings: row_order(s.buildings.iter().filter(|(_, b)| b.owner == Some(ME)).map(|(&p, _)| p).collect()),
        units,
        enemy_units,
        // As the Normal AI keeps them: enemy and neutral buildings.
        enemy_buildings: row_order(s.buildings.iter().filter(|(_, b)| b.owner.is_none_or(|o| !s.allied(o, ME))).map(|(&p, _)| p).collect()),
    }
}

// ----- the fixture for node -----

fn unit_type_json(k: U) -> Value {
    let (min_range, max_range) = base_range(k);
    let (direct, _) = weapon_type_channels(k);
    json!({
        "unitType": match cw_unit_type(k) { CwUnitType::Infantry => "infantry", CwUnitType::Ground => "ground", CwUnitType::Air => "air", CwUnitType::Naval => "naval" },
        "baseMove": base_movement(k),
        "minRange": min_range,
        "maxRange": max_range,
        "canCapture": can_capture(k),
        "isTransporter": is_transporter(k),
        "transportUnits": transport_units(k).iter().map(|c| c.name()).collect::<Vec<_>>(),
        "loadingPlace": loading_place(k),
        "movementType": movement_type(k).name(),
        "baseCosts": base_costs(k),
        "weapon": if has_weapon(k) { Value::from(format!("W_{}", k.name())) } else { Value::from("") },
        "weaponType": if direct { "direct" } else { "indirect" },
        "actions": if unit_type_has_attack_action(k) { alloc::vec!["ACTION_EXPLODE"] } else { Vec::new() },
    })
}

fn unit_json(s: &State, u: &Unit) -> Value {
    json!({ "id": u.kind.name(), "x": u.x, "y": u.y, "hp": unit_hp(u), "owner": u.owner, "unitCosts": libaw::sim::owner_price(s, u.owner, u.kind) })
}

pub(super) fn fixture(s: &State) -> Value {
    let inp = inputs(s);
    let mut units = Map::new();
    let mut chart = Map::new();
    for a in U::ALL {
        units.insert(a.name().into(), unit_type_json(a));
        for d in U::ALL {
            chart.insert(format!("{}|{}", a.name(), d.name()), json!(counterpoint_base_damage(a, d)));
        }
    }
    let players: Vec<Value> = s
        .players
        .iter()
        .map(|p| {
            json!({ "id": p.id, "funds": p.funds, "income": calc_income(s, p.id),
                    "buildList": match_unit_ids(s, &[]).iter().map(|k| k.name()).collect::<Vec<_>>() })
        })
        .collect();
    let buildings: Vec<Value> = row_order(s.buildings.keys().copied().collect())
        .into_iter()
        .map(|at| {
            let b = &s.buildings[&at];
            let data = production_action_data(s, ME, at).map(|d| {
                json!({ "available": d.action_available, "ids": d.unit_ids.iter().map(|k| k.name()).collect::<Vec<_>>(),
                        "costs": d.transaction_costs, "values": d.strategic_values, "enabled": d.enabled_list })
            });
            json!({ "x": at.0, "y": at.1, "owner": b.owner, "production": crate::board::is_production(crate::board::building_kind(s, at)),
                    "buildAction": has_build_action(s, at),
                    "construction": construction_list(s, at).iter().map(|(k, c)| json!([k.name(), c])).collect::<Vec<_>>(),
                    "data": data })
        })
        .collect();
    let mut islands = Map::new();
    let mut maps = IslandMaps::new();
    for mt in libaw::data::MoveType::ALL {
        islands.insert(mt.name().into(), json!(maps.of(s, mt).id.clone()));
    }
    let co = s.player(ME).unwrap();
    let mut range = Map::new();
    for k in U::ALL {
        range.insert(k.name().into(), json!(libaw::co::range_bonus(&co.co, &co.power, k)));
    }
    json!({
        "names": U::ALL.iter().map(|k| k.name()).collect::<Vec<_>>(),
        "width": s.width, "height": s.height, "me": ME, "day": s.day,
        "units": units, "chart": chart, "players": players, "buildings": buildings, "islands": islands, "rangeBonus": range,
        "ownBuildings": inp.buildings.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
        "enemyBuildings": inp.enemy_buildings.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
        "ownUnits": inp.units.iter().map(|u| unit_json(s, u)).collect::<Vec<_>>(),
        "enemyUnits": inp.enemy_units.iter().map(|u| unit_json(s, u)).collect::<Vec<_>>(),
        "rollSeed": ROLL_SEED, "rollUppers": ROLL_UPPERS, "admitSeed": ADMIT_SEED,
    })
}

const ROLL_SEED: u32 = 0x1234_5678;
const ADMIT_SEED: u32 = 0x00C0_FFEE;
const ROLL_UPPERS: [f64; 18] = [100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 7.0, 7.0, 7.0, 2.0, 1.0, 0.0, 1e12, 3e9];

// ----- what the port computes, in the shape check_stageB.js prints -----

fn table(t: &UnitTable) -> Value {
    json!(U::ALL.iter().map(|&k| t[k as usize]).collect::<Vec<_>>())
}

fn flags(f: &UnitFlags) -> Value {
    json!(U::ALL.iter().filter(|&&k| f[k as usize]).map(|k| k.name()).collect::<Vec<_>>())
}

fn domains(d: &DomainFlags) -> Value {
    json!({ "ground": d.ground, "air": d.air, "naval": d.naval, "hover": d.hover })
}

fn digest(s: &UnitSnapshot) -> Value {
    let p = s.profile.as_ref().unwrap();
    let mut v = json!({
        "id": s.id.name(), "strategicValue": s.strategic_value, "domain": js_domain(s.domain), "movement": s.movement,
        "minRange": s.min_range, "maxRange": s.max_range, "canCapture": s.can_capture, "isTransporter": s.is_transporter,
        "cargoIds": s.cargo_ids.iter().map(|k| k.name()).collect::<Vec<_>>(), "loadingPlace": s.loading_place,
        "armoredDamage": s.armored_damage, "maxDamageVsAir": s.max_damage_vs_air,
        "damage": table(&p.maps.all), "direct": table(&p.maps.direct), "indirect": table(&p.maps.indirect),
        "hasDirect": p.has_direct_channel, "hasIndirect": p.has_indirect_channel,
        "hasAttackWeapon": s.has_attack_weapon, "hasAttackAction": s.has_attack_action,
        "isAASpecialist": s.is_aa_specialist, "canTransportTank": s.can_transport_tank,
        "hp": s.hp, "ownerId": s.owner_id,
    });
    if let (Some(a), Some(d), Some(i)) = (&s.damage_taken_by_id, &s.direct_damage_taken_by_id, &s.indirect_damage_taken_by_id) {
        v["taken"] = table(a);
        v["directTaken"] = table(d);
        v["indirectTaken"] = table(i);
    }
    v
}

fn composition(c: &[CompositionEntry]) -> Value {
    json!(c.iter().map(|e| json!([e.id.name(), e.count, e.hp_sum])).collect::<Vec<_>>())
}

fn results(s: &State) -> Value {
    let t = Tunables::default();
    let inp = inputs(s);
    let pi = PlanningInputs { s, me: ME, buildings: &inp.buildings, units: &inp.units, enemy_units: &inp.enemy_units, enemy_buildings: &inp.enemy_buildings };
    let mut islands = IslandMaps::new();
    let mut plans = discover_plans(&t, s, ME, &inp.buildings, Phase::Ordinary, &[]);
    let special = discover_plans(&t, s, ME, &inp.buildings, Phase::Special, &[]);
    assert!(special.is_empty());
    let ctx = planning_context(&t, &pi, &mut islands, &mut plans);
    let map_context = map_planning_context(s, &mut islands, &inp.buildings, &inp.enemy_buildings, &inp.units);
    let plans_json: Vec<Value> = plans
        .iter()
        .map(|p| {
            json!({
                "key": [p.x, p.y], "available": p.available, "hasPaid": p.has_paid, "hasFree": p.has_free, "freeOnly": p.free_only,
                "rejected": p.rejected,
                "candidates": p.candidates.iter().map(|c| json!({
                    "id": c.id.name(), "ordinal": c.ordinal, "transactionCost": c.transaction_cost, "strategicValue": c.strategic_value,
                    "enabled": c.enabled, "domain": js_domain(c.domain), "canCapture": c.can_capture, "isTransporter": c.is_transporter,
                    "planIndex": c.plan_index, "snap": c.score_data.as_ref().map(digest),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let r = &ctx.roster;
    let mut cheapest = Map::new();
    for k in U::ALL {
        if let Some(c) = r.cheapest_cost[k as usize] {
            cheapest.insert(k.name().into(), json!(c));
        }
    }
    let mut own_counts = Map::new();
    let mut deltas = Map::new();
    for k in U::ALL {
        if ctx.own_counts[k as usize] != 0.0 {
            own_counts.insert(k.name().into(), json!(ctx.own_counts[k as usize]));
        }
        if ctx.indirect_range_deltas[k as usize] != 0.0 {
            deltas.insert(k.name().into(), json!(ctx.indirect_range_deltas[k as usize]));
        }
    }
    let f = &ctx.ferry;
    let mut ferry_plans: Vec<Pos> = f.plans.clone();
    ferry_plans.sort();
    let mut rng = PlannerRng::new(ROLL_SEED);
    let rolls: Vec<u64> = ROLL_UPPERS.iter().map(|&u| rng.next_planner_roll(&t, u)).collect();
    let mut admit_rng = PlannerRng::new(ADMIT_SEED);
    let admit: Vec<bool> = [Domain::Ground, Domain::Air, Domain::Naval, Domain::Hover].iter().map(|&d| admit_transports(&t, &ctx, &mut admit_rng, d, s.day as f64)).collect();
    json!({
        "plans": plans_json,
        "roster": {
            "unitIds": r.unit_ids.iter().map(|k| k.name()).collect::<Vec<_>>(), "groundIds": flags(&r.ground_ids), "capperIds": flags(&r.capper_ids),
            "carriers": flags(&r.carriers), "cheapestCost": cheapest, "domains": domains(&r.domains),
            "capper": r.capper.map(|(k, c)| json!([k.name(), c])), "homes": r.homes.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
            "transports": r.transports.iter().map(|x| json!([x.id.name(), x.cost, js_domain(x.domain), x.move_type.name(), x.x, x.y])).collect::<Vec<_>>(),
            "floorTotal": r.floor_total,
        },
        "own": ctx.own_snapshots.iter().map(digest).collect::<Vec<_>>(),
        "enemyComposition": composition(&ctx.enemy_composition),
        "ownComposition": composition(&ctx.own_composition),
        "ownCounts": own_counts,
        "ownCoverage": ctx.enemy_composition.iter().map(|e| ctx.own_coverage.get(&e.unit_key()).copied().unwrap_or(0.0)).collect::<Vec<_>>(),
        "ownAirCoverage": ctx.own_air_coverage,
        "threatProfile": { "airShare": ctx.threat_profile.air_share, "attackAirShare": ctx.threat_profile.attack_air_share,
                           "navalShare": ctx.threat_profile.naval_share, "indirectShare": ctx.threat_profile.indirect_share, "total": ctx.threat_profile.total },
        "phantoms": ctx.phantom_threats.iter().map(digest).collect::<Vec<_>>(),
        "phantomCoverage": ctx.phantom_threats.iter().map(|p| ctx.phantom_coverage.get(&p.unit_key()).copied().unwrap_or(0.0)).collect::<Vec<_>>(),
        "phantomAirPresent": ctx.phantom_air_present,
        "indirectRangeDeltas": deltas,
        "tankFerryStats": { "tanks": ctx.tank_ferry_stats.tanks, "tankTrans": ctx.tank_ferry_stats.tank_trans, "capacity": ctx.tank_ferry_stats.capacity },
        "islandMode": ctx.island_mode,
        "transportContext": { "ground": ctx.transport_context.ground, "air": ctx.transport_context.air, "naval": ctx.transport_context.naval, "hover": ctx.transport_context.hover },
        "ownTransporters": { "ground": ctx.own_transporters.ground, "air": ctx.own_transporters.air, "naval": ctx.own_transporters.naval, "hover": ctx.own_transporters.hover },
        "ferry": {
            "strandedShare": f.stranded_share, "stranded": f.stranded, "urgent": f.urgent, "measured": f.measured, "cost": f.cost, "want": f.want,
            "deliverable": domains(&f.deliverable), "needed": domains(&f.needed),
            "plans": ferry_plans.iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
            "unitsByPlan": f.units_by_plan.iter().map(|(p, u)| json!([p.0, p.1, flags(u)])).collect::<Vec<_>>(),
        },
        "banIndirects": ctx.ban_indirects, "indirectCo": ctx.indirect_co, "fieldedIndirects": ctx.fielded_indirects,
        "mapContext": { "shareIsland": map_context.share_island, "enemyIslandBuildings": map_context.enemy_island_buildings, "groundProbe": map_context.ground_probe },
        "captureTargets": capture_targets(&t, s, &inp.enemy_buildings).iter().map(|p| json!([p.0, p.1])).collect::<Vec<_>>(),
        "rolls": rolls, "drawCounter": rng.draw_counter,
        "admit": admit, "admitDrawCounter": admit_rng.draw_counter,
    })
}

/// `STAGE_B_OUT=<dir> cargo test -p commanderwars-core dump_stage_b -- --ignored` writes
/// `<dir>/fixture_<position>.json` (for node) and `<dir>/rust_<position>.json`.
#[test]
#[ignore]
fn dump_stage_b() {
    let dir = std::env::var("STAGE_B_OUT").expect("STAGE_B_OUT");
    for name in POSITIONS {
        let s = position(name);
        std::fs::write(format!("{dir}/fixture_{name}.json"), serde_json::to_string(&fixture(&s)).unwrap()).unwrap();
        std::fs::write(format!("{dir}/rust_{name}.json"), serde_json::to_string_pretty(&results(&s)).unwrap()).unwrap();
    }
}

/// Compares JSON values, numbers to 1e-9 relative.
pub(super) fn same(path: &str, got: &Value, want: &Value, errors: &mut Vec<String>) {
    match (got, want) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            if (a - b).abs() > 1e-9 * a.abs().max(b.abs()).max(1.0) {
                errors.push(format!("{path}: {a} vs {b}"));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                errors.push(format!("{path}: length {} vs {}", a.len(), b.len()));
                return;
            }
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                same(&format!("{path}[{i}]"), x, y, errors);
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            for (k, y) in b {
                match a.get(k) {
                    Some(x) => same(&format!("{path}.{k}"), x, y, errors),
                    None => errors.push(format!("{path}.{k}: missing")),
                }
            }
            for k in a.keys() {
                if !b.contains_key(k) {
                    errors.push(format!("{path}.{k}: extra"));
                }
            }
        }
        _ => {
            if got != want {
                errors.push(format!("{path}: {got} vs {want}"));
            }
        }
    }
}

fn check(name: &str, want: &str) {
    let s = position(name);
    let got = results(&s);
    let want: Value = serde_json::from_str(want).unwrap();
    let mut errors = Vec::new();
    same(name, &got, &want, &mut errors);
    assert!(errors.is_empty(), "{} differences:\n{}", errors.len(), errors.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// The skirmish position, from node running upstream's JS (`core/testdata/counterpoint_b_skirmish.json`).
#[test]
fn skirmish_position_matches_upstream() {
    check("skirmish", include_str!("../../testdata/counterpoint_b_skirmish.json"));
}

/// The split (island) position, from node running upstream's JS.
#[test]
fn split_position_matches_upstream() {
    check("split", include_str!("../../testdata/counterpoint_b_split.json"));
}

#[test]
fn planner_roll_is_xorshift_with_rejection() {
    let t = Tunables::default();
    let mut rng = PlannerRng::new(ROLL_SEED);
    assert_eq!(rng.next_planner_roll(&t, 1.0), 0);
    assert_eq!(rng.draw_counter, 0, "an upper bound of 1 draws nothing");
    // Same view, same seed.
    let s = skirmish_day1();
    assert_eq!(PlannerRng::from_state(&s), PlannerRng::from_state(&s.clone()));
    let mut next_day = s.clone();
    next_day.day += 1;
    assert_ne!(PlannerRng::from_state(&s).seed, PlannerRng::from_state(&next_day).seed);
}

#[test]
fn construction_lists_follow_commander_wars_order() {
    let s = split_day1();
    let base: Vec<U> = construction_list(&s, (2, 2)).iter().map(|&(k, _)| k).collect();
    assert_eq!(base, alloc::vec![U::Infantry, U::Mech, U::Recon, U::APC, U::Artillery, U::Tank, U::AntiAir, U::MdTank, U::Neotank, U::Missile, U::Rocket, U::MegaTank, U::Piperunner]);
    let port: Vec<U> = construction_list(&s, (6, 1)).iter().map(|&(k, _)| k).collect();
    assert_eq!(port, alloc::vec![U::BlackBoat, U::Lander, U::Cruiser, U::Sub, U::Battleship, U::Carrier]);
    // Colin's units cost 80%.
    let enemy_port = construction_list(&s, (8, 7));
    assert_eq!(enemy_port[1], (U::Lander, tables().unit(U::Lander).cost as i64 * 8 / 10));
}
