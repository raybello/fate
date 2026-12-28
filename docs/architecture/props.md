# Physics props

FATE-109, third PR: the pack's props become physics bodies. The bus chassis
rolls on free wheels, the locomotive rests on its bogies, the wreck shell's
and the derailed bogies' chunks lie loose and break into salvage, and the box
body rides on the cab truck. They are all in `test.props`.

![Every prop in test.props: the bus chassis, the locomotive, the cab truck carrying the box body, and the wreck and bogie chunks](../assets/img/fate-109/props.png)

## Props that hold together

The bus chassis, the locomotive and the box body are vehicles of class
`Prop` (`data/vehicles/`), assembled like any vehicle but with no
controller and no drivetrain:

- **Bus chassis**: the stripped bus frame (5 t) on the city bus's four
  tyres, each on a free revolute joint, so a push rolls it; rolling drag
  slows it (the bus's).
- **Locomotive**: a 70 t body on two 12 t bogies, each on a ±0.1 rad pitch
  hinge at `ANCHOR_bogie_*`. It has no wheels, so the assembly allows a
  `Prop` with none.
- **Box body**: a 1.5 t demountable body. On its own it is a wheelless prop;
  on the cab truck (below) it is towed.

## Loose chunks

The wreck shell and the derailed bogies are loose chunks: a prop file
(`data/props/<id>.ron`, `props::PropDef`) lists each chunk's glb node,
hulls, mass, break impulse and the part kind its salvage follows.
`props::spawn_prop` makes each chunk its own dynamic body. Every chunk is a
salvage node on the prop's loot table (`loot.wreck`), so the player can
scavenge it; the node follows its body each tick, so a chunk a vehicle
pushes away is scavenged where it lies. A contact harder than its break impulse in one substep breaks
it: the body goes and salvage pickups drop where it was, worth the damage
rules' salvage share of its material bill (FATE-31):

$$
m_\text{material} = \text{bill}(\text{kind}) \cdot m_\text{chunk} \cdot f_\text{salvage}
$$

*Worked example:* the wreck's largest chunk is 300 kg of `Panel`, whose bill
is 850 g of scrap steel, 100 g of glass and 50 g of polymer per kilogram.
With the salvage share 0.3 it leaves $850 \times 300 \times 0.3 = 76.5$ kg of
steel, 9 kg of glass and 4.5 kg of polymer: three pickups. In
`crates/game/tests/props.rs` a 1.5 t block at 50 km/h breaks it and a
neighbour, six pickups in all.

**In store mode** (FATE-136) a broken chunk leaves one pickup, the store's
claim, in place of the material pickups. It names the world, the prop's
placement (the chunk it spawned in and its spawn index there), the chunk's
index and its catalog object, `"prop.wreck_shell/chunk_0"`. The store
prices it from its catalog, with the same bill and share, and claims it once
per placement and world. A chunk of at least 1,600 kg (a bogie's 8 t
casting) is a set piece, claimed once per world. See
[the persistence interface](meta.md#world-objects-debris-fate-136).

--8<-- "reference/generated/props.md"

## The box body on the cab truck

The cab truck's frame carries the box body at its `ANCHOR_mount_body` node
on a **fixed** coupling (`HitchDef::kind: Fixed`), the box body's kingpin
being its `ANCHOR_mount`. A hitch anchor may now be a model node on the
frame as well as a part's anchor. The coupling breaks when its impulse
summed over 0.025 s passes 950 N·s ([couplings](towing.md)): in a stop it
peaks at 300 N·s, and in a 70 km/h wall crash at 2,917 N·s, so the body stays
on in driving and is thrown off in a crash (`box_rig.rs`). The cab
truck's weapon mount moved from `ANCHOR_mount_body` to its roof
(`ROOF H`), where the body does not cover it.

## Tests

`crates/game/tests/props.rs` (release-only): every prop settles with joint
error under 2 cm; a chunk pushed 11 m is scavenged where it lies; the bus
chassis, pushed at about 0.15 g for 2 s, turns its
wheels at 5 rad/s and keeps most of its speed coasting; a 1.5 t block at
50 km/h breaks the heaviest wreck chunk into salvage, and in store mode
into one debris claim with the chunk's placement and object; every chunk
can be scavenged. `box_rig.rs` runs the box body's stop and crash.

??? warning "Differences from Plane (FATE-109, third PR)"
    - **The box body is carried, not towed on wheels**: it has none, so it
      rides on the cab truck's frame with the same breakable coupling (fixed,
      not swivelling).
    - **Chunks break whole**: a chunk does not split further; it breaks into
      salvage pickups. The loco bogies' chunks are 8 t and break only above
      30,000 N·s.
    - **Chunk art is untextured** in the clients: they draw the glb mesh in
      a flat colour (vehicle parts keep their textures).
