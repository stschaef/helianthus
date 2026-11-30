# Tasks, agendas and clocking

The base `todo` kind (`@base/todo`) covers org-mode's task features:
scheduled and deadline dates, repeaters, habits, effort estimates,
dependencies, completion logs and clocking. Everything is data in the
entry's `helia.meta(..)` call, so it becomes facts, and agendas, calendars
and time reports are queries over them.

## Fields

```typst
#import "@base/todo": todo
#show: todo
#helia.meta(
  title: [Water the plants],
  status: "pending",           // pending | in-progress | done | cancelled
  scheduled: "2026-09-25",     // when to start: a date or "2026-09-25T09:00"
  deadline: "2026-09-27",      // when it is due; `due:` is an alias
  repeat: ".+3d",              // a repeater (below)
  habit: true,                 // show a consistency graph of the log
  effort: "30m",               // 1h30m, 90m, 2h, 1d, 1:30, or a number of minutes
  blocked-by: ("abc-0012",),   // todos that must be done or cancelled first
  priority: "high",            // low | medium | high
  log: ("2026-09-22T08:10",),  // completions of a repeating todo (written by helia)
  clock: (("2026-09-24T09:00+02:00", "2026-09-24T10:30+02:00"),),  // (written by helia clock)
)
```

Every field is optional and old entries keep working: `due:` means
`deadline:` (when both are present `deadline:` wins).

## Relations

The kind still projects `todo(entry, status, due)` (with the deadline in the
last column, or `""`). helia-build derives the rest from the metadata of every
todo (including kinds that extend `todo`):

| Relation | From |
|---|---|
| `scheduled(entry, date)` | `scheduled:` (a date, or a datetime) |
| `deadline(entry, date)` | `deadline:`, else `due:` |
| `repeat(entry, spec)` | `repeat:`, normalized (`"+1w"`); invalid repeaters emit nothing |
| `habit(entry)` | `habit: true` |
| `effort(entry, minutes)` | `effort:` |
| `blocks(blocker, entry)` | each ID in `blocked-by:` |
| `done-on(entry, date)` | each item of `log:` (its date) |
| `clock(entry, start, end, minutes)` | each `clock:` pair, on any entry (local datetimes; minutes use the offsets) |
| `clock-day(entry, day, minutes)` | the same minutes split at local midnight and summed per day |

`base/rules.dl` defines, with `today` the build date:

| Relation | Holds for |
|---|---|
| `open-todo(x)` | status neither `done` nor `cancelled` |
| `resolved(x)` | status `done` or `cancelled` |
| `blocked(x)` | an open todo with a blocker that is not resolved (an ID that is not a todo blocks too, so typos show) |
| `actionable(x)` | open, not blocked, and not scheduled after today |
| `overdue(x, deadline)` | open with a deadline before today |
| `due-today(x)` | open with a deadline today, or scheduled today or earlier (a past scheduled date carries over, as in org agendas) |
| `due-this-week(x)` | open with a deadline or a scheduled date in the next seven days, today included |

```
?X -: actionable ?X, due-this-week ?X, effort ?X ?M, ?M <= 30
```

## Repeaters

`repeat:` takes org-mode's repeaters: a count, a unit `h` (hours), `d`, `w`,
`m` (months) or `y`, and a prefix:

| Repeater | On completion the dates move |
|---|---|
| `+1w` | one interval from the old date, even if that is still in the past |
| `++1w` | from the old date by as many whole intervals as it takes to be after today (after now for dates with a time): "every Monday", not a backlog |
| `.+1w` | one interval from the completion day, keeping the time of day: "a week after I last did it" |

A habit may add org's maximum interval, `.+2d/4d`; it is kept in
`repeat(..)` and ignored when advancing.

Month arithmetic clamps to the end of the month: January 31 `+1m` is
February 28 (29 in a leap year) and February 29 `+1y` is February 28. `++`
counts whole intervals from the stored date, so January 31 `++1m` completed
on September 24 lands on September 30. The *primary* date is `scheduled:`
when present, else the deadline; a deadline moves by the same number of
intervals as the primary date (`+`, `++`), or by the same number of days
(`.+`), so the gap between the two is kept. A repeating todo with no date
gets `scheduled:` one interval after the completion day.

### Completing a repeating todo

Setting `status` to `done` on an open todo with a valid `repeat:` does not
close it. Instead, in one syntax-tree-preserving rewrite of the
`helia.meta` call (only the changed values are reprinted; comments and
layout stay):

1. `scheduled:` and the deadline field (`deadline:` or `due:`, whichever
   the entry uses) get the advanced dates;
2. `status:` goes back to `"pending"` (if the entry has a `status:` field;
   an `in-progress` todo becomes `pending` too);
3. the completion time (`YYYY-MM-DDTHH:MM`, local) is appended to `log:`,
   keeping the list's layout (one item per line, or inline).

