# Loot sandbox

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01b · Architecture and design plan (part 2: backend, loot, story)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Every item has an archetype with fixed base stats, plus random perk rolls that push those stats up or down. Two engines of the same archetype always share base stats; what makes one a keeper is its roll. All names below are working names.

## Rarity tiers

| Tier | Random perk columns | Options per column | Tuning levels | Typical source |
| --- | --- | --- | --- | --- |
| Common | 0 (one fixed perk) | 1 | 0 | Scavenging anywhere, starter kit |
| Uncommon | 1 | 1 | 2 | Solo PVE, delivery jobs |
| Rare | 2 | 1 | 5 | Open-world missions, early group activities |
| Legendary | 4 | 1, or 2 from top activities | 10 | Group activities, PVP, story, crafting |
| Exotic | 2 plus a unique fixed perk | 1 | 10 | Story finales, bosses, rare world events |

Rules: one exotic part and one exotic weapon per vehicle. Tuning (spending materials to raise one stat a little) replaces a power-level grind, so a well-rolled Rare stays useful and progress comes from options, not inflated numbers.

## Vehicle stats and what they really change
Stats show on a 0 to 100 scale, but each is calculated from the physical parts, so the number and the feel always agree.

| Stat | Comes from |
| --- | --- |
| Top speed | Engine power, gear ratios, drag |
| Acceleration | Power-to-weight ratio, torque curve |
| Handling | Steering rate, centre-of-gravity height, roll stiffness |
| Grip | Tire friction curves on asphalt |
| Traction | Tire tread against dirt, mud, sand and snow; differential locking |
| Durability | Health of frame and armour parts, joint break limits |
| Payload | Spring rates, frame rating, bed size, towing limit |
| Efficiency | Energy used per kilometre |
| Resonance | Core chip energy that feeds alien abilities |

## Vehicle parts

| Part | Archetypes | Rolls affect | Main materials |
| --- | --- | --- | --- |
| Frame | Unibody, ladder, tube cage, heavy chassis | Mass, durability, mount points | Steel, aluminium, carbon fibre |
| Engine | Inline-4, V8, diesel, electric motor, turbine, resonance core (exotic) | Power, torque curve, heat | Steel, copper, microchips |
| Transmission | Manual 5-speed, sequential 6, heavy 10-speed, single-speed electric | Shift time, ratios | Steel, microchips |
| Differential | Open, limited-slip, locking, active (chip-controlled) | Traction, handling | Steel, microchips |
| Suspension | Street, rally, long-travel, heavy haul, air | Travel, stiffness, damping, payload | Steel, aluminium, rubber |
| Tires | Street, all-terrain, mud, sand paddle, studded, solid industrial | Grip curves per surface, puncture resistance | Rubber, polymer, steel wire |
| Brakes | Drum, disc, ceramic, regenerative | Stopping force, fade, energy recovery | Steel, ceramics |
| Armour panels | Sheet steel, composite, reactive, salvaged plating | Health, mass | Steel, carbon fibre |
| Power cell | Lead-acid, lithium pack, solid-state | Ability energy, electric range | Lithium, copper |
| Core chip (4 slots) | Cortex, Sensor, Conduit, Heart | Alien stats (see abilities) | Silicon wafers, microchips, resonant crystal |
| Cooling | Radiator, oil cooler, liquid loop | Heat limits for engine and weapons | Aluminium, copper |
| Utility | Bed rack, winch, tow hitch, plow, bucket | Payload, special actions | Steel |
| Weapon mount | Hood, bed, roof, rear | Mount size (light, medium, heavy), turn speed | Steel, aluminium |

## Example: tire archetypes (static base stats)

| Archetype | Asphalt grip | Off-road traction | Durability | Mass (kg each) |
| --- | --- | --- | --- | --- |
| Street | 85 | 30 | 50 | 18 |
| All-terrain | 65 | 65 | 60 | 22 |
| Mud | 45 | 85 | 65 | 26 |
| Sand paddle | 25 | 90 on sand, 40 elsewhere | 45 | 20 |
| Solid industrial | 50 | 55 | 95 | 40 |

