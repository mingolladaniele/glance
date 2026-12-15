# Week view architecture

Phase 1 (foundation) adds the Day/Week switch, the C1 week grid, a runtime mock
calendar source and an in-memory event store. Phase 2a (drag & resize) and
phase 2b (edit window, context menu, keyboard) work in separate modules so they
can proceed in parallel.

## Modules

- `src/events.rs`: `EventStore` + `CalEvent`, the pure data model shared by Day
  and Week views. API: `create`, `get`, `on`, `all`, `update_event`,
  `move_event`, `resize_event`, `duplicate_event`, `delete_event`; scopes
  `Scope::This` / `Scope::Series`. `CalEvent::to_data` / `from_data` adapt to the
  existing `data::Event` used by the Day list and `form::Form`. No network, no
  Google calls.
- `src/mock.rs`: `GLANCE_MOCK=1` (or `--mock`) demo source. Fixed clock (Tuesday
  15 Dec 2026, 11:15), sample week from the prototype plus a worst-case week
  (Thursday 24 Dec: 8 timed events, long titles, overlaps), calendars and
  `EventStore` factory. `sync::Handle::mock()` is used instead of the Google
  worker, so the real Google path is never touched in mock mode.
- `src/ui.rs`: owns `Panel` (mode, mock flag, event store, week scroll/geometry,
  week hit boxes). Header (`Day`/`Week` tabs, prev/next, Today) is shared;
  `Panel::build` dispatches to the Day list, mail view or `week::build_week`.
  `Panel::width()` returns 360 (Day) or 840 (Week); `max_h` stays 640.
- `src/week.rs` (module `ui::week`): all week rendering and geometry. Exposes
  `WeekGeom` (`day_at`, `col_of_day`, `minutes_at`, `screen_y`,
  `content_y`), `WeekBox` (per-event rect, id, day, all_day, start, end,
  readonly), `lanes` for overlap columns, `short_day_title` / `week_title`, and
  constants (`WEEK_W`, `CONTENT_H`, `DEFAULT_SCROLL`, `BAND_H`, `HOUR_H`).
  Drawing helpers stay private to `Panel`; phase 2 modules must not draw here.
- `src/week_drag.rs` (phase 2a): pointer gesture state. Main forwards
  `WM_LBUTTONDOWN` / `WM_MOUSEMOVE` / `WM_LBUTTONUP` to `Drag` in week mode.
  Reads `week_boxes` + `week_geom`, commits with `EventStore::move_event` /
  `resize_event`. Handles are not yet rendered; phase 2a adds hover handles and
  drag preview primitives.
- `src/week_actions.rs` (phase 2b): click / double-click / keyboard for the
  week grid (context menu, duplicate, delete, create in empty slot, opening the
  edit window). Reads `week_boxes` + `week_geom`, mutates `EventStore`, and asks
  main to open the existing `form::Form`. Main forwards week events here before
  default navigation.
- `src/main.rs`: wires the two phase 2 hooks, Day/Week switching, week
  navigation (±7 days), wheel scrolling, mock-mode bootstrap and the existing
  event form to `EventStore` when `Panel::mock` is set.

## Store contract for phase 2

All mutations go through `EventStore` so mock and real modes share one code
path:

- `create(NewEvent) -> id`
- `update_event(id, EventPatch, Scope)` (title, day, time, all-day, color,
  calendar, notes)
- `move_event(id, day, start, Scope)` — preserves duration; series scope shifts
  every occurrence by the same day delta and time
- `resize_event(id, start, end, Scope)` — timed events only
- `duplicate_event(id) -> id` — copy at the same slot, `" (copy)"` suffix,
  detached from series; copies of read-only events land on Personal
- `delete_event(id, Scope)` — series scope removes all occurrences
- Errors: `NotFound`, `ReadOnly`, `InvalidRange`

`Scope::This` changes one occurrence (the series id stays, so a later
`Scope::Series` edit still affects it, like Google exceptions). Phase 2 should
map "This event" / "All events" from the prototype to these scopes.

## Geometry and coordinates

Panel coordinates: header 0..42, all-day band 42..42+band_h (64 by default, up
to +3 rows of 23px), viewport from `vp_top` to panel height. `WeekGeom` stores
the current week start (Monday), column width (778/7), `vp_top`, `vp_h` and the
scroll offset; `minutes_at(y)` / `screen_y(min)` convert between pointer y and
minutes (8:00 starts at content y 8, 43 px per hour, 1048 px content, max scroll
514 at 640 height). `week_scroll` defaults to 344. Day view keeps its 360×640
layout and scroll.
