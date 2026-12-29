//! AWBW's Lab rule (this port's own addition; README, "Defending the HQ and the last Lab"): on a map
//! with no HQs, losing the last Lab loses the game. The skirmish map, with each HQ turned into a Lab.

use commanderwars_core::board::last_lab;
use commanderwars_normal_counterpoint::choose;
use libaw::actions::{legal_actions, Action, Then};
use libaw::data::UnitType;
use libaw::{fog, sim, Hp, State, Unit};

const ME: u32 = 101;
const THEM: u32 = 102;
const MINE: (u16, u16) = (1, 2);
const THEIRS: (u16, u16) = (13, 6);
const LAB: u16 = 145;

fn set(s: &mut State, p: (u16, u16), terrain: u16, owner: u32) {
    let w = s.width as usize;
    s.terrain[p.1 as usize * w + p.0 as usize] = terrain;
    let b = s.buildings.get_mut(&p).unwrap();
    b.terrain = terrain;
    b.owner = Some(owner);
}

fn skirmish() -> State {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/testdata/skirmish.json")).unwrap();
    let mut s = libaw::awbw::state_from(&serde_json::from_str(&text).unwrap());
    s.powers = true;
    s
}

fn labs() -> State {
    let mut s = skirmish();
    set(&mut s, MINE, LAB, ME);
    set(&mut s, THEIRS, LAB, THEM);
    s
}

fn add(s: &mut State, owner: u32, kind: UnitType, at: (u16, u16)) {
    let id = s.units.len() as u32 + 1;
    s.units.insert(id, Unit { id, owner, kind, x: at.0, y: at.1, hp: Hp::exact(100), fuel: 99, ammo: 0,
        moved: false, stunned: false, carried_by: None, cargo: vec![], dived: false });
}

#[test]
fn which_lab_decides() {
    let mut s = labs();
    assert_eq!((last_lab(&s, ME), last_lab(&s, THEM)), (Some(MINE), Some(THEIRS)));
    set(&mut s, (2, 5), LAB, ME);
    assert_eq!(last_lab(&s, ME), None, "a second Lab");
    let mut s = skirmish();
    set(&mut s, (2, 5), LAB, ME);
    assert_eq!(last_lab(&s, ME), None, "an HQ");
}

#[test]
fn attacks_a_soldier_capturing_its_last_lab() {
    let mut s = labs();
    s.buildings.get_mut(&MINE).unwrap().capture = 10;
    add(&mut s, THEM, UnitType::Infantry, MINE);
    add(&mut s, ME, UnitType::Infantry, (2, 4)); // a neutral Com Tower is one step away
    let a = choose(&s);
    assert!(matches!(a, Action::Move { then: Then::Attack { target }, .. } if target == MINE), "{a:?}");
    // With another Lab the game isn't at stake: it plays on as before.
    set(&mut s, (2, 2), LAB, ME);
    let a = choose(&s);
    assert!(matches!(a, Action::Move { then: Then::Capture, .. }), "{a:?}");
}

#[test]
fn stands_on_its_last_lab_when_a_soldier_comes() {
    let mut s = labs();
    add(&mut s, THEM, UnitType::Infantry, (4, 3));
    add(&mut s, ME, UnitType::Infantry, (2, 4));
    let a = choose(&s);
    assert!(matches!(&a, Action::Move { path, .. } if path.last() == Some(&MINE)), "{a:?}");
}

#[test]
fn takes_the_enemys_last_lab_first() {
    let mut s = labs();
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
fn lab_games_are_legal() {
    let mut s = labs();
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
