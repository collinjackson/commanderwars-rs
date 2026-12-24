//! `InfluenceFrontMap` (ai/influencefrontmap.cpp, Robosturm, LGPL-3.0, at 3205ace): how much
//! each side's production and units weigh on every tile, and `getMapInfluenceModifier`.

use crate::board::{co_unit_value, has_weapons, idx, IslandMaps, Pfs};
use alloc::vec::Vec;
use libaw::actions::build_menu;
use libaw::data::tables;
use libaw::{PlayerId, State, Unit};

pub struct InfluenceMap {
    /// Per tile, per player (index into `State::players`).
    values: Vec<Vec<i32>>,
    own: Vec<i32>,
    enemy: Vec<i32>,
}

fn income(s: &State, pid: PlayerId) -> f32 {
    let n = s.buildings.iter().filter(|(_, b)| b.owner == Some(pid) && libaw::rules::is_income_property(b.terrain)).count();
    (n as i64 * s.funds_per_property) as f32
}

impl InfluenceMap {
    /// `addBuildingInfluence`.
    pub fn new(s: &State, islands: &mut IslandMaps) -> InfluenceMap {
        let n = s.terrain.len();
        let players = s.players.len();
        let mut values = alloc::vec![alloc::vec![0i32; players]; n];
        let incomes: Vec<f32> = s.players.iter().map(|p| income(s, p.id)).collect();
        const FULL_RANGE: f32 = 6.0;
        for (&pos, b) in &s.buildings {
            let Some(owner) = b.owner else { continue };
            let Some(pi) = s.players.iter().position(|p| p.id == owner) else { continue };
            let list = build_menu(s, pos);
            if list.is_empty() {
                continue;
            }
            let single = incomes[pi] / list.len() as f32;
            for (kind, _) in &list {
                let isl = islands.of(s, tables().unit(*kind).move_type);
                for y in 0..s.height {
                    for x in 0..s.width {
                        if isl.same(s, (x, y), pos) {
                            let d = libaw::rules::dist((x, y), pos) as f32;
                            let v = if d > FULL_RANGE { single / (d / FULL_RANGE + 1.0) } else { single };
                            values[idx(s, (x, y))][pi] += v as i32;
                        }
                    }
                }
            }
        }
        InfluenceMap { values, own: Vec::new(), enemy: Vec::new() }
    }

    /// `addUnitInfluence`.
    pub fn add_unit(&mut self, s: &State, u: &Unit, pfs: &Pfs, movepoints: i32) {
        if !(has_weapons(u) || !u.cargo.is_empty()) {
            return;
        }
        let Some(pi) = s.players.iter().position(|p| p.id == u.owner) else { return };
        let value = co_unit_value(s, u);
        for p in pfs.nodes(s, i32::MAX) {
            let cost = pfs.cost(s, p).unwrap_or(0) as f32;
            let mut divider = 1.0;
            if movepoints > 0 && cost > 0.0 && cost > movepoints as f32 {
                divider = cost / movepoints as f32 + 1.0;
            }
            self.values[idx(s, p)][pi] += (value / divider) as i32;
        }
    }

    /// `updateOwners` for player `me`.
    pub fn update_owners(&mut self, s: &State, me: PlayerId) {
        let n = self.values.len();
        self.own = alloc::vec![0; n];
        self.enemy = alloc::vec![0; n];
        for t in 0..n {
            for (pi, p) in s.players.iter().enumerate() {
                let infl: i32 = s.players.iter().enumerate().filter(|(_, q)| s.allied(q.id, p.id)).map(|(qi, _)| self.values[t][qi]).sum();
                if !s.allied(p.id, me) {
                    self.enemy[t] = self.enemy[t].max(infl);
                } else {
                    self.own[t] = self.own[t].max(infl);
                }
                let _ = pi;
            }
        }
    }

    /// `NormalAi::getMapInfluenceModifier`, with TheMasterCreed's `InfluenceContest::getRatio`
    /// in place of upstream's ratio, which divides by zero when we have no influence on a tile.
    pub fn modifier(&self, s: &State, u: &Unit, p: libaw::actions::Pos, ignore: f32, multiplier: f32) -> f32 {
        let t = idx(s, p);
        let own = self.own[t] as f32;
        let enemy = self.enemy[t] as f32;
        let ratio = if enemy <= 0.0 {
            0.0
        } else if enemy > own {
            1.0 - own / enemy
        } else if own > 0.0 {
            -(1.0 - enemy / own)
        } else {
            0.0
        };
        if ratio.abs() > ignore {
            ratio * co_unit_value(s, u) * multiplier
        } else {
            0.0
        }
    }
}
