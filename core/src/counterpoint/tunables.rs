//! Counterpoint's tunables: upstream's `___counterpoint_user_tunables.js`, one field per key, with
//! that file's values as the defaults.
//!
//! Adapted from Commander Wars' Counterpoint production planner by TheMasterCreed
//! (resources/aidata/normal/__counterpointai.js and ___counterpoint_user_tunables.js, LGPL-3.0,
//! upstream 3205ace).
//!
//! Upstream reads most keys directly (`COUNTERPOINTAI.X`) and some through `_tunable(name)`, which
//! falls back to a compiled `X_DEFAULT` when the file's value is not a finite number. Every
//! compiled `X_DEFAULT` equals the file's value, and a typed field is always a number, so here a
//! field is simply read; `_tunable` has no counterpart. Comments are upstream's.

use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub struct Tunables {
    // ----- Main knobs -----
    /// Percent chance a factory rolls to prioritize capture units. 0 stops capper builds entirely.
    /// Upstream `CAPTURE_BASE_CHANCE`.
    pub capture_base_chance: f64,
    /// That roll only happens while the factory's reserved budget is this low, so rich factories
    /// build combat units instead.
    /// Upstream `CAP_ROLL_MAX_BUDGET`.
    pub cap_roll_max_budget: f64,
    /// On turn 1, narrow every factory to cappers (plus transports on island maps) when any exist.
    /// Upstream `TURN1_FORCE_CAPPERS`.
    pub turn1_force_cappers: bool,
    /// Lets the capper roll consider cappers this factory cannot afford, paid for out of another
    /// factory's reserve. Does nothing unless RECYCLE_UNUSED_BUDGET is on.
    /// Upstream `CAPPER_BORROW_FROM_RESERVE`.
    pub capper_borrow_from_reserve: bool,
    /// Percent chance a factory randomly builds nothing. Strategic holds are configured below.
    /// Upstream `RANDOM_BASE_SKIP_CHANCE`.
    pub random_base_skip_chance: f64,
    /// No random skipping before this day.
    /// Upstream `RANDOM_BASE_SKIP_MIN_DAY`.
    pub random_base_skip_min_day: f64,
    /// No random skipping unless the treasury is at least this large.
    /// Upstream `RANDOM_BASE_SKIP_MIN_FUNDS`.
    pub random_base_skip_min_funds: f64,
    /// Lets a factory spend funds no one reserved instead of passing when its own budget is short.
    /// Upstream `AVOID_BUDGET_BASE_SKIPS`.
    pub avoid_budget_base_skips: bool,
    /// Hands a finished factory's unspent budget to the factories that have not built yet.
    /// Upstream `RECYCLE_UNUSED_BUDGET`.
    pub recycle_unused_budget: bool,
    /// Minimum affordable-to-missed score ratio, 0 disables strategic holding.
    /// Upstream `HOLD_FOR_BETTER_RATIO`.
    pub hold_for_better_ratio: f64,
    /// Limits factories that bank surplus while still buying their cheapest candidate.
    /// Upstream `MAX_STRATEGIC_HOLDS_PER_TURN`.
    pub max_strategic_holds_per_turn: f64,
    /// Weight on the worst affordable next-turn reinforcement retaliation.
    /// Upstream `PHANTOM_RETAL_WEIGHT`.
    pub phantom_retal_weight: f64,
    /// Weight on the best hit against an affordable next-turn reinforcement.
    /// Upstream `PHANTOM_OFFENSE_WEIGHT`.
    pub phantom_offense_weight: f64,
    /// True derives reproducible daily seeds, false draws fresh daily seeds.
    /// Upstream `PLANNER_DETERMINISTIC_SEED`.
    pub planner_deterministic_seed: bool,
    /// Looks for factories again once the planned ones are done. Without this, a factory that had a
    /// unit parked on it when the turn's plan was drawn up sits idle even after the unit moves off.
    /// Upstream `LATE_FACTORY_RESCAN`.
    pub late_factory_rescan: bool,
    /// Holds back the cheapest ground capturer for each factory that is currently blocked by a unit
    /// parked on it, so the factories that can build right now cannot spend its money first. Turning
    /// this off lets an expensive transport be bought sooner at the cost of idling those factories.
    /// Upstream `RESERVE_BLOCKED_FACTORIES`.
    pub reserve_blocked_factories: bool,
    /// Prioritize surplus for higher-value builds without idling factories.
    /// Upstream `DYNAMIC_FLOOR`.
    pub dynamic_floor: bool,
    /// Raises the reservation of a factory that can build a capturer; it never lowers it below that
    /// capturer's own cost, so anything under the cheapest capturer price does nothing. 0 means
    /// reserve exactly the cheapest capturer, which keeps ground factories from sitting idle without
    /// hardcoding a price. Factories with no capturer reserve nothing and stay skippable.
    /// Upstream `FACTORY_FLOOR`.
    pub factory_floor: f64,
    /// Include known air, naval, and hover factories in cheapest-unit floors.
    /// Upstream `FLOOR_ALL_DOMAINS`.
    pub floor_all_domains: bool,
    /// Randomly choose which factories receive surplus instead of value ordering.
    /// Upstream `RANDOM_SURPLUS_FUNDING`.
    pub random_surplus_funding: bool,
    /// Turns of income a surplus target may cost beyond what is spare now; 0 means this turn only.
    /// Upstream `VALUE_TARGET_MAX_TURNS`.
    pub value_target_max_turns: f64,
    /// Lower values fund more factories with surplus.
    /// Upstream `SURPLUS_FUNDED_DIVISOR`.
    pub surplus_funded_divisor: f64,
    /// Upstream `SURPLUS_FUNDED_MIN`.
    pub surplus_funded_min: f64,
    /// Zero removes turn-to-turn variation in the funded count.
    /// Upstream `SURPLUS_FUNDED_JITTER`.
    pub surplus_funded_jitter: f64,
    /// How many factories nearest the fighting take turns holding the surplus; 1 always funds the closest.
    /// Upstream `SURPLUS_ROTATION_SLOTS`.
    pub surplus_rotation_slots: f64,
    /// Score multiplier for tank class units, meaning ground, direct, no capture, no cargo, and
    /// past both TANK_MIN_BASE_COST and TANK_MIN_MOVEMENT.
    /// Upstream `TANK_BONUS`.
    pub tank_bonus: f64,
    /// Raise to answer uncovered enemy air more aggressively; zero disables the boost.
    /// Upstream `AA_COVERAGE_URGENCY`.
    pub aa_coverage_urgency: f64,
    /// Lower values demote anti-air when no attack-capable enemy air exists.
    /// Upstream `AA_NO_AIR_DISCOUNT`.
    pub aa_no_air_discount: f64,
    /// Cap the boost when a small air share creates a large coverage ratio.
    /// Upstream `AA_COVERAGE_BOOST_MAX`.
    pub aa_coverage_boost_max: f64,
    /// Higher values permit fewer anti-air builds per turn.
    /// Upstream `AA_ENEMY_AIR_PER_UNIT`.
    pub aa_enemy_air_per_unit: f64,
    /// Score multiplier for indirects, applied unless a CO is granting them extra range.
    /// Upstream `INDIRECT_TAX`.
    pub indirect_tax: f64,
    /// Extra multiplier per indirect of that type already owned, compounding with each one.
    /// Upstream `INDIRECT_STACK_PENALTY`.
    pub indirect_stack_penalty: f64,
    /// Multiplier for each additional same-turn copy.
    /// Upstream `SAME_TURN_DUPLICATE_FACTOR` (TheMasterCreed's 681d94ff).
    pub same_turn_duplicate_factor: f64,
    /// Pure indirects above this projected count receive role-wide damping.
    /// Upstream `INDIRECT_ROLE_FREE_COUNT` (681d94ff).
    pub indirect_role_free_count: f64,
    /// Multiplier for each pure indirect above the free count.
    /// Upstream `INDIRECT_ROLE_STACK_FACTOR` (681d94ff).
    pub indirect_role_stack_factor: f64,
    /// Upstream `INDIRECT_SATURATION_FREE_COUNT`.
    pub indirect_saturation_free_count: f64,
    /// Let saturated indirect scores cross below competing negative scores.
    /// Upstream `INDIRECT_SATURATION_COST_WEIGHT`.
    pub indirect_saturation_cost_weight: f64,
    /// Negative disables the fielded indirect cap.
    /// Upstream `MAX_INDIRECT_UNITS`.
    pub max_indirect_units: f64,
    /// Ignore the indirect cap for COs with a positive range bonus.
    /// Upstream `MAX_INDIRECT_IGNORE_INDIRECT_CO`.
    pub max_indirect_ignore_indirect_co: bool,
    /// Island maps: score multiplier for air units that are not transports.
    /// Upstream `ISLAND_AIR_BONUS`.
    pub island_air_bonus: f64,
    /// Island maps: score multiplier for warships.
    /// Upstream `ISLAND_NAVAL_BONUS`.
    pub island_naval_bonus: f64,
    /// Island maps: score multiplier for any transport that can cross water, sea, hover or air.
    /// Upstream `ISLAND_NAVAL_TRANSPORT_BONUS`.
    pub island_naval_transport_bonus: f64,
    /// Island maps: score multiplier for tanks, which cannot reach another landmass unaided.
    /// Upstream `ISLAND_GROUND_TANK_PENALTY`.
    pub island_ground_tank_penalty: f64,
    /// How much a cheap enemy capture unit counts when deciding what needs countering. Cheap means
    /// at or below CHEAP_CAPPER_MAX_COST.
    /// Upstream `CAP_THREAT_MULTIPLIER`.
    pub cap_threat_multiplier: f64,
    /// Randomness of the final pick. Above 1 flattens the odds across candidates, below 1 favors
    /// the top scorer. Clamped to TEMPERATURE_MIN..TEMPERATURE_MAX.
    /// Upstream `TEMPERATURE`.
    pub temperature: f64,
    /// Reject negative combat picks when an affordable alternative exists.
    /// Upstream `SKIP_NEGATIVE_SCORERS`.
    pub skip_negative_scorers: bool,
    /// Reject fallback transports when an affordable alternative exists.
    /// Upstream `SKIP_UNWANTED_TRANSPORTERS`.
    pub skip_unwanted_transporters: bool,
    /// Starting ceiling on how much surplus a single factory may absorb. Raised automatically to
    /// the priciest unit any factory can see, so it never blocks a build outright.
    /// Upstream `FACTORY_BUDGET_CAP_FLOOR`.
    pub factory_budget_cap_floor: f64,
    /// Before this turn the cheapest capper always gets the TIGHT share below, regardless of pool.
    /// Upstream `CHEAPEST_CAPPER_TURN_GATE`.
    pub cheapest_capper_turn_gate: f64,
    /// Share of the pick weight handed to the cheapest capper when few are on offer.
    /// Upstream `CHEAPEST_CAPPER_BIAS_TIGHT`.
    pub cheapest_capper_bias_tight: f64,
    /// Its share once the roster is mid sized.
    /// Upstream `CHEAPEST_CAPPER_BIAS_BROAD`.
    pub cheapest_capper_bias_broad: f64,
    /// Its share once the roster is large, spreading picks across the other cappers.
    /// Upstream `CHEAPEST_CAPPER_BIAS_FLOOD`.
    pub cheapest_capper_bias_flood: f64,
    /// Pool sizes the three biases interpolate between. At or below NARROW the bias stays TIGHT,
    /// at WIDE it is BROAD, at or above VERY_WIDE it is FLOOD.
    /// Upstream `CAPPER_POOL_NARROW`.
    pub capper_pool_narrow: f64,
    /// Upstream `CAPPER_POOL_WIDE`.
    pub capper_pool_wide: f64,
    /// Upstream `CAPPER_POOL_VERY_WIDE`.
    pub capper_pool_very_wide: f64,
    /// Demote slower, costlier capper alternatives without changing the cheapest capper's bias.
    /// Upstream `CAPPER_VARIETY_MOVE_WEIGHT`.
    pub capper_variety_move_weight: f64,
    /// Preserve a minimum draw share for dominated capper alternatives.
    /// Upstream `CAPPER_VARIETY_MIN_SHARE`.
    pub capper_variety_min_share: f64,
    /// Weights for a unit's best, second best and third best matchup. Further matchups are ignored,
    /// so a unit is judged on what it beats, not on averaging over the whole enemy army.
    /// Upstream `TOP_N_WEIGHTS`.
    pub top_n_weights: Vec<f64>,
    /// Replaces INDIRECT_TAX when a CO is granting that indirect extra range.
    /// Upstream `INDIRECT_SPECIALIST_BONUS`.
    pub indirect_specialist_bonus: f64,
    /// Non island maps: effective range a warship needs before it stops being penalized for
    /// shooting land units. Effective range includes CO range bonuses.
    /// Upstream `NAVAL_VS_LAND_RANGE_CUTOFF`.
    pub naval_vs_land_range_cutoff: f64,
    /// Damage multiplier for a short ranged warship shooting land.
    /// Upstream `NAVAL_VS_LAND_SHORT_PENALTY`.
    pub naval_vs_land_short_penalty: f64,
    /// Damage multiplier for a range 1 warship shooting land.
    /// Upstream `NAVAL_VS_LAND_DIRECT_PENALTY`.
    pub naval_vs_land_direct_penalty: f64,
    /// How much an enemy indirect's damage counts against a tank when scoring that tank.
    /// Upstream `TANK_VS_INDIRECT_DEF_MUL`.
    pub tank_vs_indirect_def_mul: f64,
    /// A ground unit dealing less than this against armor is treated as AA and never as a tank.
    /// Upstream `TANK_AA_ARMORED_THRESHOLD`.
    pub tank_aa_armored_threshold: f64,
    /// Enemy capture unit HP above this is compressed logarithmically, so a wall of infantry does
    /// not drown out every other threat.
    /// Upstream `CAP_HP_SOFT_CAP`.
    pub cap_hp_soft_cap: f64,
    /// Damage weighted enemy direct attacker HP above this scales the retaliation estimate down.
    /// Upstream `ADJACENCY_RETAL_CAP`.
    pub adjacency_retal_cap: f64,
    /// Damage percent at which an attacker counts its full HP toward retaliation.
    /// Upstream `ADJACENCY_DAMAGE_NORM`.
    pub adjacency_damage_norm: f64,
    /// Island maps: score multiplier for ground units that neither capture, carry, nor count as tanks.
    /// Upstream `ISLAND_GROUND_SUPPORT_PENALTY`.
    pub island_ground_support_penalty: f64,
    /// Island maps: multiplier per transport already owned, compounding with each one.
    /// Upstream `ISLAND_TRANSPORT_DIVERSITY`.
    pub island_transport_diversity: f64,
    /// Island maps: multiplies how hard the enemy's air and naval share pulls the build order.
    /// Upstream `ISLAND_ROLE_NUDGE_MULTIPLIER`.
    pub island_role_nudge_multiplier: f64,
    /// Island maps: boost for tank capable transports when tanks outnumber ferry capacity.
    /// Upstream `ISLAND_TANK_FERRY_DEMAND_BOOST`.
    pub island_tank_ferry_demand_boost: f64,
    /// Share of capture targets that must be unwalkable before a transport that can actually deliver
    /// one is offered immediately rather than waiting for the per turn chance to climb. 0 means
    /// always offer it, 1 means only when nothing at all can be captured on foot.
    /// Upstream `FERRY_URGENT_STRANDED_SHARE`.
    pub ferry_urgent_stranded_share: f64,
    /// How many buildings are sampled when measuring what is unwalkable, counted separately for
    /// enemy and for neutral so a map full of enemy property cannot crowd the neutrals out.
    /// Upstream `FERRY_TARGET_SAMPLE`.
    pub ferry_target_sample: f64,
    /// Ceiling on island maps built per turn. Each one is a full flood fill of the map, and each
    /// distinct transport movement type needs its own, so this bounds the worst case.
    /// Upstream `MAX_ISLAND_MAPS`.
    pub max_island_maps: f64,
    /// Most transports the urgency above may buy outright. Past this count no more are bought at all
    /// on an island map that strands its targets; anywhere else the ordinary per turn chance below
    /// still applies. Raise it for maps where one boat cannot keep up, lower it to 1 to stop a
    /// second hull being rushed.
    /// Upstream `FERRY_MAX_HULLS`.
    pub ferry_max_hulls: f64,
    /// Ground capturers owned per transport wanted, up to the ceiling above. Lower means each new
    /// batch of capturers asks for another hull sooner.
    /// Upstream `FERRY_CAPPERS_PER_HULL`.
    pub ferry_cappers_per_hull: f64,
    /// Whether the AI may leave money unspent to afford a transport it cannot buy this turn. With
    /// this off it always spends what it has, so an expensive hull on a poor map is never reached.
    /// Upstream `SAVE_FOR_FERRY`.
    pub save_for_ferry: bool,
    /// How many turns of income the saving above may plan across. The test is money already spare
    /// plus this many turns of income, not income alone, so 1 still reaches a hull far dearer than
    /// one turn earns: the spare money accumulates until it does. Raising it only matters when
    /// income is thin, where it trades a longer gamble for arriving a turn sooner.
    /// Capturer budgets are reserved before any of this, so saving never idles a ground factory.
    /// Upstream `FERRY_SAVE_MAX_TURNS`.
    pub ferry_save_max_turns: f64,
    /// Whether the AI may bank for a unit that answers a threat it is currently short against, the
    /// way a player holds funds for a tank after seeing one built. Off means it always spends what it
    /// has and only ever counters with whatever this turn's money reaches.
    /// Upstream `SAVE_FOR_COUNTERS`.
    pub save_for_counters: bool,
    /// How short of an enemy unit class the AI must be before banking for an answer is considered.
    /// This is existing damage against that class over the damage needed to deal with it, so 0.5
    /// means "less than half covered". Raise it to bank more readily, lower it to bank only when
    /// nearly helpless. This is the main dial on how cautious the AI is with its money.
    /// Upstream `COUNTER_GAP_RATIO`.
    pub counter_gap_ratio: f64,
    /// How much better the banked-for unit must be than the best answer this turn's money already
    /// buys, as a damage multiple. 1.5 means it must hit half again as hard, which stops the AI
    /// waiting a turn for a marginal upgrade over something it could build right now.
    /// Upstream `COUNTER_WORTH_RATIO`.
    pub counter_worth_ratio: f64,
    /// How much better a delayed future lineup's utility must be than the current lineup's
    /// (TheMasterCreed's e7ace903; `COUNTER_WORTH_RATIO` when not finite). Upstream
    /// `COUNTER_UTILITY_WORTH_RATIO`.
    pub counter_utility_worth_ratio: f64,
    /// Utility lost per turn spent waiting for a future counter: the future lineup's utility is
    /// divided by `1 + tax * turns`. Upstream `SAVE_DELAY_UTILITY_TAX`.
    pub save_delay_utility_tax: f64,
    /// Turns of income the counter saving may plan across, same meaning as the ferry setting above.
    /// 1 keeps it to answers that are one turn away, which is what a player usually does.
    /// Upstream `COUNTER_SAVE_MAX_TURNS`.
    pub counter_save_max_turns: f64,
    /// First day the AI may bank for a counter. Before the enemy army is on the board the coverage
    /// reading is mostly noise, and holding money that early costs opening presence to answer a
    /// threat that does not exist yet. Ferry saving is not affected by this.
    /// Upstream `COUNTER_SAVE_MIN_DAY`.
    pub counter_save_min_day: f64,
    // ----- Internal scales and safety limits -----
    /// Denominator for every percent roll. Raising it makes all percent chances proportionally rarer.
    /// Upstream `PERCENT_MAX`.
    pub percent_max: f64,
    /// Lower clamp on every score multiplier in this file.
    /// Upstream `FACTOR_MIN`.
    pub factor_min: f64,
    /// Upper clamp on every score multiplier in this file.
    /// Upstream `FACTOR_MAX`.
    pub factor_max: f64,
    /// HP scale treated as full health.
    /// Upstream `NORMALIZED_HP_MAX`.
    pub normalized_hp_max: f64,
    /// Divisor converting 0 to 100 style HP onto the 0 to 10 scale.
    /// Upstream `PERCENT_HP_DIVISOR`.
    pub percent_hp_divisor: f64,
    /// Minimum cost for a ground unit to count as a tank. Raising it excludes cheap chassis.
    /// Upstream `TANK_MIN_BASE_COST`.
    pub tank_min_base_cost: f64,
    /// Minimum movement for a ground unit to count as a tank.
    /// Upstream `TANK_MIN_MOVEMENT`.
    pub tank_min_movement: f64,
    /// Scales the logarithmic tail above CAP_HP_SOFT_CAP. Raising it softens the compression.
    /// Upstream `CAP_HP_LOG_SCALE`.
    pub cap_hp_log_scale: f64,
    /// Island mode transport score, as a fraction of COST_SCALE rather than of the hull's own price,
    /// so that cheaper transports win on efficiency instead of losing for being cheap.
    /// Upstream `TRANSPORT_BASE_SCORE_FACTOR`.
    pub transport_base_score_factor: f64,
    /// Discounts the defensive half of an indirect's score, since it is rarely the one shot at.
    /// Upstream `INDIRECT_DEFENSE_FACTOR`.
    pub indirect_defense_factor: f64,
    /// How strongly the enemy's air and naval share boosts units that counter them.
    /// Upstream `ROLE_SHARE_FACTOR`.
    pub role_share_factor: f64,
    /// The same, for the enemy's indirect share.
    /// Upstream `INDIRECT_ROLE_SHARE_FACTOR`.
    pub indirect_role_share_factor: f64,
    /// Currency per cost unit. Threat and efficiency maths work in these units, not raw funds.
    /// Upstream `COST_SCALE`.
    pub cost_scale: f64,
    /// Cheap enemies are treated as at least this valuable when weighing threats.
    /// Upstream `THREAT_VALUE_FLOOR`.
    pub threat_value_floor: f64,
    /// Cost ceiling under which an enemy capturer gets CAP_THREAT_MULTIPLIER.
    /// Upstream `CHEAP_CAPPER_MAX_COST`.
    pub cheap_capper_max_cost: f64,
    /// Damage percentage at which a matchup counts as a hard counter.
    /// Upstream `HARD_COUNTER_DAMAGE`.
    pub hard_counter_damage: f64,
    /// Score multiplier for a hard counter, offensive or defensive.
    /// Upstream `HARD_COUNTER_FACTOR`.
    pub hard_counter_factor: f64,
    /// Candidate to enemy cost ratio above which a hard counter is judged overpriced.
    /// Upstream `EXPENSIVE_COUNTER_COST_RATIO`.
    pub expensive_counter_cost_ratio: f64,
    /// Reduced multiplier used for an overpriced hard counter.
    /// Upstream `EXPENSIVE_COUNTER_FACTOR`.
    pub expensive_counter_factor: f64,
    /// Converts enemy HP into the damage needed to cover it. Raising it makes existing coverage
    /// look thinner, so the AI keeps building answers for longer.
    /// Upstream `COVERAGE_DAMAGE_SCALE`.
    pub coverage_damage_scale: f64,
    /// Lower-damage counters contribute quadratically less coverage.
    /// Upstream `COVERAGE_QUALITY_DAMAGE`.
    pub coverage_quality_damage: f64,
    /// Score a candidate keeps even when its target is already fully covered.
    /// Upstream `GAP_FLOOR_BASE`.
    pub gap_floor_base: f64,
    /// Added to that floor per cost unit, so expensive units retain more score when saturated.
    /// Upstream `GAP_FLOOR_COST_FACTOR`.
    pub gap_floor_cost_factor: f64,
    /// Ceiling on the computed floor.
    /// Upstream `GAP_FLOOR_MAX`.
    pub gap_floor_max: f64,
    /// Coverage to need ratio above which a threat counts as oversaturated.
    /// Upstream `COVERAGE_SATURATION_RATIO`.
    pub coverage_saturation_ratio: f64,
    /// Hard minimum on the floor once saturation applies.
    /// Upstream `SATURATED_GAP_FLOOR_MIN`.
    pub saturated_gap_floor_min: f64,
    /// Subtracted from the floor once saturation applies.
    /// Upstream `SATURATED_GAP_REDUCTION`.
    pub saturated_gap_reduction: f64,
    /// Cap on the uncovered threat bonus. Raising it rewards unanswered threats more.
    /// Upstream `GAP_FACTOR_MAX`.
    pub gap_factor_max: f64,
    /// Mobility multiplier floor when the enemy is the faster one.
    /// Upstream `MOBILITY_BASE_FACTOR`.
    pub mobility_base_factor: f64,
    /// How much of the movement ratio is added on top of that floor.
    /// Upstream `MOBILITY_RATIO_FACTOR`.
    pub mobility_ratio_factor: f64,
    /// Fallback movement reference when no candidate roster is available.
    /// Upstream `MOBILITY_VALUE_REFERENCE`.
    pub mobility_value_reference: f64,
    /// Higher values reward above-median movement more sharply.
    /// Upstream `MOBILITY_VALUE_SLOPE`.
    pub mobility_value_slope: f64,
    /// Prevent slow units from losing all intrinsic value.
    /// Upstream `MOBILITY_VALUE_FLOOR`.
    pub mobility_value_floor: f64,
    /// Limit reach bonuses for unusually fast units.
    /// Upstream `MOBILITY_VALUE_CEIL`.
    pub mobility_value_ceil: f64,
    /// Credit air movement for ignoring terrain; one disables the bonus.
    /// Upstream `MOBILITY_AIR_REACH_BONUS`.
    pub mobility_air_reach_bonus: f64,
    /// Relevant threat profiles sampled for factory deployment time (TheMasterCreed's 29a2ba88).
    /// Upstream `DEPLOYMENT_TARGET_SAMPLE`.
    pub deployment_target_sample: f64,
    /// Penalty added for each deployment turn after the first.
    /// Upstream `DEPLOYMENT_TURN_WEIGHT`.
    pub deployment_turn_weight: f64,
    /// Lowest multiplier for a reachable deployment estimate.
    /// Upstream `DEPLOYMENT_FACTOR_FLOOR`.
    pub deployment_factor_floor: f64,
    /// Multiplier used only for a confidently unreachable deployment.
    /// Upstream `DEPLOYMENT_UNREACHABLE_FACTOR`.
    pub deployment_unreachable_factor: f64,
    /// Per duplicate score multiplier applied to every unit type, keeping armies mixed.
    /// Upstream `UNIT_DIVERSITY_FACTOR`.
    pub unit_diversity_factor: f64,
    /// Exponent on cost in the cost biased ordering. Raising it favors expensive units harder.
    /// Upstream `COST_WEIGHT_EXPONENT`.
    pub cost_weight_exponent: f64,
    /// Exponent on score per cost. Raising it sharpens picks towards the single best scorer.
    /// Upstream `SCORE_EFFICIENCY_EXPONENT`.
    pub score_efficiency_exponent: f64,
    /// Exponent on raw cost in the same weight. Raising it tilts picks towards pricier units.
    /// Upstream `SCORE_VALUE_EXPONENT`.
    pub score_value_exponent: f64,
    /// Lower clamp on TEMPERATURE.
    /// Upstream `TEMPERATURE_MIN`.
    pub temperature_min: f64,
    /// Upper clamp on TEMPERATURE.
    /// Upstream `TEMPERATURE_MAX`.
    pub temperature_max: f64,
    /// Deadband around 1.0 within which the temperature step is skipped entirely.
    /// Upstream `TEMPERATURE_EPSILON`.
    pub temperature_epsilon: f64,
    /// Cap on the summed random weights before a roll.
    /// Upstream `MAX_RANDOM_WEIGHT_TOTAL`.
    pub max_random_weight_total: f64,
    /// Most buildable units weighed in one pass. Past this the pass gives up rather than crawl.
    /// Upstream `MAX_CANDIDATE_COUNT`.
    pub max_candidate_count: f64,
    /// Most compact threat entries retained per candidate.
    /// Upstream `MAX_COVERAGE_PROFILE_ENTRIES` (681d94ff).
    pub max_coverage_profile_entries: f64,
    /// Most fielded unit ids retained in the daily baseline.
    /// Upstream `MAX_DYNAMIC_BASELINE_COUNTS` (681d94ff).
    pub max_dynamic_baseline_counts: f64,
    /// Most enemy unit ids retained in the daily baseline.
    /// Upstream `MAX_DYNAMIC_BASELINE_THREATS` (681d94ff).
    pub max_dynamic_baseline_threats: f64,
    /// Most deployment path queries in one planning pass (29a2ba88).
    /// Upstream `MAX_DEPLOYMENT_PATH_QUERIES`.
    pub max_deployment_path_queries: f64,
    /// Most map nodes expanded by one deployment query.
    /// Upstream `MAX_DEPLOYMENT_PATH_NODES`.
    pub max_deployment_path_nodes: f64,
    /// Most production plans tracked in a turn, one per building or special action.
    /// Upstream `MAX_PLAN_COUNT`.
    pub max_plan_count: f64,
    /// Most candidates stored on a single plan.
    /// Upstream `MAX_PLAN_CANDIDATES`.
    pub max_plan_candidates: f64,
    /// Most candidates across all plans in saved planner state.
    /// Upstream `MAX_TOTAL_PLAN_CANDIDATES`.
    pub max_total_plan_candidates: f64,
    /// Largest RNG draw counter accepted from a restored save.
    /// Upstream `MAX_PLANNER_DRAW_COUNT`.
    pub max_planner_draw_count: f64,
    /// Longest serialized planner state accepted from a save. Anything longer is discarded.
    /// Upstream `MAX_PLANNER_STATE_LENGTH`.
    pub max_planner_state_length: f64,
    // ----- Transport build chances -----
    /// Island maps, ground transports: ceiling on the first transport chance.
    /// Upstream `ISLAND_GROUND_TRANSPORT_MAX_CHANCE`.
    pub island_ground_transport_max_chance: f64,
    /// Its base before the per turn ramp; turn 1 already adds one step.
    /// Upstream `ISLAND_GROUND_TRANSPORT_BASE_CHANCE`.
    pub island_ground_transport_base_chance: f64,
    /// Percentage points added per turn.
    /// Upstream `ISLAND_GROUND_TRANSPORT_TURN_STEP`.
    pub island_ground_transport_turn_step: f64,
    /// Flat chance for a second one.
    /// Upstream `ISLAND_GROUND_TRANSPORT_ONE_CHANCE`.
    pub island_ground_transport_one_chance: f64,
    /// Flat chance with two or more already owned.
    /// Upstream `ISLAND_GROUND_TRANSPORT_MANY_CHANCE`.
    pub island_ground_transport_many_chance: f64,
    /// Island maps, sea and air transports: ceiling on the first transport chance.
    /// Upstream `ISLAND_TRANSPORT_MAX_CHANCE`.
    pub island_transport_max_chance: f64,
    /// Its base before the per turn ramp; turn 1 already adds one step.
    /// Upstream `ISLAND_TRANSPORT_BASE_CHANCE`.
    pub island_transport_base_chance: f64,
    /// Percentage points added per turn.
    /// Upstream `ISLAND_TRANSPORT_TURN_STEP`.
    pub island_transport_turn_step: f64,
    /// Flat chance with exactly one owned.
    /// Upstream `ISLAND_TRANSPORT_ONE_CHANCE`.
    pub island_transport_one_chance: f64,
    /// Flat chance with exactly two owned.
    /// Upstream `ISLAND_TRANSPORT_TWO_CHANCE`.
    pub island_transport_two_chance: f64,
    /// Flat chance with exactly three owned.
    /// Upstream `ISLAND_TRANSPORT_THREE_CHANCE`.
    pub island_transport_three_chance: f64,
    /// Flat chance with exactly four owned.
    /// Upstream `ISLAND_TRANSPORT_FOUR_CHANCE`.
    pub island_transport_four_chance: f64,
    /// Flat chance beyond the fourth bracket.
    /// Upstream `ISLAND_TRANSPORT_MANY_CHANCE`.
    pub island_transport_many_chance: f64,
    /// Non island maps: ceiling on the first transport chance.
    /// Upstream `CONNECTED_TRANSPORT_MAX_CHANCE`.
    pub connected_transport_max_chance: f64,
    /// Its base before the per turn ramp; turn 1 already adds one step.
    /// Upstream `CONNECTED_TRANSPORT_BASE_CHANCE`.
    pub connected_transport_base_chance: f64,
    /// Percentage points added per turn.
    /// Upstream `CONNECTED_TRANSPORT_TURN_STEP`.
    pub connected_transport_turn_step: f64,
    /// Flat chance with exactly one owned.
    /// Upstream `CONNECTED_TRANSPORT_ONE_CHANCE`.
    pub connected_transport_one_chance: f64,
    /// Flat chance with two or more owned.
    /// Upstream `CONNECTED_TRANSPORT_MANY_CHANCE`.
    pub connected_transport_many_chance: f64,
}