This happens on every path that sets the status: `helia set ID status done`,
the daemon's `entry.set` (so `helia-set-status` in Emacs), `helia apply` / the
daemon's `edits.apply` (so the agenda widget's edit outbox).
`cancelled` ends the series (it is set as usual), and setting `done` on a
todo that is already done changes nothing. The log lives in the entry
rather than a sidecar so that history, diffs and facts stay in one place.

## Agendas

`@base/agenda` mounts a widget over the todos a query selects:

```typst
#import "@base/agenda": agenda
#agenda()                                  // every todo, Today first
#agenda(select: "todo ?X ?S ?D, tag ?X \"helia\"", view: "week", title: "helia")
```

Tabs: **Today** (overdue first, then todos due today or scheduled today or
earlier), **This week** (by day, the next seven days), **Overdue**,
**Blocked** (blockers among the rows are checked live; others use the
build-time `blocked` fact), **Habits** (a 21-day consistency graph of the
log with the current streak) and **Board** (pending / in progress / done
columns). Views are computed in the browser against the viewer's date.
Cards show scheduled and due dates, the repeater, effort and blockers.
Completing a repeating todo in the widget proposes `status: done` (queued
in the edit outbox or applied under `helia serve --allow-edit`), and the card
shows the advanced date immediately. Without JavaScript the slot lists
today's and overdue todos first. Todo pages show the same fields, the
blockers with their status, the clocked total and, for habits, the
consistency graph.

`calendar.ics` (`[calendar]` in `helia.toml`, or `helia calendar export`)
has one `VTODO` per todo with a date: `DTSTART` from `scheduled`, `DUE` from
the deadline (a date deadline with a timed start is due at 23:59; a start
not before the deadline is dropped), `RRULE` for repeaters (`FREQ` and
`INTERVAL`; `.+` and `++` have no exact iCalendar equivalent, so the
original is kept in `X-HELIA-REPEAT`), and habits as recurring VTODOs
(`CATEGORIES:habit`; daily when they have no repeater).

## Clocking

```sh
$ helia clock in abc-0012            # start (closing a clock running elsewhere)
$ helia clock status                 # clocked in: abc-0012 Write the paper since 2026-09-24T09:00+02:00 (0:25)
$ helia clock out                    # appends the interval to abc-0012's clock: list
$ helia clock out --at 17:30         # for a clock left running
$ helia clock cancel                 # discard the running clock
$ helia clock report --range week --by tag      # or --from 2026-09-01 --to 2026-09-30, --by entry|day, --json
```

The running clock is local state in `<root>/.helia/clock.json` (keep `.helia/`
out of version control) shared by the CLI, the daemon (`clock.in`,
`clock.out`, `clock.status`, `clock.cancel`, `clock.report`) and Emacs
(`helia-clock-in`, `helia-clock-out`, the mode-line indicator), so it survives
crashes and restarts. On clock-out the interval is appended to the entry's
`clock:` list, a syntax-tree edit like `helia set`; any entry can be clocked,
not only todos.

A running clock is **stale** when it has run longer than
`[time] clock-stale-hours` (default 12), starts in the future, belongs to an
entry that no longer exists, or the state file is unreadable. `helia clock
status` says why; `helia clock in` refuses to start another clock until it is
resolved with `helia clock out --at TIME` or `helia clock cancel`.

Reports count whole local days: intervals across midnight are split, and a
range (`today`, `yesterday`, `week` (Monday to Sunday), `last-week`, `month`,
`last-month`, `year`, `all`, or `--from`/`--to`) keeps the days inside it.
Grouped by tag, an entry counts in each of its tags (untagged entries under
`(untagged)`) but once in the total.

Clock tables in pages:

```typst
#import "@base/clock": clock-table
#clock-table()                                        // this week, by entry
#clock-table(range: "month", group-by: "tag")
#clock-table(range: (from: "2026-09-01", to: "2026-09-30"), group-by: "day")
#clock-table(range: "all", select: "tag ?X \"helia\"")
```

They sum `clock-day` rows in the layout (Datalog `sum` adds distinct values
only) and agree with `helia clock report`.

### Time zones

Timestamps are local wall-clock times with an explicit UTC offset,
`2026-09-24T09:00+02:00`, so intervals are exact across DST changes and
travel. New timestamps take the offset of `[time] zone` in `helia.toml`:

```toml
[time]
zone = "local"            # default: the system zone (DST-aware); or "UTC", or a fixed "+02:00"
clock-stale-hours = 12
```

A stored timestamp without an offset is read in that zone. Facts
(`clock`, `clock-day`) and reports use the wall-clock time as written.
`HELIA_NOW` (`YYYY-MM-DDTHH:MM[:SS][±HH:MM]`) pins the current time for tests
and `HELIA_TODAY` the build date (and, without `HELIA_NOW`, midnight of it), so
completions, clocks and reports are deterministic.
