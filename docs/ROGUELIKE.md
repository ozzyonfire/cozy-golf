# Acorn Trail roadmap

Where the roguelike is going and in what order. Each step is one pull
request that keeps `scripts/verify.sh` green and the whole run replayable
(`ENGINE.md`, "How this scales to the roguelike").

## Today (December 2026)

- Nine generated holes (par 3 3 4 3 4 4 5 4 5) with rising difficulty and a
  signature Grove finale.
- Acorns are health and money. Start with 10, lose one per stroke over par,
  gain one under par, and carry up to 13. Zero ends the run. One or two
  clubhouses sell upgrades and offer a rest between holes. Meadows offer
  a seeded encounter with a choice.
- Start by choosing a caddie, each with a perk and a quirk.
- After each hole, pick one of three rewards (club variant, relic or pouch
  item), then follow a connection on the trail map. Hole rows show upcoming
  pars, distances and modifiers.
- Before the trail map, `runsim --seeds 1..30 --skill casual --picks random`
  finished 93% of casual runs at about +7 over par.

## Pillars

1. **Gentle but real stakes.** Cozy tone, but acorns should feel scarce
   enough that rewards, routes and spending matter. Target for casual
   `random` picks: 75–85% completion. The `relic`, `club`, and `item`
   policies should each beat `random` measurably.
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
3. **Clubhouse node (done).** One or two stops between holes sell a relic,
   club variant and pouch item. Rest once per stop for two acorns up to the
   cap. Replay v11 records the stop and actions.
4. **Signature final hole (done).** Every path converges on a par-five Grove
   with a seeded split fairway, creek carry, or amphitheatre green. The map
   marks the Grove, the intro describes the twist, and the end screen
   celebrates the finish. Replay v13 adds the Grove.
5. **Stamp book (done).** Eight stamps reward trail feats such as a first
   eagle, a penalty-free finish and finishing with 13 acorns. The app saves
   the collection through file requests. Three stamps unlock relics in later
   runs, and replay v10 records the starting collection; v12 combines it with clubhouses.
6. **Daily trail (done).** Everyone shares the UTC date's seed and starting
   upgrade pool. Players still earn stamps and keep a personal best for
   each date. Daily runs replay with the usual seed and starting pool.
7. **Balance pass (done).** On casual seeds 1–100, completion went from 76%
   to 80% for `first`, 81% to 84% for `random`, 96% to 96% for `relic`,
   90% to 94% for `club`, and 95% to 94% for `item`. Across all five
   policies, one of 500 runs ended in the opening three holes, down from
   three. The policies keep an early shopping reserve, and replay v14
   gives Raincap a backspin bonus on dry turf.

## Phase 2

Phase 1 built the skeleton: map, shop, finale, meta progress, daily seed,
balance. Phase 2 adds variety between runs and inside a run.

8. **Caddies (done).** Pick Heron, Badger or Rabbit at the start of a run.
   Each has a perk and a quirk. The Birdie stamp unlocks Rabbit, and Daily
   Trail offers all three. Replay v15 records the pick as a `RunInput`.
9. **Meadow events (done).** One or two seeded stops bring five possible
   encounters. Choices trade a pouch item, restore acorns, change the
   next hole row, or continue along the trail. Replay v16 records each
   choice, and runsim reports picks for every policy.
10. **Hole goals (done).** Seeded tee targets, tee carry marks, clean par
    and putting goals appear on routes and hole cards after the opening
    hole. Earn an acorn or a discount at the next clubhouse. Replay v17
    derives goals from the seed and existing inputs. Replay v18 counts
    putts started on the green and lowers the goal to one putt.
11. **Trail rungs (done).** Finishing a rung unlocks the next one. Five
    cumulative twists adjust starting acorns, clubhouse prices, route
    modifiers and bonuses, clubhouse rests, and the acorn cap. The stamp book
    shows the highest rung finished. Replay v18 records the rung, and
    Daily Trail stays on rung 0.
12. **Juice (done).** A skippable map-to-hole transition, animated acorn
    gains and losses with sound cues, a toast for newly earned stamps, and
    drifting petals at the Grove finish. Replay v17 stays in place.

Physical courses (holes laid out on one map, walked between) are parked:
the trail map gives the sense of place without changing the renderer.