impl Default for Tunables {
    /// The values of upstream's `___counterpoint_user_tunables.js`.
    fn default() -> Tunables {
        Tunables {
            capture_base_chance: 30.0,
            cap_roll_max_budget: 5000.0,
            turn1_force_cappers: true,
            capper_borrow_from_reserve: true,
            random_base_skip_chance: 0.0,
            random_base_skip_min_day: 2.0,
            random_base_skip_min_funds: 15000.0,
            avoid_budget_base_skips: false,
            recycle_unused_budget: true,
            hold_for_better_ratio: 0.25,
            max_strategic_holds_per_turn: 3.0,
            phantom_retal_weight: 0.5,
            phantom_offense_weight: 0.5,
            planner_deterministic_seed: false,
            late_factory_rescan: true,
            reserve_blocked_factories: true,
            dynamic_floor: true,
            factory_floor: 0.0,
            floor_all_domains: false,
            random_surplus_funding: false,
            value_target_max_turns: 1.0,
            surplus_funded_divisor: 3.0,
            surplus_funded_min: 1.0,
            surplus_funded_jitter: 1.0,
            surplus_rotation_slots: 3.0,
            tank_bonus: 1.5,
            aa_coverage_urgency: 4.0,
            aa_no_air_discount: 0.35,
            aa_coverage_boost_max: 25.0,
            aa_enemy_air_per_unit: 2.5,
            indirect_tax: 0.7,
            indirect_stack_penalty: 0.5,
            same_turn_duplicate_factor: 0.55,
            indirect_role_free_count: 2.0,
            indirect_role_stack_factor: 0.75,
            indirect_saturation_free_count: 2.0,
            indirect_saturation_cost_weight: 60.0,
            max_indirect_units: -1.0,
            max_indirect_ignore_indirect_co: true,
            island_air_bonus: 1.5,
            island_naval_bonus: 1.6,
            island_naval_transport_bonus: 3.0,
            island_ground_tank_penalty: 0.5,
            cap_threat_multiplier: 0.25,
            temperature: 1.0,
            skip_negative_scorers: true,
            skip_unwanted_transporters: true,
            factory_budget_cap_floor: 30000.0,
            cheapest_capper_turn_gate: 4.0,
            cheapest_capper_bias_tight: 0.9,
            cheapest_capper_bias_broad: 0.5,
            cheapest_capper_bias_flood: 0.2,
            capper_pool_narrow: 3.0,
            capper_pool_wide: 6.0,
            capper_pool_very_wide: 10.0,
            capper_variety_move_weight: 1.0,
            capper_variety_min_share: 0.1,
            top_n_weights: alloc::vec![1.0, 0.7, 0.4],
            indirect_specialist_bonus: 1.5,
            naval_vs_land_range_cutoff: 4.0,
            naval_vs_land_short_penalty: 0.25,
            naval_vs_land_direct_penalty: 0.05,
            tank_vs_indirect_def_mul: 0.4,
            tank_aa_armored_threshold: 30.0,
            cap_hp_soft_cap: 4.0,
            adjacency_retal_cap: 4.0,
            adjacency_damage_norm: 100.0,
            island_ground_support_penalty: 0.05,
            island_transport_diversity: 0.7,
            island_role_nudge_multiplier: 5.0,
            island_tank_ferry_demand_boost: 2.5,
            ferry_urgent_stranded_share: 0.5,
            ferry_target_sample: 24.0,
            max_island_maps: 6.0,
            ferry_max_hulls: 2.0,
            ferry_cappers_per_hull: 2.0,
            save_for_ferry: true,
            ferry_save_max_turns: 1.0,
            save_for_counters: true,
            counter_gap_ratio: 0.5,
            counter_worth_ratio: 1.5,
            counter_utility_worth_ratio: 1.25,
            save_delay_utility_tax: 0.25,
            counter_save_max_turns: 1.0,
            counter_save_min_day: 3.0,
            percent_max: 100.0,
            factor_min: 0.001,
            factor_max: 1000.0,
            normalized_hp_max: 10.0,
            percent_hp_divisor: 10.0,
            tank_min_base_cost: 6000.0,
            tank_min_movement: 5.0,
            cap_hp_log_scale: 1.5,
            transport_base_score_factor: 0.1,
            indirect_defense_factor: 0.8,
            role_share_factor: 0.5,
            indirect_role_share_factor: 0.3,
            cost_scale: 1000.0,
            threat_value_floor: 1000.0,
            cheap_capper_max_cost: 3000.0,
            hard_counter_damage: 70.0,
            hard_counter_factor: 2.0,
            expensive_counter_cost_ratio: 3.5,
            expensive_counter_factor: 1.3,
            coverage_damage_scale: 100.0,
            coverage_quality_damage: 55.0,
            gap_floor_base: 0.2,
            gap_floor_cost_factor: 0.01,
            gap_floor_max: 0.5,
            coverage_saturation_ratio: 1.5,
            saturated_gap_floor_min: 0.05,
            saturated_gap_reduction: 0.2,
            gap_factor_max: 1.5,
            mobility_base_factor: 0.5,
            mobility_ratio_factor: 0.5,
            mobility_value_reference: 5.0,
            mobility_value_slope: 0.5,
            mobility_value_floor: 0.5,
            mobility_value_ceil: 1.5,
            mobility_air_reach_bonus: 1.25,
            deployment_target_sample: 3.0,
            deployment_turn_weight: 0.30,
            deployment_factor_floor: 0.35,
            deployment_unreachable_factor: 0.05,
            unit_diversity_factor: 0.85,
            cost_weight_exponent: 1.5,
            score_efficiency_exponent: 1.5,
            score_value_exponent: 0.3,
            temperature_min: 0.1,
            temperature_max: 10.0,
            temperature_epsilon: 0.001,
            max_random_weight_total: 1000000000.0,
            max_candidate_count: 65536.0,
            max_coverage_profile_entries: 16.0,
            max_dynamic_baseline_counts: 65536.0,
            max_dynamic_baseline_threats: 65536.0,
            max_deployment_path_queries: 256.0,
            max_deployment_path_nodes: 65536.0,
            max_plan_count: 512.0,
            max_plan_candidates: 512.0,
            max_total_plan_candidates: 32768.0,
            max_planner_draw_count: 1000000000.0,
            max_planner_state_length: 8388608.0,
            island_ground_transport_max_chance: 20.0,
            island_ground_transport_base_chance: 3.0,
            island_ground_transport_turn_step: 2.0,
            island_ground_transport_one_chance: 3.0,
            island_ground_transport_many_chance: 1.0,
            island_transport_max_chance: 95.0,
            island_transport_base_chance: 25.0,
            island_transport_turn_step: 12.0,
            island_transport_one_chance: 60.0,
            island_transport_two_chance: 40.0,
            island_transport_three_chance: 25.0,
            island_transport_four_chance: 15.0,
            island_transport_many_chance: 8.0,
            connected_transport_max_chance: 75.0,
            connected_transport_base_chance: 5.0,
            connected_transport_turn_step: 7.0,
            connected_transport_one_chance: 2.0,
            connected_transport_many_chance: 1.0,
        }
    }
}

