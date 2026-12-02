# Acorn Trail roadmap

Where the roguelike is going and in what order. Each step is one pull
request that keeps `scripts/verify.sh` green and the whole run replayable
(`ENGINE.md`, "How this scales to the roguelike").

## Today (December 2026)

- Nine generated holes (par 3 3 4 3 4 4 5 4 5) with rising difficulty.
- Acorns are the run's health: start with 10, lose one per stroke over par,
  gain one under par, cap 13. Zero ends the run.
- After each hole, pick one of three rewards (club variant, relic or pouch
  item), then pick a connected hole on the trail map. Its nine seeded rows
  show upcoming pars, distances and modifiers.
- Before the trail map, `runsim --seeds 1..30 --skill casual --picks random`
  finished 93% of casual runs at about +7 over par.

## Pillars

1. **Gentle but real stakes.** Cozy tone, but acorns should feel scarce
   enough that rewards, routes and spending matter. Target for casual
   `random` picks: 75–85% completion; `relic`/`club` picks should beat
   `random` measurably.
2. **Acorns are health and money.** Spending acorns on a reward is a real
   choice against surviving the next hole.
3. **See the trail ahead.** Plan routes over several holes, not one at a time.
4. **Every choice goes through `RunInput`.** New nodes, purchases and
   unlocks are replay inputs; `runsim` gets a policy for each.

## Steps

1. **Trail map (done).** A single start leads to eight rows of two or
   three holes through non-crossing paths. The map shows the full trail and
   each next choice follows a path from the current hole. Replay v7 records
   the selected nodes; v9 is the map with the synergy relics.
2. **New relics with synergies (done).** Six relics reward under-par holes,
   trade wind resistance for shorter rollout, extend punches, stop flops,
   strengthen backspin on Soggy routes, or trade faster greens for extra carry.
   Replay v8 (route cards).
3. **Clubhouse node.** A map node with a small shop: buy items, relics or a
   club tune-up with acorns, or rest (+2 acorns). Needs the map.
4. **Signature final hole.** The last row is a single "Grove" hole with a
   twist (island green, split fairway, forced carry). Finishing it ends the
   trail with a flourish on the end screen.
5. **Stamp book (done).** Eight stamps reward trail feats such as a first
   eagle, a penalty-free finish and finishing with 13 acorns. The app saves
   the collection through file requests. Three stamps unlock relics in later
   runs, and replay v10 records the starting collection.
6. **Daily trail.** The host passes the date; the seed derives from it.
   Same trail for everyone that day.
7. **Balance pass.** Use `runsim` batches to hit the pillar 1 targets.

Physical courses (holes laid out on one map, walked between) are parked:
the trail map gives the sense of place without changing the renderer.
