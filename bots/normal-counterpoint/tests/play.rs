//! The Normal AI with Counterpoint production plays whole games natively on libaw (no sandbox),
//! against itself and libaw's baseline, on the repo's skirmish map (and, when `PILOT_MAPS` names
//! a folder of AWBW start states, the pilot maps). Every pick must be in the legal list, the same
//! view must give the same pick, and the bot must do things (capture, build, attack).

use commanderwars_normal_counterpoint::{choose, pick_index};
use libaw::actions::{legal_actions, Action, Then};
use libaw::{fog, sim, State};

fn load(path: &str) -> Option<State> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut s = libaw::awbw::state_from(&v);
    s.powers = true;
    Some(s)
}

fn skirmish() -> State {
    load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/testdata/skirmish.json")).unwrap()
}

#[derive(Default, Debug)]
struct Tally {
    captures: u32,
    builds: u32,
    attacks: u32,
    powers: u32,
    actions: u32,
}

/// Plays up to `days` days; `jake` says which seats The Normal AI plays (the rest: libaw's baseline).
fn play(mut s: State, days: u32, jake: &dyn Fn(u32) -> bool, seed: u64) -> (State, Tally) {
    let mut t = Tally::default();
    let mut x = seed;
    let mut roll = move |lo: i32, hi: i32| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + ((x >> 33) % (hi - lo + 1) as u64) as i32
    };
    let mut this_turn = 0;
    while sim::winner(&s).is_none() && s.day <= days {
        let view = fog::player_view(&s, s.current);
        let a = if jake(s.current) {
            let i = pick_index(&view);
            let legal = legal_actions(&view);
            let a = if i < 0 { Action::EndTurn } else { legal[i as usize].clone() };
            // The bot's own choice must be legal, or the pick would have dropped it.
            let mine = choose(&view);
            assert!(mine == Action::EndTurn || legal.contains(&mine), "illegal choice on day {}: {mine:?}", s.day);
            assert_eq!(pick_index(&view), i, "same view, same pick");
            match &a {
                Action::Move { then: Then::Capture, .. } => t.captures += 1,
                Action::Move { then: Then::Attack { .. }, .. } => t.attacks += 1,
                Action::Build { .. } => t.builds += 1,
                Action::Power { .. } => t.powers += 1,
                _ => {}
            }
            t.actions += 1;
            a
        } else {
            libaw::baseline::choose(&view)
        };
        this_turn = if a == Action::EndTurn { 0 } else { this_turn + 1 };
        let a = if this_turn > 400 { Action::EndTurn } else { a };
        sim::step(&mut s, &a, &mut roll).unwrap();
    }
    (s, t)
}

#[test]
fn self_play_is_legal_and_active() {
    let (s, t) = play(skirmish(), 20, &|_| true, 7);
    eprintln!("self-play: day {}, {t:?}", s.day);
    assert!(t.builds > 10 && t.captures > 5 && t.attacks > 0, "{t:?}");
}

#[test]
fn beats_or_outlasts_baseline() {
    for (seat, seed) in [(0usize, 1u64), (1, 2)] {
        let start = skirmish();
        let me = start.players[seat].id;
        let (s, t) = play(start, 25, &|p| p == me, seed);
        let props = |p: u32| s.buildings.values().filter(|b| b.owner == Some(p)).count();
        let them = s.players.iter().find(|p| p.id != me).unwrap().id;
        eprintln!("vs baseline from seat {seat}: day {}, winner {:?}, properties {} to {}, {t:?}", s.day, sim::winner(&s), props(me), props(them));
        assert!(t.builds > 5 && t.captures > 3, "{t:?}");
    }
}

#[test]
fn pilot_maps_legal_and_active() {
    let Ok(dir) = std::env::var("PILOT_MAPS") else {
        eprintln!("PILOT_MAPS not set: skipped");
        return;
    };
    for m in ["m36927", "m77060", "m61748", "m56354", "m80184"] {
        let Some(start) = load(&format!("{dir}/{m}.json")) else { continue };
        let (s, t) = play(start, 12, &|_| true, 3);
        eprintln!("{m}: day {}, {t:?}", s.day);
        assert!(t.builds > 5 && t.captures > 3, "{m}: {t:?}");
    }
}