/// Upstream `PLANNER_HARD_LIMITS`: ceilings the tunables cannot raise.
pub mod hard_limits {
    pub const MAX_PLAN_COUNT: f64 = 512.0;
    pub const MAX_PLAN_CANDIDATES: f64 = 512.0;
    pub const MAX_TOTAL_PLAN_CANDIDATES: f64 = 32768.0;
    pub const MAX_PLANNER_DRAW_COUNT: f64 = 1_000_000_000.0;
    pub const MAX_PLANNER_STATE_LENGTH: f64 = 8_388_608.0;
    pub const MAX_CANDIDATE_COUNT: f64 = 65536.0;
    pub const MAX_COVERAGE_PROFILE_ENTRIES: f64 = 16.0;
    pub const MAX_DYNAMIC_BASELINE_COUNTS: f64 = 65536.0;
    pub const MAX_DYNAMIC_BASELINE_THREATS: f64 = 65536.0;
    pub const DEPLOYMENT_TARGET_SAMPLE: f64 = 16.0;
    pub const MAX_DEPLOYMENT_PATH_QUERIES: f64 = 1024.0;
    pub const MAX_DEPLOYMENT_PATH_NODES: f64 = 1048576.0;
    /// Kept under the signed limit of the engine's bounded random API.
    pub const MAX_RANDOM_WEIGHT_TOTAL: f64 = 1_000_000_000.0;
}

