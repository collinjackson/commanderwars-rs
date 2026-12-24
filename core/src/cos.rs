//! Per-CO AI hooks ported from Commander Wars' CO scripts (resources/scripts/cos/*.js and
//! general/co.js, Robosturm, LGPL-3.0) at 3205ace, for AWBW's COs.
//!
//! Notes on how upstream resolves these (game/co.cpp, ai/coreai.cpp):
//! - Every CO object has `Constructor.prototype = CO`, and `Interpreter::exists` uses QJSValue
//!   property lookup, which follows the prototype chain. So `getAiCoUnitBonus` always exists
//!   (the base returns 1) and `valid` is always true for every CO. The caller's fallback in
//!   `CoreAI::getAiCoUnitMultiplier` is therefore never reached for these COs.
//! - `CO::getAiCoUnitBonus` clamps the result to +-20 (`MAX_CO_UNIT_VALUE`).
//! - `CO::getAiUsePower` returns PowerMode_Unknown when the script returns a non-number (for
//!   example Andy's script falls off the end). `CoreAI::useCOPower` only acts on Power and
//!   Superpower, so Unknown behaves like Off and is mapped to `PowerUse::Off` here.
use libaw::data::{Co, UnitType};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerUse {
    Off,
    Power,
    Superpower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnMode {
    StartOfDay,
    DuringDay,
    EndOfDay,
}

/// What upstream's getAiUsePower reads.
pub struct PowerInput {
    pub can_power: bool,    // co.canUsePower()
    pub can_super: bool,    // co.canUseSuperpower()
    pub power_surplus: f64, // getPowerFilled() - getPowerStars() (stars of the small power)
    pub unit_count: i32,
    pub repair_units: i32,   // own units with rounded HP < 10
    pub indirect_units: i32, // own units with base max range > 1
    pub direct_units: i32,   // all other own units
    pub enemy_units: i32,
    pub funds: i64,
    pub turn_mode: TurnMode,
    // No ported function needs more fields.
}

/// CO.getAiUsePowerAlways
fn use_always(i: &PowerInput) -> PowerUse {
    if i.can_super {
        PowerUse::Superpower
    } else if i.power_surplus <= 0.5 && i.can_power {
        PowerUse::Power
    } else {
        PowerUse::Off
    }
}

/// CO.getAiUsePowerAtStart
fn use_at_start(i: &PowerInput) -> PowerUse {
    if i.turn_mode == TurnMode::StartOfDay {
        use_always(i)
    } else {
        PowerUse::Off
    }
}

/// CO.getAiUsePowerAtEnd
fn use_at_end(i: &PowerInput) -> PowerUse {
    if i.turn_mode == TurnMode::EndOfDay {
        use_always(i)
    } else {
        PowerUse::Off
    }
}

/// CO.getAiUsePowerAtUnitCount(co, powerSurplus, turnMode, unitCount): COs pass a specific
/// count as the fourth argument (the fifth, `count`, is never passed and never read).
fn use_at_unit_count(i: &PowerInput, unit_count: i32) -> PowerUse {
    if i.turn_mode == TurnMode::StartOfDay && unit_count >= 5 {
        use_always(i)
    } else {
        PowerUse::Off
    }
}

/// "cop spam" scripts (Colin, Sasha, Kindle): superpower, else power, no surplus check.
fn spam_cop(i: &PowerInput) -> PowerUse {
    if i.can_super {
        PowerUse::Superpower
    } else if i.can_power {
        PowerUse::Power
    } else {
        PowerUse::Off
    }
}

/// "scop spam" scripts (Rachel, Olaf, Hawke): superpower only.
fn spam_scop(i: &PowerInput) -> PowerUse {
    if i.can_super {
        PowerUse::Superpower
    } else {
        PowerUse::Off
    }
}

/// Upstream's CO.getAiUsePower for `co` (NoCO: Off).
pub fn ai_use_power(co: Co, i: &PowerInput) -> PowerUse {
    match co {
        Co::NoCO => PowerUse::Off,
        // cos/co_andy.js: at start of day, superpower if possible; else (surplus <= 0.5 and
        // power ready) the unit-count rule on the number of damaged units. Any other path
        // returns undefined upstream (Unknown, treated as Off).
        Co::Andy => {
            if i.turn_mode == TurnMode::StartOfDay {
                if i.can_super {
                    PowerUse::Superpower
                } else if i.power_surplus <= 0.5 && i.can_power {
                    use_at_unit_count(i, i.repair_units)
                } else {
                    PowerUse::Off
                }
            } else {
                PowerUse::Off
            }
        }
        // cos/co_max.js: unit-count rule on direct units.
        Co::Max => use_at_unit_count(i, i.direct_units),
        // cos/co_grit.js: unit-count rule on indirect units.
        Co::Grit => use_at_unit_count(i, i.indirect_units),
        // cos/co_jess.js: unit-count rule on direct units.
        Co::Jess => use_at_unit_count(i, i.direct_units),
        // cos/co_drake.js: always.
        Co::Drake => use_always(i),
        // cos/co_eagle.js: end of day.
        Co::Eagle => use_at_end(i),
        // cos/co_rachel.js, co_olaf.js, co_hawke.js: superpower only.
        // Departure: these scripts are declared (co, powerSurplus, turnMode) but upstream calls
        // them with nine arguments; they ignore the arguments, so the result is unaffected.
        Co::Rachel | Co::Olaf | Co::Hawke => spam_scop(i),
        // cos/co_colin.js, co_sasha.js, co_kindle.js: superpower, else power.
        Co::Colin | Co::Sasha | Co::Kindle => spam_cop(i),
        // No override upstream (cos/co_<name>.js define none): base CO.getAiUsePower
        // = CO.getAiUsePowerAtStart.
        Co::Sami
        | Co::Hachi
        | Co::Jake
        | Co::Nell
        | Co::Javier
        | Co::Kanbei
        | Co::Sensei
        | Co::Sonja
        | Co::Grimm
        | Co::Adder
        | Co::Lash
        | Co::Koal
        | Co::Flak
        | Co::Jugger
        | Co::Sturm
        | Co::VonBolt => use_at_start(i),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Infantry,
    Ground,
    Air,
    Naval,
}

/// Commander Wars `unit.getUnitType()`.
fn class(u: UnitType) -> Class {
    use UnitType::*;
    match u {
        Infantry | Mech => Class::Infantry,
        Fighter | Bomber | BCopter | TCopter | Stealth | BlackBomb => Class::Air,
        Battleship | Cruiser | Lander | Sub | BlackBoat | Carrier => Class::Naval,
        _ => Class::Ground,
    }
}

/// Commander Wars `unit.getBaseMaxRange()`. In upstream every unit has max range >= 1 (APC and
/// other unarmed units set 1). Departure: Piperunner (2-5 upstream) counts as indirect too, and
/// Carrier is indirect as instructed (upstream 2-6).
fn max_range_gt1(u: UnitType) -> bool {
    use UnitType::*;
    matches!(u, Artillery | Rocket | Missile | Battleship | Carrier | Piperunner)
}

/// Upstream's getAiCoUnitBonus(co, unit): returns (value, valid). `valid` is true for every CO
/// because the base CO.getAiCoUnitBonus is reachable through the prototype chain (see the
/// module note). Values are clamped to +-20 like CO::getAiCoUnitBonus.
pub fn ai_co_unit_bonus(co: Co, unit: UnitType) -> (f32, bool) {
    let c = class(unit);
    let ranged = max_range_gt1(unit);
    let v: f32 = match co {
        // cos/co_max.js
        Co::Max => {
            if !ranged && c != Class::Infantry {
                3.0
            } else if ranged {
                -3.0
            } else {
                1.0
            }
        }
        // cos/co_sami.js
        Co::Sami => {
            if unit != UnitType::Infantry {
                if c == Class::Infantry {
                    8.0
                } else if !ranged {
                    -1.0
                } else {
                    2.0
                }
            } else {
                2.0
            }
        }
        // cos/co_grit.js
        Co::Grit => {
            if ranged {
                6.0
            } else if c == Class::Ground {
                -1.0
            } else {
                1.0
            }
        }
        // cos/co_drake.js
        Co::Drake => match c {
            Class::Naval => 6.0,
            Class::Air => -2.0,
            _ => 1.0,
        },
        // cos/co_eagle.js
        Co::Eagle => match c {
            Class::Naval => -2.0,
            Class::Air => 6.0,
            _ => 1.0,
        },
        // cos/co_jess.js
        Co::Jess => {
            if c == Class::Air || c == Class::Naval {
                -2.0
            } else if c != Class::Infantry {
                2.0
            } else {
                1.0
            }
        }
        // cos/co_sensei.js
        Co::Sensei => {
            if unit == UnitType::BCopter {
                8.0
            } else if c == Class::Infantry {
                5.0
            } else if c == Class::Air {
                3.0
            } else {
                1.0
            }
        }
        // All others return 1 (their own script or the base CO.getAiCoUnitBonus).
        _ => 1.0,
    };
    (v.clamp(-20.0, 20.0), true)
}

/// Upstream's getAiCoBuildRatioModifier (default 1.0).
pub fn ai_co_build_ratio_modifier(co: Co) -> f32 {
    match co {
        Co::Max => 10.0, // cos/co_max.js
        Co::Sami => 0.5, // cos/co_sami.js
        Co::Grit => 0.1, // cos/co_grit.js
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inp(turn: TurnMode) -> PowerInput {
        PowerInput {
            can_power: true,
            can_super: false,
            power_surplus: 0.0,
            unit_count: 8,
            repair_units: 0,
            indirect_units: 0,
            direct_units: 6,
            enemy_units: 5,
            funds: 0,
            turn_mode: turn,
        }
    }

    #[test]
    fn default_only_at_start() {
        assert_eq!(ai_use_power(Co::Sonja, &inp(TurnMode::StartOfDay)), PowerUse::Power);
        assert_eq!(ai_use_power(Co::Sonja, &inp(TurnMode::EndOfDay)), PowerUse::Off);
        let mut i = inp(TurnMode::StartOfDay);
        i.can_super = true;
        assert_eq!(ai_use_power(Co::Sonja, &i), PowerUse::Superpower);
        i.can_super = false;
        i.power_surplus = 0.6;
        assert_eq!(ai_use_power(Co::Sonja, &i), PowerUse::Off);
        assert_eq!(ai_use_power(Co::NoCO, &i), PowerUse::Off);
    }

    #[test]
    fn custom_rules() {
        let i = inp(TurnMode::StartOfDay);
        assert_eq!(ai_use_power(Co::Max, &i), PowerUse::Power); // 6 direct >= 5
        assert_eq!(ai_use_power(Co::Grit, &i), PowerUse::Off); // 0 indirect
        assert_eq!(ai_use_power(Co::Andy, &i), PowerUse::Off); // 0 damaged
        assert_eq!(ai_use_power(Co::Eagle, &inp(TurnMode::EndOfDay)), PowerUse::Power);
        assert_eq!(ai_use_power(Co::Colin, &inp(TurnMode::DuringDay)), PowerUse::Power);
        let mut j = inp(TurnMode::DuringDay);
        j.power_surplus = 3.0;
        assert_eq!(ai_use_power(Co::Drake, &j), PowerUse::Off);
        assert_eq!(ai_use_power(Co::Rachel, &j), PowerUse::Off);
        j.can_super = true;
        assert_eq!(ai_use_power(Co::Rachel, &j), PowerUse::Superpower);
    }

    #[test]
    fn bonuses() {
        assert_eq!(ai_co_unit_bonus(Co::Max, UnitType::Tank), (3.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Max, UnitType::Artillery), (-3.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Max, UnitType::Mech), (1.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Sami, UnitType::Mech), (8.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Sami, UnitType::Infantry), (2.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Sami, UnitType::Tank), (-1.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Sensei, UnitType::BCopter), (8.0, true));
        assert_eq!(ai_co_unit_bonus(Co::Andy, UnitType::Tank), (1.0, true));
        assert_eq!(ai_co_build_ratio_modifier(Co::Max), 10.0);
        assert_eq!(ai_co_build_ratio_modifier(Co::Andy), 1.0);
    }
}