Tire perk pool: compound column (Soft Compound +8 grip, −10 durability; Hard Compound −5 grip, +15 durability; Silica Blend +10 wet grip; Self-Sealing repairs punctures over 10 s), tread column (Siped, Deep Lug, Directional), and traits such as Drift Charger (sliding charges ability energy), Scrapper's Tread (+10% material from voxels you drive over while mining) and Cold Weld (repairs slowly while parked).

## Example rolls

| Item | Archetype base | Roll | Result |
| --- | --- | --- | --- |
| Legendary V8 "Ironlung" | 380 kW, heat 60 | Supercharger (+12% low-rpm torque, +10 heat), Straight Pipe (+5% power, louder, draws enemies), Haul Hardened (no acceleration loss with a full bed), Last Breath (keeps running 5 s at zero health) | 399 kW, heat 70; the pick for heavy hauling |
| Same V8, second drop | 380 kW, heat 60 | Cold Air (−8 heat), Muffled (quiet), Redline Rush (+15% power above 6,000 rpm), Overdrive Window | 380 kW, heat 52; a racing engine from the same archetype |
| Rare all-terrain tires | Grip 65, traction 65 | Soft Compound, Deep Lug (+10 traction, −5 grip) | Grip 68, traction 75, durability 50 |

## Crafting materials

| Tier | Materials | Where they come from |
| --- | --- | --- |
| Common | Scrap steel, rubber, polymer, copper wire, glass | Wrecks, ruins, dismantling commons |
| Uncommon | Aluminium, copper ingot, silica sand, lithium | Mining veins, refining at the settlement |
| Rare | Silicon wafers, rare-earth magnets, carbon fibre, salvaged microchips | Chip fabs and factories, group mining |
| Legendary | Fabricated processors, superalloy, graphene | Settlement fabricator from rare inputs, top activities |
| Exotic | Resonant crystal, corrupted cores | Bosses and story finales |

Refining chains give construction vehicles and haulers their jobs. Silica sand is mined, smelted into silicon, made into wafers, then combined with copper into microchips, which go into engines, differentials and core chips. Bauxite becomes aluminium ingots, then frame tubes and cooling parts.

Crafting uses patterns. Dismantling enough copies of an item, or finishing certain objectives, unlocks its pattern; crafting then lets you choose perks from those you have unlocked. Random drops can still roll combinations crafting cannot (two options in a column), which keeps drops exciting.

## Vehicle classes

| Class | Weapon mounts | Speed | Accel | Handling | Durability | Payload | Role |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Sports car | 1 light (hood) | 90 | 85 | 85 | 30 | 10 | Races, scouting |
| Muscle car | 1 medium (hood) | 80 | 90 | 55 | 50 | 20 | Brawling, PVP |
| Off-road buggy | 1 light (cage) | 70 | 80 | 80 | 35 | 15 | Rough terrain, scouting |
| 4x4 pickup | 1 heavy (bed), 1 light (hood) | 65 | 60 | 60 | 65 | 60 | All-rounder, gunship |
| Delivery van | 1 medium (roof) | 55 | 50 | 50 | 55 | 75 | Deliveries, mobile repair |
| Box truck | 1 heavy (roof) | 45 | 40 | 35 | 75 | 85 | Bulk hauling, convoy guard |
| Bus | 2 medium (roof) | 40 | 30 | 30 | 85 | 70 | Carries allied drones, convoy anchor |
| Semi with trailer | 1 heavy (cab roof) | 50 | 30 | 25 | 90 | 100 | Long-haul freight |
| Bulldozer | None | 10 | 20 | 30 | 95 | 0 | Grading roads, pushing soil and wrecks |
| Excavator | None | 5 | 15 | 20 | 85 | 0 | Digging ore, trenches, foundations |
| Mobile crane | None | 25 | 15 | 20 | 80 | 0 | Lifting modules, recovering wrecks |
| Dump truck | None | 35 | 25 | 25 | 85 | 95 | Moving ore and fill |
| Wheel loader | None | 25 | 30 | 35 | 80 | 50 | Loading trucks, clearing debris |

