//! Defending the HQ (this port's own addition; README, "Defending the HQ and the last Lab"), on the
//! repo's skirmish map: small made-up positions around the HQ at (1, 2).

use commanderwars_core::board::deciding_buildings;
use commanderwars_normal_counterpoint::choose;
use libaw::actions::{legal_actions, Action, Then};
use libaw::data::UnitType;
use libaw::{fog, sim, Hp, State, Unit};

const ME: u32 = 101;
const THEM: u32 = 102;
const MINE: (u16, u16) = (1, 2);
const THEIRS: (u16, u16) = (13, 6);

fn skirmish() -> State {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/testdata/skirmish.json")).unwrap();
    let mut s = libaw::awbw::state_from(&serde_json::from_str(&text).unwrap());
    s.powers = true;
    s
}

fn add(s: &mut State, owner: u32, kind: UnitType, at: (u16, u16)) -> u32 {
    let id = s.units.len() as u32 + 1;
    s.units.insert(id, Unit { id, owner, kind, x: at.0, y: at.1, hp: Hp::exact(100), fuel: 60, ammo: 9,
        moved: false, stunned: false, carried_by: None, cargo: vec![], dived: false });
    id
}

/// My whole turn: every action, in order.
fn turn(mut s: State) -> (Vec<Action>, State) {
    let mut out = vec![];
    while s.current == ME && sim::winner(&s).is_none() {
        let a = choose(&s);
        assert!(a == Action::EndTurn || legal_actions(&s).contains(&a), "{a:?}");
        out.push(a.clone());
        assert!(out.len() < 100, "a turn that doesn't end");
        sim::step(&mut s, &a, &mut |lo, hi| (lo + hi) / 2).unwrap();
    }
    (out, s)
}

#[test]
fn the_hq_decides_the_game() {
    let s = skirmish();
    assert_eq!((deciding_buildings(&s, ME), deciding_buildings(&s, THEM)), (vec![MINE], vec![THEIRS]));
}

#[test]
fn attacks_a_soldier_capturing_its_hq_before_capturing() {
    let mut s = skirmish();
    s.buildings.get_mut(&MINE).unwrap().capture = 10;
    add(&mut s, THEM, UnitType::Infantry, MINE);
    add(&mut s, ME, UnitType::Infantry, (2, 4)); // a neutral Com Tower is one step away
    let a = choose(&s);
    assert!(matches!(a, Action::Move { then: Then::Attack { target }, .. } if target == MINE), "{a:?}");
}

#[test]
fn every_unit_in_reach_attacks_until_the_soldier_is_gone() {
    let mut s = skirmish();
    s.buildings.get_mut(&MINE).unwrap().capture = 10;
    add(&mut s, THEM, UnitType::Infantry, MINE);
    add(&mut s, THEM, UnitType::AntiAir, (3, 3)); // a better trade for the Tank
    add(&mut s, ME, UnitType::Tank, (3, 5));
    add(&mut s, ME, UnitType::Infantry, (2, 4));
    let (acts, s) = turn(s);
    let hits = acts.iter().filter(|a| matches!(a, Action::Move { then: Then::Attack { target }, .. } if *target == MINE)).count();
    let left = s.unit_at(MINE.0, MINE.1).map(|u| (u.owner, u.hp.display_hi()));
    assert!(hits == 2 || left.is_none_or(|(o, _)| o == ME), "{hits} attacks, {left:?} left: {acts:?}");
    assert!(matches!(acts[0], Action::Move { then: Then::Attack { target }, .. } if target == MINE), "{acts:?}");
}

#[test]
fn stays_on_its_hq_while_a_soldier_is_a_turn_away() {
    let mut s = skirmish();
    let guard = add(&mut s, ME, UnitType::Infantry, MINE);
    add(&mut s, THEM, UnitType::Infantry, (3, 3));
    let (acts, s) = turn(s);
    assert_eq!((s.units[&guard].x, s.units[&guard].y), MINE, "{acts:?}");
}

#[test]
fn leaves_its_hq_when_no_soldier_can_reach_it() {
    // A soldier across the map, and a Tank next door (which can't capture): off to work as before.
    let mut s = skirmish();
    let guard = add(&mut s, ME, UnitType::Infantry, MINE);
    add(&mut s, THEM, UnitType::Infantry, (12, 6));
    add(&mut s, THEM, UnitType::Tank, (6, 3));
    let (acts, s) = turn(s);
    assert_ne!((s.units[&guard].x, s.units[&guard].y), MINE, "{acts:?}");
}

#[test]
fn takes_the_enemys_hq_first() {
    let mut s = skirmish();
    for p in [MINE, THEIRS] {
        s.buildings.get_mut(&p).unwrap().capture = 10;
    }
    add(&mut s, THEM, UnitType::Infantry, MINE);
    add(&mut s, ME, UnitType::Infantry, (2, 4));
    add(&mut s, ME, UnitType::Infantry, THEIRS);
    let a = choose(&s);
    sim::step(&mut s, &a, &mut |lo, _| lo).unwrap();
    assert!(sim::winner(&s).is_some(), "{a:?}");
}

#[test]
fn hq_games_are_legal() {
    let mut s = skirmish();
    let mut n = 0;
    while sim::winner(&s).is_none() && s.day <= 20 {
        let view = fog::player_view(&s, s.current);
        let a = choose(&view);
        assert!(a == Action::EndTurn || legal_actions(&view).contains(&a), "day {}: {a:?}", s.day);
        n = if a == Action::EndTurn { 0 } else { n + 1 };
        assert!(n < 400, "a turn that doesn't end");
        sim::step(&mut s, &a, &mut |lo, hi| (lo + hi) / 2).unwrap();
    }
}
