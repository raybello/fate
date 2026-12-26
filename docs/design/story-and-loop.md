# Story, settlements and the game loop

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01b · Architecture and design plan (part 2: backend, loot, story)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

The player's goal is to rebuild alien civilization on an empty Earth: restore water, power, fabrication and roads, then send a signal that calls the rest of the species. Each story mission restores one utility, and each utility unlocks a new tier of crafting, so the story and the loot progression are the same ladder.

## Premise
Humans are gone and their machines are rusting where they stopped. A species that can only live inside technology arrives as falling sparks of light. Each alien (working name: a Rider) inhabits one machine at a time and can jump between machines. The threat is the Hollow: aliens who stayed too long in failing machines, went feral, and now corrupt drones and vehicles. Why humanity vanished stays a mystery the missions hint at.

## The game loop
*[Diagram not included: the game loop diagram did not come through.]*

Materials from every run either become parts for your vehicle or go into settlement projects, and each finished project lets the crafting loop make a higher rarity.

## The five story missions
Each mission opens with a cutscene rendered in the game engine.

| # | Mission | Cutscene | What you do | Unlocks |
| --- | --- | --- | --- | --- |
| 1 | First Host | A spark falls into a dead town and wakes inside a rusted pickup | Learn to drive, scavenge a first set of tires, reach the settlement site | Settlement camp, workbench (Common crafting), Possession |
| 2 | Running Water | The settlement's crystal seed is overheating and needs water | Dig a channel with an excavator, haul pipe in the pickup bed, possess the old pumps while Hollow drones attack | Water utility, smelter, light weapon mounts |
| 3 | The Grid | A dark valley and a silent hydro dam | Clear the dam, lift a transformer into place with a crane, hold the substation against a Hollow siege | Power grid (charging points, faster Resonance in powered zones), fabricator (Rare crafting), heavy mounts |
| 4 | Silicon Hearts | A flooded chip factory still glowing underwater | Recover wafers from the fab, escape in a convoy of bus and box truck | Chip foundry (microchips, core chips, Legendary crafting), repair bay |
| 5 | Homecall | The tower on the mountain that could reach home | Grade the road with a bulldozer, crane the antenna modules up, beat a Hollow-possessed giant mining excavator | Comms (travel between settlements, group matchmaking), an Exotic engine pattern, endgame activities |

The final cutscene shows new sparks falling: more aliens arrive, and the settlement keeps growing in the endgame.

## Settlement projects
Settlements belong to a world. A project needs materials and a construction job done in the world, and finishing it changes play.

| Project | Built with | Effect |
| --- | --- | --- |
| Water works | Excavator, pickup | Cooling for higher-tier engines, plant growth for rubber |
| Power grid | Crane, box truck | Charging points, ability energy in powered zones |
| Roads | Bulldozer, dump truck | Faster travel; trucks can reach new regions |
| Smelter, fabricator, foundry | Crane, dump truck | Uncommon, Rare, then Legendary crafting |
| Repair bay | Van, crane | Cheaper and faster repairs |
| Shelters | Crane, bus | Room for arriving aliens, who offer contracts, lineage Traits and cosmetics |
| Defences | Crane | Turrets you can possess when the Hollow raids |
| Comms tower | All of the above | Travel between settlements and group play |

Larger Great Projects, such as a dam, a bridge or a launch site, are built only in group activities by 10 to 30 players at once.

## Open-world missions
Delivery runs with fragile cargo in the bed, scavenging wrecks, mining veins, crane recovery of wrecks, road-building contracts, convoy escort, clearing Hollow nests, races, and rescues: finding dormant aliens trapped in machines, which works as the collectible hunt.

## Group activities (10 to 30 players)

| Activity | Goal | Roles | Type |
| --- | --- | --- | --- |
| Quarry Rush | Mine and refine a quota of ore before the timer | Excavators dig, dump trucks haul, gun trucks hold off the Hollow | PVE |
| Convoy | Move a crystal across the map | Bus and semi carry, armed cars escort, a loader clears blockages | PVE |
| Great Project | Build a dam or bridge in stages | Every construction class, plus defenders | PVE |
| Grand Race | Point-to-point race over open terrain | Any car | PVP |
| Scrapyard Brawl | 6 vs 6 vehicle combat in a junkyard arena | Armed classes | PVP |
| Salvage War | Two teams race to extract salvage while fighting | Haulers and gunships | PVP and PVE |

Rewards are scored by contribution in each role, so the bulldozer driver earns as much as the top gunner. Drops include Rare and Legendary parts with an Origin trait from that activity, Echoes, crafting patterns and cosmetics.