Construction vehicles carry no weapons, so they get defence from the alien abilities and from escorts. In group activities that makes armed and construction players depend on each other.

## Mounted weapons
Each weapon type has archetypes that set fixed base stats, mostly by fire rate, the way frames work in Destiny. Perks then shift them.

| Type | Mount | Archetypes (base stats) |
| --- | --- | --- |
| Machine gun | Light | Rapid: 900 rpm, 12 damage · Balanced: 600 rpm, 18 · Heavy: 360 rpm, 30 |
| Autocannon | Medium | Burst: 3-round, 45 each · Single: 140 per shell, 120 rpm |
| Scatter gun | Light | Pump: 8 pellets of 14 · Drum: faster, 6 pellets |
| Rocket pod | Heavy | Swarm: 8 small tracking rockets · Breaker: 1 heavy rocket, splash |
| Rail launcher | Heavy | Charged shot, 1.2 s charge, pierces vehicles in a line |
| Arc projector | Medium | Short-range beam of alien energy, builds heat |
| Harpoon winch | Medium | Tethers enemies or objects; also used to drag salvage |
| Mortar | Heavy (bed) | Arcing shells for sieges and clearing nests |
| Mine layer | Rear | Proximity mines dropped behind you |

Weapon perk columns: Barrel, Feed (ammunition), Trait 1, Trait 2, and an Origin trait tied to the activity it dropped from.

Example roll, Legendary heavy machine gun "Rustjaw" (Heavy archetype, 360 rpm, 30 damage):

- Barrel: Fluted Bore, +10 stability, −5 range.
- Feed: Overpressure Rounds, −20% fire rate, +30% damage. This is the slower but harder-hitting gun, created by the roll rather than the archetype: 288 rpm at 39 damage.
- Trait 1: Momentum Gunner, +15% damage while your vehicle is above 80 km/h.
- Trait 2: Scrap Feeder, kills refill 20% of the magazine.
- Origin: Convoy-Born, +10% damage resistance while within 30 m of an ally's vehicle.

## Alien lineages and abilities
The player is the alien, not the car, so abilities follow you from vehicle to vehicle. Three lineages work like classes:

| Lineage | Element | Super | Pulse (throwable) | Surge (movement) |
| --- | --- | --- | --- | --- |
| Conduit | Lightning | Storm Host: arcs chain between nearby enemies for 10 s | EMP burst that stalls enemy engines | Magnetic dash sideways |
| Forge | Heat | Crucible: repairs allies nearby and shields them from fire | Thermite trail behind the vehicle | Afterburner boost |
| Drift | Gravity | Gravwell: pulls enemies and loose debris to one point | Shockwave that flips light vehicles | Low-gravity jump |

Every lineage also has Possession: take over a nearby machine for a short time, such as a turret, a drone, a pump station or an abandoned vehicle. This is the story's core idea turned into a mechanic, and it is how the player starts derelict human equipment while rebuilding.

Each lineage has Traits (2 slots, which change how abilities behave) and Echoes (small stat-changing fragments, slots set by the chosen Traits).

Alien stats come from the four core chip slots, which work like armour in Destiny: each chip rolls points across the six stats, with Legendary chips totalling roughly 60 to 68 points and Exotic chips adding a unique perk.

| Alien stat | Effect |
| --- | --- |
| Resonance | Super charge rate |
| Pulse | Pulse cooldown |
| Surge | Surge cooldown |
| Integrity | Damage resistance for the vehicle you inhabit |
| Sync | Handling and aim assist bonus |
| Overclock | Weapon heat and reload speed |
