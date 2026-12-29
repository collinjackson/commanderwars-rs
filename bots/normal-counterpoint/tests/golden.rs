//! Counterpoint's picks, recorded so that a change to them is always deliberate: self-play games on the
//! repo's skirmish map (always) and on the pilot maps (when `PILOT_MAPS` names a folder holding
//! `m<id>.json` start states, AWBW's format), each pick's index hashed per game. Last recorded
//! when the bots began to defend their HQ (README, "Defending the HQ and the last Lab").
//! `GOLDEN_WRITE=1` rewrites `core/testdata/counterpoint_picks.json`.

use commanderwars_normal_counterpoint::pick_index;
use libaw::actions::{legal_actions, Action};
use libaw::{fog, sim, State};
use serde_json::{json, Value};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/testdata/counterpoint_picks.json");
const PILOT_MAPS: [&str; 5] = ["m36927", "m77060", "m61748", "m56354", "m80184"];

fn load(path: &str) -> Option<State> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&text).unwrap();
    let mut s = libaw::awbw::state_from(&v);
    s.powers = true;
    Some(s)
}

/// Plays `days` days of self-play and returns (picks, FNV-1a 64 of the pick indexes).
fn self_play(mut s: State, days: u32, seed: u64) -> (u64, String) {
    let mut x = seed;
    let mut roll = move |lo: i32, hi: i32| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        lo + ((x >> 33) % (hi - lo + 1) as u64) as i32
    };
    let mut h: u64 = 0xcbf29ce484222325;
    let mut n = 0;
    let mut this_turn = 0;
    while sim::winner(&s).is_none() && s.day <= days {
        let view = fog::player_view(&s, s.current);
        let i = pick_index(&view);
        for b in i.to_le_bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
        n += 1;
        let a = if i < 0 { Action::EndTurn } else { legal_actions(&view)[i as usize].clone() };
        this_turn = if a == Action::EndTurn { 0 } else { this_turn + 1 };
        let a = if this_turn > 400 { Action::EndTurn } else { a };
        sim::step(&mut s, &a, &mut roll).unwrap();
    }
    (n, format!("{h:016x}"))
}

fn games() -> Vec<(String, State, u32)> {
    let skirmish = load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../core/testdata/skirmish.json")).unwrap();
    let mut v = vec![("skirmish".to_string(), skirmish, 30)];
    if let Ok(dir) = std::env::var("PILOT_MAPS") {
        for m in PILOT_MAPS {
            if let Some(s) = load(&format!("{dir}/{m}.json")) {
                v.push((m.to_string(), s, 15));
            }
        }
    }
    v
}

#[test]
fn counterpoint_picks_unchanged() {
    let want: Value = std::fs::read_to_string(GOLDEN).ok().map(|t| serde_json::from_str(&t).unwrap()).unwrap_or(json!({}));
    let mut got = want.clone();
    let mut checked = 0;
    for (name, s, days) in games() {
        let (n, h) = self_play(s, days, 7);
        eprintln!("{name}: {n} picks, {h}");
        let entry = json!({ "days": days, "picks": n, "hash": h });
        if std::env::var("GOLDEN_WRITE").is_ok() {
            got[&name] = entry;
        } else {
            assert_eq!(want.get(&name), Some(&entry), "{name}: Counterpoint's picks changed");
            checked += 1;
        }
    }
    if std::env::var("GOLDEN_WRITE").is_ok() {
        std::fs::write(GOLDEN, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
    } else {
        assert!(checked > 0);
    }
}
