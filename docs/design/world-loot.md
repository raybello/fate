# World loot

FATE-128. What the open world gives a player who drives out to explore it:
the loot caches beside the Hollow's areas and the points of interest
([World enemy areas](world-areas.md#world-loot-caches)), the containers on
its props (car trunks on roadside wrecks, lockers in shacks, ruins and burnt
gas stations, luggage round a crashed airliner or a derailed train), and
the Hollow's own drops.

Every one of them is a store loot table, rolled **on the server** like any
other ([Loot tables and tiers](loot.md)): a client only says which cache it
opened or which drone it killed. The table depends on the source's tier,
which grows with its distance from the settlement (T1 out to 800 m, T2 to
1,600 m, T3 to 2,400 m, T4 beyond), so the farther a player goes, the more
materials and parts and the more Uncommon parts they find. These are solo
sources, so a roll above Uncommon becomes Uncommon (07a §6).

## The table

Generated from the data by `fate-tools docs-gen`: one row for each source
and tier, with expected values for one open (one charge scavenged, or one
kill).

--8<-- "reference/generated/world-loot.md"

## Reading it

- **Caches** (salvage crates, abandoned vans, supply drops) give the most
  for one stop and are placed beside the Hollow's areas, so a player fights
  for them. A supply drop (T3 and out) gives a part or more on average.
- **Containers on props** are the small, frequent finds of a drive: one
  roll an open, mostly materials, with a part in about one open of three to
  five. None gives more parts an open than a crate of its tier. A trunk or
  a locker is there from T1; luggage starts at T2, and a crash site's bags
  (two by the cabin, one by about half of its luggage piles) sit beside a
  nest.
- **A Hollow kill** drops less than an open, but a nest holds many drones.
  [World enemy areas](world-areas.md#drops) has the per-hour view.
- Every cache and container refills 24 hours of the store's time after it
  is emptied (a player world only; an activity map starts full every run).

All the numbers are in `data/loot/cache_*.ron`, `data/loot/hollow_drone_t*.ron`,
`data/caches/*.ron` (charges) and `data/rarity.ron` (the generic weights).