fn floor(v: f64) -> f64 {
    libm::floor(v)
}

impl Tunables {
    /// `_ceilingLimit(name)`: the tunable floored and clamped to 1..its hard limit.
    pub fn ceiling_limit(value: f64, ceiling: f64) -> f64 {
        let configured = if value.is_finite() { floor(value) } else { ceiling };
        super::clamp(configured, 1.0, ceiling)
    }

    /// `_plannerLimit(name, minimum)`: the tunable floored and clamped to minimum..its hard limit.
    pub fn planner_limit(value: f64, minimum: f64, maximum: f64) -> f64 {
        let v = if value.is_finite() { floor(value) } else { minimum };
        super::clamp(v, minimum, maximum)
    }

    /// `_candidateLimit`.
    pub fn candidate_limit(&self) -> usize {
        Self::ceiling_limit(self.max_candidate_count, hard_limits::MAX_CANDIDATE_COUNT) as usize
    }

    /// `_randomWeightLimit`.
    pub fn random_weight_limit(&self) -> f64 {
        Self::ceiling_limit(self.max_random_weight_total, hard_limits::MAX_RANDOM_WEIGHT_TOTAL)
    }

    /// `_plannerLimit("MAX_PLAN_CANDIDATES", 1)`.
    pub fn plan_candidate_limit(&self) -> usize {
        Self::planner_limit(self.max_plan_candidates, 1.0, hard_limits::MAX_PLAN_CANDIDATES) as usize
    }

