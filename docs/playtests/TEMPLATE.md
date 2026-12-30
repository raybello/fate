# Playtest notes: template

Copy this page to `docs/playtests/<YYYY-MM-DD>-<activity>.md`, one per activity and session, and replace everything in *italics*. The numbers come from `balance.md` and `reports/` in the [session folder](phase3-guide.md#finish).

---

# *Activity*, *date*

**In one sentence:** *did it work, was it fun, and what must change first?*

| | |
| --- | --- |
| Build | *commit* |
| Host | *machine, cores, network (local or VPN)* |
| People | *N, of which N in the browser* |
| Matches | *N played, N completed with 12 or more people* |
| Session folder | *where it is kept* |

## Gate row 7

| Check | Result |
| --- | --- |
| A match with 12 or more people ran to its end | *yes / no, match N* |
| Everyone saw results, and drops arrived | *yes / no* |
| No crash of the server | *yes / no* |

## Matches

*Paste "Matches" from `balance.md`, and add the result.*

| Match | People | Length | Result | Tick p99 (budget 12 ms) | Ticks over 16.67 ms | Report |
| --- | --- | --- | --- | --- | --- | --- |
| *1* | *12* | *10:40* | *31 : 28* | *ms* | *0* | *delivered* |

## Balance

Every way to play should pay about the same: each mean within **15%** of the others. Compare people who did their job for the whole match; leave out anyone who left or stood still, and say so.

### Quarry Rush: contribution per role

*Paste "Contribution per role" from `balance.md`.*

| Role | Players | Mean | Lowest | Highest | Against the match mean | Worth it (1 to 5) | Within 15%? |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Digger | | | | | | | |
| Hauler | | | | | | | |
| Guard | | | | | | | |

By design a role with fewer players pays each of them more, up to the cap of 1,000. With four in each role, all three should earn the same. If the split was uneven, write it here: *digger N, hauler N, guard N*.

### Scrapyard Brawl: contribution per style

Brawl has no roles. The style is what each player wrote in the form; put it next to their name in `balance.md`, then take the means.

| Style | Players | Mean contribution | Kills | Assists | Damage | Holds | Worth it (1 to 5) | Expected |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Striker | | | | | | | | 925: 6 kills, 1 assist, 30,000 damage |
| Breaker | | | | | | | | 904: 3 kills, 5 assists, 47,910 damage |
| Holder | | | | | | | | 900: 1 kill, 2 assists, 25,000 damage, 10 holds |

The expected numbers are from bots and guesses, and nobody has played it. Check these first:

- **Holds.** *Ten a match was a guess. A team that held the zone all match would earn 2,000 each, twice the cap. How many were there?*
- **Assists.** *Bots make two at most. Did breakers reach five?*
- **The cap.** *How many players reached 1,000? If it is more than a third, contribution stops telling players apart.*

### Change

| Number | File | Now | Try | Why |
| --- | --- | --- | --- | --- |
| *`per_hold`* | *`data/activities/scrapyard_brawl.ron`* | *50* | | |

## Problems

| # | Kind | What happened | Who, and when | Match and tick | Seen by | Item |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | *crash / desync / frame drops / other* | | | | *N of 12* | *FATE-N* |

For a desync, find the time in `logs/match-N.log`, and check the match's replay before blaming the network.

## Fun

| | 1 | 2 | 3 | 4 | 5 | Mean |
| --- | --- | --- | --- | --- | --- | --- |
| Fun | | | | | | |
| My role was worth it | | | | | | |

- **Best moments:** *in the testers' own words*
- **Worst moments:** *in the testers' own words*

## Next

- *What changes before the next session, with its item*
