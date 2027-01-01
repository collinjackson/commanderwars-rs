# commanderwars-rs

AIs from [Commander Wars](https://github.com/Robosturm/Commander_Wars), a moddable Advance Wars
clone by Robosturm (LGPL-3.0), ported to Rust as
[libaw-arena](https://github.com/collinjackson/libaw-arena) bots. Each AI is its own crate under
`bots/` and builds its own WebAssembly module. What several AIs share (upstream's `CoreAI` helpers,
the influence map, the production system and the CO hooks) lives in `core/`. Everything is ported
from upstream commit
[`3205ace`](https://github.com/Robosturm/Commander_Wars/tree/3205ace6b8e20e4c30c73de89b5a3d6ecb640b2c),
with fixes by TheMasterCreed, fork branch
[`feature/coordinated-ai-clean`](https://github.com/TheMasterCreed/Commander_Wars/tree/feature/coordinated-ai-clean)
(LGPL-3.0).

These are ports running on [libaw](https://github.com/collinjackson/libaw)'s engine, not upstream's
code. Their results say nothing about how the originals play in Commander Wars. libaw's AWBW rules
are the only rules source: damage, luck, terrain, movement costs, CO powers and prices all come from
libaw, and Commander Wars' own engine and unit scripts aren't used. Each bot reads the arena's `VIEW`
answer, as libaw-arena's `bots/baseline` does. libaw is pinned in `Cargo.toml` to the commit
libaw-arena's referee is built with.

| AI | Crate | Module | Upstream |
|---|---|---|---|
| Normal, standard production | `bots/normal` | `commanderwars_normal.wasm` | `ai/normalai.cpp`, `ai/coreai*.cpp`, `ai/capturebuildingselector.cpp`, `ai/transporterselector.cpp`, `ai/influencefrontmap.cpp`, `ai/productionSystem/simpleproductionsystem.cpp`, `resources/aidata/normal/` |
| Normal, Counterpoint production | `bots/normal-counterpoint` | `commanderwars_normal_counterpoint.wasm` | the Normal AI's, plus `resources/aidata/normal/__counterpointai.js`, `___counterpoint_user_tunables.js`, `counterpoint.ini`, `__aibehaviordispatch.js` |

Not ported yet: the Normal AI's Offensive and Defensive weight sets, Very Easy, and the unfinished
Heavy AI.

## Normal

**The Normal AI, adapted from Commander Wars by Robosturm (LGPL-3.0)**, with fixes by
TheMasterCreed. It uses heuristics and no search. On each decision it runs upstream's steps in
order and takes the first action one of them finds:

1. a CO power, if the CO's start-of-day rule says so (`cos/co_*.js`'s `getAiUsePower`);
2. captures (`CaptureBuildingSelector`), joins of damaged capturers, support moves, attacks scored
   by funds damage and the influence map, repairs and refills by transports;
3. moves toward targets by upstream's targeted pathfinding, loading of units with nothing to do,
   transport moves and unloads, and moving off factories;
4. builds by `SimpleProductionSystem` with the Normal AI's `COREAI` army distribution;
5. the same steps again with the transport system in use and far enemies left out;
6. a CO power by the end-of-day rule, else end the turn.

The weights are upstream's `resources/aidata/normal/normal.ini`, copied unchanged into
`core/data/normal.ini` (Robosturm, LGPL-3.0); keys the file doesn't set take upstream's defaults
from `normalai.cpp`.

### Departures from upstream

- **Stateless decisions.** An arena bot keeps nothing between decisions, so each one is the same as
  upstream's AI started anew before that action: every step looks at every unit that hasn't moved.
  Production state upstream keeps is rebuilt from the board:
  - opening infantry: built while I have fewer than 6 units (upstream orders 6 and counts them down);
  - units built this turn: my moved units standing on my factories;
  - naval and air battles: recomputed each call from the map's islands and factories;
  - transporters: no "at most every 3 days" gap, since the last order day is unknown.
- **Order and chance.** Upstream shuffles some lists (`randomize`) and rolls `GlobalUtils::randInt`
  for production; here the order is fixed (units row by row, as `GameMap::getSpUnits` gives them)
  and the rolls come from a small generator seeded by the position, so the same view always gives
  the same pick.
- **AWBW's rules through libaw.** Damage estimates use libaw's damage with average luck (the mean
  of its lowest and highest roll) in place of Commander Wars' formulas. Only AWBW's units exist:
  `COREAI`'s groups drop Commander Wars units AWBW lacks (Sniper, Motorbike, Duster and others).
  AWBW has no buildings that fire, so building damage and silo use are left out, as are terrain
  attacks (Pipe Seams) and fog scouting.
- **Pathfinding.** Upstream's targeted pathfinding is A* over its cost map; this port uses
  Dijkstra with the same costs, the same fuel budget and the same penalty for occupied tiles.
  Moves use libaw's own path to the chosen tile.
- **Transports.** Upstream's capture-transporter selection and its nearest-unload fallback are
  skipped; unload targets are simplified to the enemies, buildings and capture targets upstream
  reads.
- **Influence map.** Built once per decision and not rebuilt after the first `moveUnits` pass.
- **CO hooks.** `getCoGroupModifier` averages the CO's unit bonus over AWBW's units only. The power
  surplus comes from libaw's power meter in stars. Piperunner and Carrier count as indirect units.
- **TheMasterCreed's fixes**, from fork branch `feature/coordinated-ai-clean`:
  - `70e4aa9975`: the influence ratio (`InfluenceContest::getRatio`), which upstream computes by
    dividing by my influence even where it is zero; applied.
  - `15c848886a`: the fast damage estimate counts the defender's base damage in the counter slot;
    applied, also in support damage.
  - `28aa72a36d`: counter damage is memoized only when no damage was taken, and the damage taken
    is passed through to the counter; applied.
  - `842f22a5fb`: unload candidates are chosen from the transport's cargo correctly; applied.
  - `2225500908`: a cap on building threat; moot, since AWBW has no buildings that fire.
  - `d554dae3a6`: far-away capture reservations scoped to the day; moot, since nothing carries
    over between decisions.
  - `79cfde7ef9`: weapon-slot rejection; not needed, since libaw picks the weapon.

  Nothing from that branch's coordinator is ported.

## Normal with Counterpoint

**The Normal AI with the Counterpoint production planner by TheMasterCreed** (Commander Wars'
"Counterpoint" AI behavior rule, LGPL-3.0, as merged upstream at `3205ace`). It plays the Normal AI
above, with two changes, as upstream's `AiBehavior_Counterpoint` does for a Normal AI player:

- the weights are `resources/aidata/normal/counterpoint.ini` read over normal.ini, copied unchanged
  into `core/data/counterpoint.ini` (more risk when moving, earlier counters, a wider enemy horizon,
  less weight on counter damage);
- every build comes from Counterpoint in place of the standard production system. Counterpoint
  scores each unit a factory offers against the whole enemy army (damage dealt and taken, gaps in
  my coverage, the units the enemy could build next turn, mobility, ferries on island maps), splits
  the treasury into per-factory budgets (capturer floors, value targets, saving for a ferry or a
  counter, strategic holds for a stronger unit), orders each factory's units by weighted draws,
  and buys the first pick that fits. When it builds nothing, the AI builds nothing, as upstream.

The planner is in `core/src/counterpoint/`, with upstream's function names and its tunables
(`___counterpoint_user_tunables.js`) as `Tunables`.

**TheMasterCreed's newer Counterpoint commits**, from fork branch
[`ai/counterpoint-improvements`](https://github.com/TheMasterCreed/Commander_Wars/tree/ai/counterpoint-improvements)
(LGPL-3.0), are ported over the merged version, one Rust commit each, and the tunables take that
branch's values:

- `16e354f7` track confirmed builds: a plan records that its build was executed, and the day's
  anti-air and indirect counts read only executed builds. Each decision here starts the day's plans
  afresh, so those counts are zero until the build at hand.
- `047e10cd` split static combat scoring: a unit's score is a static part (damage dealt and taken
  against the army and the phantoms, with the threats behind it) and a dynamic part (coverage
  gaps, mobility, anti-air need, ferry demand, diversity, indirect stacking). Coverage gaps now
  weigh the strongest threats once, not each enemy; ferries are scored too; the combat draw reads
  the stored scores.
- `681d94ff` marginal purchase utility: the day's first planning context sets a baseline of the
  fielded army and the threats (one per enemy unit type), and each candidate gets a purchase
  utility, its static score adjusted for copies fielded and bought this turn, projected coverage,
  anti-air shortfall, indirect stacking and mobility. Scores now take the candidates' median
  movement as the mobility reference.
- `e7ace903` unify production utility: purchase utility now drives everything that read the order
  score: the combat draw's weights, value targets, holds and skips, and picking within a plan,
  which compares whole lineups (this plan's pick plus what the others can still buy, each counted
  against the earlier picks). Urgent ferry hulls, day 1 cappers and borrowing cappers go first.
  Saving for a counter weighs the future lineup's utility, taxed per turn of waiting, against
  today's.
- `29a2ba88` deployment time: for up to three threats a candidate answers, the turns it needs from
  its factory to bring the nearest such enemy into range (a path search over libaw's movement
  costs, which port his engine-side `estimateCounterpointDeploymentTurns`; units do not block, as
  in his). A known estimate replaces intrinsic mobility in the purchase utility, and a unit that
  cannot reach any of them is all but ruled out.
- `f8855346` lineup semantics: the purchase utility rebuilds the static score from each threat's
  contribution, scaled by how much of that threat the turn's projection still leaves uncovered,
  instead of averaging coverage factors; island ferries are valued by the tanks waiting for them.
  Counter saving buys the future lineup only from units legal to build (his `ACTION_BUILD_UNITS`
  reports every listed unit legal, so the same holds here), within each plan's floor, and the
  day's anti-air and indirect allowances cap it. The deployment search counts whole turns, so a
  move that does not fit in this turn's movement waits for the next. If the path-query budget runs
  out, no candidate keeps a deployment estimate.
- `52760f83` planner tie behavior: a candidate's offense profile keeps its strongest real threats
  and, apart from them, as many phantoms, so phantoms no longer crowd out real threats. Equal
  utilities in a counter lineup go to the cheaper unit before plan order.

### Departures from upstream

- **Stateless decisions.** Upstream plans the day once (`prepareProduction`, `onNewBuildQueue`),
  saves the plans in a game variable and works through them on each build. Here every build
  decision plans the day afresh from the board and then runs upstream's build scan once; builds made
  earlier in the day show as occupied factories and a smaller treasury. Saving, loading and
  checking the planner state are left out.
- **Random draws.** Upstream's counter-mode xorshift stream is kept, but seeded from a hash of the
  day, the player and the map (upstream: from the game, the day and the player, or at random, its
  default), and each decision starts the stream afresh.
- **No special production.** AWBW has no Black Hole factories or nests, so the special phase plans
  nothing (it still sets the day's anti-air and indirect targets, as upstream's does) and the
  factory menu hooks are left out.
- **AWBW's units and rules through libaw.** Only AWBW's units exist. A factory's list is libaw's
  build menu at the owner's CO prices, in Commander Wars' list order. Base damage is libaw's damage
  chart, one weapon per unit. Islands are libaw's movement costs, indirect range bonuses libaw's CO
  rules. A build counts as executed when libaw calls it legal.
- **Order.** Units and buildings are taken row by row (upstream shuffles its building list); the
  build scan sees factories nearest an enemy first, as the standard production system does.
- **Fog.** Counterpoint reads what the view shows, enemy units and funds included.

## Defending the HQ and the last Lab

**This is commanderwars-rs's own addition, not Robosturm's or TheMasterCreed's work.** On AWBW a
player loses the game with their HQ, or, on a map with no HQ, with their last Lab. The Normal AI
gives an enemy soldier on its HQ extra weight (`AntiCaptureHqBonus`), but it captures before it
attacks, turns down trades that lose funds, and doesn't see a capture coming. Commander Wars has no
Lab rule at all: there a Lab is one more building. So before the Normal AI's own steps, both ports
here take a new one (`guard_seats` in `bots/normal/src/normal.rs`, `deciding_buildings` in
`core/src/board.rs`):

- take the enemy's HQ or last Lab, if that wins this turn;
- else attack an enemy soldier standing on the bot's own, with every unit that can, until it is gone;
- else, while an enemy soldier could be there next turn (for a last Lab, within two turns), keep a
  unit on it, or send one.

For a last Lab, upstream's extra weight for an enemy on its HQ and its first pick of an enemy HQ to
capture count too.

## Results

Measured before the bots defended their HQ and last Lab (above).
Commander Wars Normal (standard production), measured 2026-12-24 in libaw-arena's referee, 30 days,
no fog, on five two-player AWBW maps, each pair playing once from each seat (50 games for each bot):

| Bot | Won | Drawn | Lost |
|---|---|---|---|
| JakeMan ([defendpeace-rs](https://github.com/collinjackson/defendpeace-rs)) | 47 | 1 | 2 |
| **Commander Wars Normal** | 39 | 3 | 8 |
| awbw-sim-greedy | 28 | 4 | 18 |
| Example Greedy | 10 | 10 | 30 |
| hinted | 3 | 11 | 36 |
| baseline | 4 | 9 | 37 |

Against each: Example Greedy 10-0-0, awbw-sim-greedy 8-2-0, hinted 10-0-0, baseline 10-0-0,
JakeMan 1-1-8. Fuel: at most 685M of the 2,000M limit per action (median 75M), on a 25×22 map.

Compared with the original Normal AI (standard production) on 120 positions from these maps, the
port picks the same action (unit, destination, action and target) on 97 and the same unit and
action kind on 111. Eight of the differences are builds: started anew on a position, the original
always has its six opening infantry still to build, while the port stops at six units.

## Build and test

    ./build.sh                  # every bot's module, reproducibly; prints each sha256
    cargo test --release        # whole games on libaw: every pick legal, same view gives the same pick

`core/testdata/skirmish.json` is libaw-arena's skirmish map. `PILOT_MAPS=<folder>` adds games on the
pilot maps (AWBW start states `m<id>.json`, not in this repo), and a golden of the Normal AI's picks
(`core/testdata/normal_picks.json`) shows the Normal bot is unchanged. The Counterpoint planner is
checked against upstream's JavaScript run in node: `core/testdata/counterpoint_*.json` hold node's
answers on the same positions. CI (`.github/workflows/test.yml`) also
plays each module against libaw-arena's example bots in the referee and verifies every game.
Releases: push a tag `vN`. CI runs the tests and builds every module twice, and releases them only if both
builds are the same bytes. The release has the modules, their sha256s and the license, and its notes link
the exact source and carry each module's `bots.json` entry. To try it without releasing, run the release
workflow by hand from the Actions tab: it leaves the same files as an artifact.

## License

LGPL-3.0-only, as upstream. [LICENSE](LICENSE) is the GNU Lesser General Public License version 3;
it builds on the GNU General Public License version 3, in [COPYING](COPYING).

The AI logic in `bots/` and `core/` is adapted from Commander Wars at commit
[`3205ace`](https://github.com/Robosturm/Commander_Wars/tree/3205ace6b8e20e4c30c73de89b5a3d6ecb640b2c),
copyright Robosturm and the Commander Wars contributors, with fixes by TheMasterCreed (fork branch
`feature/coordinated-ai-clean`). The Counterpoint production planner (`core/src/counterpoint/`) is
adapted from Commander Wars' Counterpoint production planner by TheMasterCreed. `core/data/normal.ini`
and `core/data/counterpoint.ini` are upstream's files, unchanged. The rest, the HQ and Lab defense included, is
copyright 2026 the commanderwars-rs contributors. Nothing from Commander Wars' art, sound, maps or
other non-code assets is used.