    /// `_plannerLimit("MAX_COVERAGE_PROFILE_ENTRIES", 1)`.
    pub fn coverage_profile_entries_limit(&self) -> usize {
        Self::planner_limit(self.max_coverage_profile_entries, 1.0, hard_limits::MAX_COVERAGE_PROFILE_ENTRIES) as usize
    }

    /// `_plannerLimit("MAX_DYNAMIC_BASELINE_COUNTS", 1)`.
    pub fn dynamic_baseline_counts_limit(&self) -> usize {
        Self::planner_limit(self.max_dynamic_baseline_counts, 1.0, hard_limits::MAX_DYNAMIC_BASELINE_COUNTS) as usize
    }

    /// `_plannerLimit("MAX_DYNAMIC_BASELINE_THREATS", 1)`.
    pub fn dynamic_baseline_threats_limit(&self) -> usize {
        Self::planner_limit(self.max_dynamic_baseline_threats, 1.0, hard_limits::MAX_DYNAMIC_BASELINE_THREATS) as usize
    }

    /// `_plannerLimit("DEPLOYMENT_TARGET_SAMPLE", 1)`.
    pub fn deployment_target_sample_limit(&self) -> usize {
        Self::planner_limit(self.deployment_target_sample, 1.0, hard_limits::DEPLOYMENT_TARGET_SAMPLE) as usize
    }

    /// `_plannerLimit("MAX_DEPLOYMENT_PATH_QUERIES", 1)`.
    pub fn deployment_path_queries_limit(&self) -> usize {
        Self::planner_limit(self.max_deployment_path_queries, 1.0, hard_limits::MAX_DEPLOYMENT_PATH_QUERIES) as usize
    }

    /// `_plannerLimit("MAX_DEPLOYMENT_PATH_NODES", 1)`.
    pub fn deployment_path_nodes_limit(&self) -> usize {
        Self::planner_limit(self.max_deployment_path_nodes, 1.0, hard_limits::MAX_DEPLOYMENT_PATH_NODES) as usize
    }

    /// `_plannerLimit("MAX_PLAN_COUNT", 1)`.
    pub fn plan_count_limit(&self) -> usize {
        Self::planner_limit(self.max_plan_count, 1.0, hard_limits::MAX_PLAN_COUNT) as usize
    }

    /// `_captureBaseChance`: 0 when not positive, else capped at `PERCENT_MAX`.
    pub fn capture_base_chance(&self) -> f64 {
        let chance = if self.capture_base_chance.is_finite() { self.capture_base_chance } else { 0.0 };
        if chance <= 0.0 {
            return 0.0;
        }
        self.percent_max.min(chance)
    }

    /// `_capperBuildsAllowed`.
    pub fn capper_builds_allowed(&self) -> bool {
        self.capture_base_chance() > 0.0
    }

    /// `_safeFactor`: a non-finite factor reads as `FACTOR_MIN`, then clamped to
    /// `FACTOR_MIN..FACTOR_MAX`.
    pub fn safe_factor(&self, factor: f64) -> f64 {
        let numeric = super::finite_number(factor, self.factor_min);
        super::clamp(numeric, self.factor_min, self.factor_max)
    }

    /// `_flipFactor`: multiplies a positive score by the factor and divides a negative or zero one
    /// by it, so a factor above 1 always helps.
    pub fn flip_factor(&self, score: f64, factor: f64) -> f64 {
        let safe_score = super::finite_number(score, 0.0);
        let safe_factor = self.safe_factor(factor);
        if safe_score > 0.0 { safe_score * safe_factor } else { safe_score / safe_factor }
    }
}
