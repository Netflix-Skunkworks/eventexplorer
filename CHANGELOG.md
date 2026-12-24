# Changelog

All notable changes to EventExplorer are documented here. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Decode ELLA's `fanout` provider, which corp/ella #699 renamed from
  `fanout_node`, exactly as `fanout_node`. Together with the `ella`
  provider it feeds the same ELLA views as older captures.

## [1.6.6] - 2026-12-24

### Added

- Read elog version 4 files: the 24-byte header, providers and decode
  blobs from in-band announcements, and counters (event count and drop
  counters) from the final `COUNTERS` event, located through the `ELGE`
  tail. A file without a tail still loads; its counters come from the
  last `COUNTERS` event, if any. Versions 1-3 still load.

- Decode the ELLA origin's `ella` provider. ella-server now logs
  `OBJECT_TIMING`, `FRAME_SENT`, `HISTORY_PREFETCH`, `HISTORY_SEND` and
  `SEGMENT_FETCH` (and later `PACER_STATS`) there, with the `fanout_node`
  ids and layouts. Each channel session joins the `fanout_node` channel
  through its `SESSION_CREATE` (`instance_id`, `channel_id`) and the
  matching `CHANNEL_ID_ASSIGNED`, so the ELLA views read the same for
  captures from before and after the split.

- Infer user stacks that hwpmc lost in system calls. A sample whose
  thread slept or migrated before returning to user mode arrives with
  its kernel stack alone, rooted at `amd64_syscall`; it now borrows the
  user frames of the nearest sample (within 60 s) of the same thread
  through the same syscall call site. The flame view's "Infer lost user
  stacks" checkbox (on by default) and `elog_cli flame --no-infer-user`
  turn it off; `elog_cli summary` prints the lost and inferred counts.

- Decode TCP `SACK_V2` (108) as an ACK, so SACK-bearing ACKs from
  current firmware feed the rate, limiter and send-buffer views.

- Decode the nginx `CONN_DUMP` event (connections and requests each
  worker's state dump covered); `nginxevents` and `nginxdiag` print it.

- CPU panel gear menu: Fixed Y max, to plot two captures on one scale.

- `elog_cli flame --freq-scale` weights samples by CPU clock, and
  `elog_cli percore --ref-mhz` pins the frequency-scale reference.
  `percore --bin-csv N` prints per-(bin, CPU) samples for plotting.

- `elog_cli syscounts` dumps the System tab's RPS and Network Peers
  series.

- Fanout channel tabs get a hover with the channel name, node, IDs,
  peak clients, duration and state.

### Changed

- The TCP session list and tabs are now "TCP connections"; tabs show the
  remote ip:port with the port in muted amber.

- UTC time-axis ticks fall on round wall-clock times.

### Fixed

- The cpu sampler rate detector no longer takes the gap hump of partly
  idle CPUs for a slower rate after a clock boost, which doubled busy CPU on some
  Zen 4 captures.

- Flame graphs treat outermost PCs below 64 KiB as unwinder junk, so a
  kernel thread is no longer classed as a user process.

## [1.6.5] - 2026-12-09

### Added

- `EVENT_EXPLORER_TIMING=1` now times each load stage (per-file open and
  parse, merge, summaries, aggregate and Fanout views), and a headless
  GUI benchmark (`bench::gui_bench`) times opening a capture and each tab.
  See [Measure performance](docs/architecture.md#measure-performance).

- `elog_cli` heap budget: it exits with status 3 and a message instead
  of growing past half of available memory (capped by the cgroup's
  `memory.max`). Set it with `--max-mem <SIZE>` or `ELOG_CLI_MAX_MEM`;
  `0` turns it off.

- Decode ELLA `SEGMENT_FETCH` (350), one origin live segment fetch;
  `elog_cli ellaevents` prints each one and a per-stream summary
  (actions, HTTP and CURL errors, `total_us` percentiles). Decode
  `PACER_STATS` (165), the origin pacer; `ellastats` prints a
  `PACER_STATS` table.

- nginx upstream-fill integration events: System-tab plots for the new
  `NGINX_SAMPLE` counters (upstream attempts, max latency, client and
  open connections, worker events), `elog_cli nginxupstream` (one row
  per fill attempt with its client request and fill session), upstream
  timing and sample-counter totals in `nginxdiag`, counter tables in
  `nginxstats`, and the `UPSTREAM` connection flag.

- nginx `CACHE_LOOKUP` flags: `LOCK_HOLDER` / `LOCK_TIMEOUT` in
  `nginxevents` and the HTTP Requests hover, and holder / timeout
  counts in `nginxdiag`. The `NGINX_SAMPLE` `cache_*` and `lock_wait*`
  counters no longer show as undecoded schema fields.

- nginx restructured schema (2026-12-06 review). Events are matched by
  schema name, so `UPSTREAM_ATTEMPT_*` at 700/701 and `REQUEST_MESSAGE`
  at 5 decode, and captures with the earlier layouts still do. The
  `UPSTREAM_SAMPLE` / `CONN_SAMPLE` / `DISK_SAMPLE` / `LOOP_SAMPLE` /
  `CACHE_SAMPLE` counters feed the same System-tab plots and
  `nginxdiag` / `nginxstats` totals as the old `NGINX_SAMPLE` fields;
  `conn_active` is a gauge that reads 0 for a flush whose sample was
  skipped, and `loop_work_us_max` is drawn in ms. `CONN_END`
  `sys_errno` / `err_source` show in `nginxconns` (new `error` column),
  `nginxevents`, the Connection info panel and the `nginxdiag`
  close-reason mix (`PEER_CLOSED (RECV errno=54)`). Also decoded:
  `SENDFILE_ERROR` kind `SSL`, `DB_REOPEN_FAIL` (a `db reloads` section
  in `nginxdiag`), `WORKER_STALL.prev_func`, and the renamed
  `REQUEST_DONE` fields (`sendfile_busy`, `upstream_attempts`, …).

- System tab: "Responses Per Second" now covers every transport. Next
  to HTTP it plots Fanout relay and server deliveries (`CHANNEL_SAMPLE`
  objects completed times subscribers, to downstream instances). Each
  channel's completions are spread over the time since its previous
  one, so per-second counts follow segment length instead of combing
  between lockstep segment boundaries. "Network Peers" is the renamed
  peers plot.

### Changed

- Faster GUI loads and tabs. The GUI parses the files of a rolled set
  in parallel, merges them without re-sorting what is already in order,
  and builds the Fanout views in parallel; schema fields resolve once
  per event, gzip uses the zlib-rs backend, and Fanout events take 72
  bytes instead of 112. An 11-part relay set opens in about a third of
  the time with 20% less memory. The first Flame build resolves each
  distinct frame once (2.5x faster on a 3.4M-sample capture), opening a
  TCP session reuses the System tab's CPU bins instead of rescanning
  every sample, the System tab caches its nginx bins between frames, and
  opening a Fanout channel takes one pass over the events instead of two.

- `elog_cli` drops what the subcommand doesn't read from each file of a
  rolled set before loading the next, so provider-level commands
  (`ifsamples`, `ellastats`, `percore`, `flame`, …) peak near one file's
  load: 19 PDX parts of `ifsamples` went from an OOM kill at 13 GB to 1.6 GB. The File
  Info header omits counts for data the command didn't load.

- Captures with embedded schemas load faster still. Each event's field
  layout is now resolved once, when the schema is parsed, and finding an
  event is a hash lookup instead of a scan. Field reads in struct order
  skip the name lookup. `elog_cli stats` on a 6.1M-event c117 relay
  part went from 2.45 s to 2.20 s (-10%), with identical output.

### Fixed

- nginx: decode `AIO_SYNC_FALLBACK` at 403 (601 in older drafts; events
  now match by schema name), the `UPSTREAM_ATTEMPT_START` layout with
  `peer[64]` and `uri`, `UPSTREAM_ATTEMPT_END` response headers, and
  `REQUEST_DONE` busy/aio fields without the outcome fields. Fill-session
  copies of upstream events no longer show up as empty requests; they
  join back to the client request.

- With a schema, an IPv4/IPv6 address field the schema doesn't define
  now reads as unspecified, instead of falling back to the hardcoded
  schema-less offset.

- When a capture embeds a provider's schema, decoding now takes the
  whole layout from it, with no hardcoded assumptions. Hardcoded
  offsets remain only as the fallback for schema-less captures. Details:
  - `machine` `MachineInfo` / `MetadataKV` are read by schema field
    name (they used fixed packed offsets even with a schema) and are
    validated. On drift they decode generically instead of misreading.
  - Varlen arrays (CPU frames, histograms) step by the schema's element
    type instead of assuming `uint64_t`.
  - `PTR` fields are the blob's `word_size` wide.
  - Optional fields (STARS `slot_gate_headroom_pct`, `if` `other_*`,
    `KERNEL_INFO` `build_id`) are present only if the schema says so,
    never inferred from payload size.

- Fanout `CHANNEL_TOTALS` rates no longer spike at file boundaries of a
  rolled set: a state rundown's replayed `CREATED` channels keep their
  baseline instead of resetting it to zero.

## [1.6.4] - 2026-12-03

### Added

- Decode ELLA `CLIENT_RX_STATS` (161), one relay worker's client-facing
  PF_RXRING receive; `elog_cli ellastats` prints a
  `CLIENT_RX_STATS` table.

- Decode ELLA ring lifecycle and control-queue events: `RING_REGISTRY`
  (4), `CONTROL_DROP` (5), `RING_STATS` (159), `CONTROL_STATS` (160),
  `RING_STATE` (400) and `RING_REPOINT` (401). New `elog_cli ellarings
  [channel]` dumps the ring lifecycle; `ellastats` prints `RING_STATS`
  and `CONTROL_STATS` tables.

- Decode ELLA `HISTORY_PREFETCH` (300) and `HISTORY_SEND` (301), the
  origin's history ring prefetches and per-pass sent/miss masks;
  `elog_cli ellaevents` prints them.

- ELLA history (replay) channels, named `<live>&r=N`, nest under their
  live channel in the Fanout channel table and `elog_cli ella`, with new
  Joins / Sent / Frames columns. The Trace info popup and `elog_cli ella`
  summarize history vs live joins and sent bytes per node.

- `event_explorer --help` and `--version` print and exit instead of opening
  a "Failed to open" window. Other `-` options are rejected; `--` ends
  option parsing.

- Flame gear **Show idle**: an `[idle]` bar on the bottom row sized to
  sampler capacity minus busy samples for the window and selected CPUs, so
  bar widths read as a share of all CPU time.
- The GUI flame graph leaves out idle-loop samples
  (`fork_exit → sched_idletd → cpu_idle`) whether or not Show idle is on;
  `[idle]` is the only place idle time shows. Interrupt work on idle CPUs
  stays under `kernel → idle`.
- The flame graph follows the CPU plot's **Scale by CPU frequency**: each
  sample weighs `freq_mhz / reference` (capped at 1), so with Show idle on
  the busy share matches the scaled plot.
- ELLA `fanout_node` `SUBSCRIBER_LEAVE` (101), `SUBSCRIBER_CLIENT` (102),
  `SUBSCRIBER_JOINED` (103) and `NODE_IDENTITY` (3) decode, with
  `ellaevents` detail. A join takes its address and PBCID from the
  `SUBSCRIBER_CLIENT` with the same instance and client id. Channel and
  title subscriber occupancy count JOINED/LEAVE per (session, instance,
  sub id); a state-dump replay counts only for a subscription not
  already live. Older captures' `CHANNEL_SUBSCRIBER` still decode.
  `subscriber_reason` 9 is `SOURCE_ENDED`.
- ELLA `fanout_node` `TRAFFIC_STATS` (154) and `DELIVERED_STATS` (155)
  from current ELLA, whose u64 counters are totals since process start. The
  CDN metrics plots use the difference between successive samples per
  node and side; a decrease counts as a restart. `OFFLOAD_STATS` moves
  to 156. Earlier u32-delta builds still decode.
- ELLA `fanout_node` `CHANNEL_TOTALS` (157) and `FRAME_TOTALS` (158),
  which replace the deprecated `CHANNEL_SAMPLE` (152) and `FRAME_SAMPLE`
  (153) with per-channel totals. Their differences per channel and
  instance feed the same subscriber, object-rate and frame plots and
  `ellastats`; frame rates are Δbytes over Δduration. A channel's
  CREATED starts its totals from zero and a decrease counts as a
  re-created channel. Captures with the deprecated events still decode.
- The longer `CHANNEL_TOTALS` layout that appends `inproc_attached`,
  `publish_no_ring` and `drain_skipped_pending` decodes, the last two
  differenced like the other totals. `OFFLOAD_STATS` with
  `rxring_truncated` decodes too, and `ellastats` shows it.

### Changed

- Network TX drops/s: the line uses the Time buckets setting like the
  other plots, and its axis labels are whole numbers. The line and its
  axis are purple, apart from the UDP band's orange.
- CPU Usage Per-Process joins pids the way the flame's Group by process
  bars and the Processes view do: one band per `comm` (all nginx workers
  are one "nginx: worker process (N pids)" band) and one `kernel` band
  for kernel threads.
- CPU Usage Per-Process plots the top 4 groups plus Other (the tooltip
  still ranks the top 10 at the cursor), stacked from Other at the
  bottom up to the largest group on top.
- CPU Usage Per-Process tooltip re-ranks the top N at the cursor, so a
  process folded into Other shows by name when it outranks a stacked
  one. Rows are sorted by value; Other holds the rest.

### Fixed

- Interrupt work on an idle CPU counts as busy. The kernel tags every
  sample on the idle thread `IDLE`, including handlers rooted at
  `lapic_handle_timer` or `intr_execute_handlers`; the parser now keeps
  `IDLE` only on stacks rooted at `fork_exit` (the idle loop) that lack
  `INTR`. On a c117 capture this moved ~0.9% of CPU time from idle
  to busy in the CPU plot.
- Windows: `event_explorer.exe` and `elog_cli.exe` embed the app icon, so
  Explorer, shortcuts and the taskbar show it.

## [1.6.3] - 2026-11-12

### Added

- Pacing views work on default captures where the kernel no longer
  collects `PACING_CALC` (current firmware logs it only at TRACE).
  The pacing-rate line, the session-list Pacing column, and the
  Overview paced/unpaced split fall back to the new `GOODPUT.pacing_bw`
  field. The limiter's pacing gate falls back to the new log-only
  `PACED` (0x2000) flag on `OUT`. Captures that carry `PACING_CALC`
  keep using it, and older captures without the new field or flag
  decode as before.
- A `.gz` that concatenates several compressed `.elog` files (one
  capture per gzip member) opens as one rolled set, in the GUI, the
  CLI, and the browser build. The trace's file list names each member
  from its gzip filename when the member header carries one.
- Share captures by upload to a site-configured share server. The
  tab-bar 🔗 button now works on desktop too: when the loaded capture
  has no URL (any desktop load, or the browser's file picker), the
  Share dialog uploads it (presigned object-store PUT, bytes never
  proxied through the server) and builds a view-state
  permalink on the upload's long-lived download URL. Desktop copies
  the link straight to the clipboard; the web overlay swaps to it
  and updates the page URL in place. New `elog_cli upload
  [--cache NAME] [--note TEXT] [--open]` subcommand for the same
  flow from scripts and remote hosts. Upload, symbol-catalog and
  firmware-repo endpoints come from the site config
  ([docs/site-config.md](docs/site-config.md)): `ELOG_*` environment
  variables or a `site.toml` (user config, next to the binary, or
  next to the web page's `index.html`). `elog_cli site install` and
  `site show` manage it. Unset keys turn those features off.
- Support new TCP eventlog flags from the firmware (`FLAG tcp_flags`):
  `TCP_FLAG_FIN`, `SYN`, `RST`, `PUSH`, `ACK`, `URG`, `ECE`, `CWR`, `AE`,
  and the log-only `TLP` (0x4000) and `RETRANSMIT` (0x8000) flags.
- `OUT` sends with `TCP_FLAG_RETRANSMIT` are directly recognized as
  retransmits on the Sizes panel and in CLI session summaries.
- `format_tcp_flags` helper in `elog_parser::names` for rendering TCP
  flags bitmasks.

### Removed

- `EVT_RETRANSMIT_REASON` (id 401) decoding and the heuristic that
  reclassified the preceding `OUT` as a retransmit when one arrived.
  Retransmits are now detected solely from `TCP_FLAG_RETRANSMIT` on
  `EVT_OUT.flags`.

### Fixed

- Fanout traffic and join plots work on captures from ELLA's reworked
  `fanout_node` schema, which moves the `CHANNEL_STATS` counters into new
  per-side `TRAFFIC_STATS` and `DELIVERED_STATS` events. Both fold into the
  preceding `CHANNEL_STATS` sample, and the Joins plot adds downstream
  leaves, KEEPALIVE expiries and rejects. `OBJECT_TIMING` decodes its new
  `first_packet`, and the new `SUBSCRIBER_IDENTITY` event (client address
  and PBCID) appears in the channel event list and `elog_cli ellaevents`.
  Older captures decode as before.
- Fanout `CHANNEL_STATS` from current ELLA decodes its 64-bit
  `bytes_up` / `bytes_dn` / `bytes_dlvr`, so the Fanout traffic
  plot keeps working on relays above 4 GiB per sample. Captures with the
  earlier 32-bit layout decode as before. The schema-less fallback reads the
  packed 104-byte layout.
- `elog_cli ellastats` prints `CHANNEL_STATS` unique clients (`cli_up`,
  `cli_dn`) and relay subtree subscriptions (`subs_dlvr`).
- Current captures no longer report `IN`/`OUT` as schema-divergent.
  The decoder's expected layout still listed `th_sum`, which the kernel
  schema dropped in August, so every capture since
  then decoded IN/OUT on the generic path. `th_sum` is now optional, as
  are `GOODPUT.pacing_bw`, the IF `other_*` sample counters and IF caps2,
  so their presence or absence no longer raises a drift warning or an
  "undecoded field" notice.
- The desktop Share Capture dialog stays inside the window. Its width
  tracks the app window (capped at 560px), the permalink wraps, and a
  short window scrolls instead of running off the bottom.
- Switching to the Process or Flame tab on large captures in the browser
  version no longer blocks the UI thread. Initial tab builds and filter
  rollups run through background tasks that yield to the browser before
  computing, displaying the tab and its progress spinner immediately.
- Browser loads of large captures no longer abort mid-parse and leave
  the bar stuck on "Parsing events…". The CPU-sample buffer is reserved
  from the capture's own sample count, session lists from its connection
  fan-out, and a gzip load drops each decompressed chunk once the parser
  has passed it so decoded events reuse that space. If a capture still
  exhausts the tab, the page reports that instead of spinning.

## [1.5.0] - 2026-10-08

### Added

- Session List **Timeline** column and overview minimap. Each row draws
  the session's lifetime on the full trace span, with a brighter segment
  for the byte-weighted active window. Drag the minimap to keep sessions
  that overlap a time window.
- Flame **Compare…** differential flame graph. Each capture keeps its
  own time window.
- System **Origin Segment Rate**, loaded from one or more CSVs and
  aligned to the capture. A file with no rows in the window stays
  listed. **HPTS Slot Gate** plots (hidden by default). **TCP Smoothed
  RTT** from `TCP_SRTT_SAMPLE`. A Time buckets slider sets how many
  equal-time buckets the time-series plots use.
- nginx diagnostic events: connections, TLS, cache, upstream, sendfile,
  file-open failures, and worker stalls. New `nginxconns` and
  `nginxdiag` commands, extra `nginx` columns, a System **nginx Problem
  Events** plot, and request detail in the session info popup.
- Processes: merged top-function ranking, resizable panes, and stack
  display settings (module prefixes, wrapping) that persist across runs.
  CPU selection is shared with Flame and Top functions.

### Changed

- Memory is a flat stack of page states (Wired / Active / Inactive /
  Laundry / Other / Free) and starts hidden, with Memory Pressure and
  Swap. Network TX and Network RX each keep their own interface
  selector. Origin Segment Rate sits above Network TX.
- Channel Object Rate uses `CHANNEL_SAMPLE` when the title has no
  `OBJECT_STATE`.
- Smoothed RTT and Goodput color keys keep a bucket that reaches 1% of
  any visible time column, listed from the smallest range to the
  largest.
- Light-theme flame canvas matches the window background. Closing a
  flame function's source tab returns to the tab that opened it.

### Fixed

- The web build compiles again. Origin-segment CSV paths stay on the
  desktop path; the browser build re-aligns rows already in memory.
- nginx `REQUEST_START` from current firmware (packed schema,
  variable-length `uri`) is no longer flagged schema-divergent.
- Dragging the Time buckets slider no longer starts a box zoom.

## [1.4.0] - 2026-09-29

### Added

- System **Memory** and **Swap** panels from the kernel `mem` provider.
  `elog_cli mem` dumps `MEM_INFO` and `SYS_SAMPLE`.
- `PROC_FORK(child, parent)`: fork-without-exec children inherit the
  parent's `PROC_MAP` set. Captures without the event keep the
  same-`comm` ASLR heuristic.
- Web build opens a rolled capture set as one capture, like desktop.

### Changed

- Processes tab: the selected process fills the right side, stack rows
  scroll, and the CPU strip shares its time window with Flame and
  System.
- Group-by-process keeps a kernel thread under `kernel` when a stack
  walk inserts a junk PC.
- Blue user-space flame frames are on by default.

## [1.3.1] - 2026-09-25

### Added

- Shift+left-drag slides a zoomed time window (or the Flame CPU Usage
  filter) without changing its width. Shift+right-drag slides a Δt
  measurement band the same way.

- Web splash lists `.elog` / `.elog.gz` files from a sibling `../logs/`
  directory listing (a dev host's `~/public_html/logs`) so a capture opens
  with one click. One subdirectory level is flattened in, the list is
  centered under the splash card, and rows sort newest-first. The
  list is omitted when that path is missing or is not an autoindex.
  Opening a listed capture (or a splash URL) uses `history.pushState`
  so Back returns to the landing page.
- System **TCP Connection Rate** — established vs torn-down conn/s from
  the same `TCP_SAMPLE` PCB gauges as TCP Connections by State, 250
  bins over the visible window (same as HTTP RPS).

### Changed

- Stacked histogram color keys and hover lists (TCP Send Size, LRO
  Flush, Goodput over time, HPTS) keep buckets that are at least 1%
  of the visible window / hovered column, ordered by share.

- Plot catalog omits rows with no capture data unless **Show plots
  with no data** is checked (footer, off by default). Dimmed empty
  rows remain available when that box is on.

- Plot catalog sidebar scrolls when the row list is taller than the
  panel; Apply / Reset stay pinned at the bottom.

- System Fanout plots split into one catalog row per plot: **Fanout
  Server TX / RX / Frame Send / Frame Duration / Frame Ratio / Errors**
  and **Fanout Relay Subscribers / RX / TX / Frame Send / Frame
  Duration / Frame Ratio / Channels / Errors**. Server TX, Relay
  Subscribers, and Relay RX are shown by default; the rest start
  hidden. The Server no longer has Subscribers or Channels plots. The
  Fanout line plots (Subscribers aggregate, Frame Send / Duration /
  Ratio, Channels, Errors) now bin into 250 equal-time buckets over
  the visible window, the same model the channel tabs use.

- System catalog hides **Network RX** and **TCP Connection Rate** by
  default.

- Fanout channel-tab line plots (Subscribers, Object Rate, Frame
  Rate / Duration / Ratio, Object Duration / Size, Errors) use 250
  equal-time bins over the visible window, matching System HTTP RPS
  and TCP Connection Rate, instead of mean-downsampling up to 4000
  raw points.
- Fanout **Frame Timeline** lays Server Actual at
  `[FRAME_SENT timestamp − actual_send_us, timestamp]` when the object's
  frame events are spread in time (per-frame emit). A GOP-end burst
  (all timestamps within 10 ms) still packs end-to-end from object
  STARTED, so older captures keep the previous layout.
- Fanout **Object Timeline** and **Frame Timeline** stripe GOPs by the
  object slot (`boundary_index`, rotating 0-3 per object) and shade frames
  by the FDACE `toggle` bit — both read off the wire on every event — instead
  of the time-ranked index and a renumbered position. Dropped events no
  longer flip a GOP's teal/purple or shift the within-GOP frame shading, and
  the two lanes stay in lockstep.

### Fixed

- Share dialog (web) uses a real HTML text field and Copy button so
  clipboard, Ctrl+C, and the browser context menu work (including on
  HTTP). Flame no longer treats Ctrl as stack multi-select while that
  dialog is open.

- Opening a Fanout title with many envelope sessions (e.g.
  `health_channel` reincarnated hundreds of times) indexes that title's
  events and samples in one pass instead of scanning the whole Fanout
  stream once per session, so the channel tab spinner finishes.

- System **HTTP Requests Per Second** skips `TCP_RPS_SAMPLE` zero
  priming ticks (same as `elog_cli tcpsamples`) and un-hides when those
  samples have a non-zero count, so a TCP-only capture plots a rate.
  A lone startup sample (count > 0, no later ticks) no longer marks
  the plot as having data.

- Fanout channel-tab line plots keep a frozen occupancy hold across
  the 250 visible-window bins. A long unchanged `CHANNEL_SAMPLE`
  gauge (e.g. ~96k subscribers with no vertex for ~220s) no longer
  drops to 0 in the middle of the window.

- Fanout channel-tab plots compute on a worker thread, so opening a
  busy title no longer freezes the UI. A spinner shows until they land.
- Share URLs (web) can deep-link to a tab (`tab=system|sessions|flame|processes`),
  a Fanout channel (`channel=<provider_id>,<session_id>`), a time range
  (`t=` on System / session / channel / Flame highlight), and a catalog
  row (`plot=`, scrolled into view).
- Session and Fanout channel tabs keep their own time zoom; switching
  among those tabs (or to System) does not copy a window. System and
  Flame still share one. CPU-usage strips and Fanout channel plots use
  per-tab widget ids so cached plot bounds cannot leak across session
  or channel tabs.
- Right-click Δt highlight stays inside the plot scroll region (below
  the channel-tab header) and maps each plot through its own x transform,
  so the band stays put when the pointer moves onto the Object/Frame
  Timelines (wider y-gutter).
- Object/Frame Timeline hover tooltips list lanes top-to-bottom and
  include size and duration.

- A failed file open (truncated gzip, parse error, empty capture) stays
  on the splash and shows the error instead of bouncing back with no
  message.
- Flame graphs copy `PROC_MAP` from the last same-`comm` donor onto
  forked pids that share one ASLR layout (`inherit_fork_proc_maps`),
  so nginx reload workers without their own maps still symbolize.

## [1.3.0] - 2026-09-23

### Added

- Fanout **Frame Timeline** joins frames to Object Timeline GOPs
  (`FRAME_SENT` id, same teal/purple). Server Actual is laid from
  object STARTED; Relay Recv stays first-to-last packet.

### Changed

- Fanout **Object Duration** (and Object Timeline) caption: STARTED
  until the next object's first packet, so a skip reads as ~4s / ~6s.

- Fanout **Object Timeline** / **Frame Timeline** use three lanes:
  Server, Relay Internal, Relay External. External Median / P75 / P95 /
  Max picks one worker; Internal is the ingest instance. **Object Rate**,
  **Object Duration**, and **Object Size** split the same way (External
  Duration/Size stay worker percentiles).

- Session **HTTP Response Size** and **HTTP Latency** are per-request
  scatters (status-class colors), not binned means.
- System **HTTP Latency** is two 250-bin means: **Small Requests**
  (< 5K bytes) vs **Large Requests**.
- CPU Usage **Scale by freq** uses `CPU_INFO.freq_max_mhz` as the
  100 % reference (sample `freq_mhz` / rated max). Quiet windows
  that stay in a low P-state now scale down instead of treating
  their observed peak as 100 %. Older captures without the field
  still use the histogram stand-in.

### Fixed

- Fanout per-title stacks and the channel list ignore `CHANNEL_SAMPLE`
  on EventLog sessions that never got `SESSION_CREATE` (drained-ring
  leftovers such as `#752` / `#753` on `ella-12k.elog`). Occupancy
  was holding those one-tick gauges for the whole capture, so Per
  channel no longer matched Aggregate.
- Fanout channel-tab **Subscribers** uses `CHANNEL_SAMPLE` gauges
  when the title has them (same occupancy as System Per channel /
  Peak). Join events are unique `(instance, address, port)` only
  when samples are absent, so a title with 54 instances no longer
  climbs to 100k+ while Peak stays ~6k.
- Fanout **Object Timeline** / **Duration** / **Size** / **Rate**
  share one typical completed GOP copy per node. Duration matches
  bar width (a long copy is clipped when the next GOP starts).
  Rate is that copy's bytes/duration, not the sum of every
  instance's raw STARTED→COMPLETED box.

## [1.2.3] - 2026-09-21

### Added

- System **HTTP Latency**: mean `REQUEST_START` → `REQUEST_DONE` in
  milliseconds, 250 bins over the visible window (same count as HTTP
  RPS and Completion Bytes). Header shows the mean of completions in
  view.
- Session **HTTP Response Size** and **HTTP Latency**: mean
  `bytes_sent` / START→DONE ms in 250 bins over the visible session
  window, sharing the TCP session time axis.

### Changed

- Session HTTP request table is gone; request lanes stay on the
  session view (`elog_cli nginx` still lists requests).
- Fanout per-title stacks (Subscribers / RX / TX) omit the plot
  legend; the color key and cursor tooltip still name each band.
- Channel-tab **Object Size** and **Object Duration** y-axes follow
  the visible series instead of pinning 0 (idle Duration zeros do not
  set the floor).

### Fixed

- Session HTTP Response Size / Latency unzoom with the shared time
  axis (double-click undo and middle-click reset).
- Fanout Object Rate / Timeline / Duration / Size no longer draw one
  object across a capture hole (missing roll or idle between files).
  STARTED→COMPLETED longer than a GOP is dropped; Object Size drops
  to 0 between lives the same way Duration already did.
- Trace **i** popup no longer rebuilds NIC rate series and the Fanout
  session list on every frame (those stats are computed at load).

## [1.2.2] - 2026-09-18

### Added

- Flame graph: mouse **Forward** side-button redoes an undone zoom
  step (browser-style forward history alongside Back).
- Flame graph stack filters: **CTRL + click** bars to build a
  keep-only set (cyan outline; applied when CTRL is released),
  **ALT + click** a bar to filter its stack out. Active filters show
  as removable chips above the canvas; excludes win over includes.
- Flame graph: **Escape** and **middle-click** clear all zoom,
  history, and stack filters (including a pending CTRL selection).
- Flame graph: **?** button next to **i** lists mouse and keyboard
  gestures (zoom, history, stack filters, CPU time window).
- Tab bar **?** (left of **i**) lists shared time-plot mouse and
  keyboard gestures.
- Splash screen shows the crate version (`v` plus `Cargo.toml`); the
  empty window / browser-tab title is `EventExplorer v<version>`.
- Fanout **Frame Duration** plots (mean per-frame ms): System
  Server / Relay Internal–External, and per-channel Server / Relay.

### Changed

- HTTP Requests per Second omits the TCP line when nginx data is
  present. HTTP Completion Bytes stays catalog-hidden by default.
  nginx requests live on the TCP session view (table + status-class
  lanes); there is no separate request list or per-request tab.
- TCP session plots (**RTT**, **Rate**, **Send State**, **Sizes**,
  **Size CDF**, **HTTP Requests**) have a title row above the plot,
  matching System / Fanout. Units stay on the y-axis.
- Fanout channel tabs use the full capture time range and plot every
  reincarnation of the title, so opening several files together is not
  cropped to the last file's session. Object Timeline colors flip each
  GOP in time (Server and Relay stay aligned). Skip-red is an id jump
  while objects were still running; the first GOP after a quiet gap is
  not red. Object Duration drops to 0 when the node has no live object.

## [1.2.1] - 2026-09-17

### Added

- Independent height sizer under every catalog plot (grows only that
  plot) and a maximize/restore control on each plot.
- Tab-bar **gear** (next to the info button) for Dark, UTC, and
  global plot **Legends**.

### Changed

- Session **HTTP Requests** sits before RTT. Its **Complete** legend
  is the former Freed series. Y-axis is labeled Slot.
- Middle-drag no longer pans plots (the window may still scroll).
  A middle-click still resets zoom.
- Plot legends sit at the bottom-right so they stay clear of the
  cursor tooltip.

### Fixed

- Enabling System **HTTP Requests per Second** always draws the panel.
  Idle `TCP_RPS_SAMPLE` streams (all-zero counters) no longer skip it.
- Catalog height sizers appear only under plots that drew (hidden or
  empty catalog rows no longer leave stray bars).
- Maximizing a plot with a title row (Network TX/RX, CPU Usage, …)
  sizes the plot to the space *below* that chrome so the tab does not
  scroll. CPU Usage also folds its 8px y-tick inset into that leftover
  so the strip does not overflow.
- Kernel vs User / Per-Process CPU tooltips include a **Total** row
  (full stack sum, including Flame and Session).

## [1.2.0] - 2026-09-17

### Added

- Plot catalog **lock**: a lock control on each sidebar row pins a
  leading run of plots above that tab's scroll. Session and System
  support it; nothing is locked by default. Locking a row also locks
  every plot above it.
- Session catalog includes System **CPU Usage**, **Network TX**,
  **Network RX**, and **Errors & drops** at the top of the list
  (hidden by default).
- System **TCP Average RTT** and **TCP Average Goodput** (renamed from
  Smoothed RTT / Kernel Goodput CDF) each have a Distribution / Over
  time toggle. Over time steps the mean per-session average across
  sessions active at each moment, paced vs not paced, on the shared
  time axis.

### Changed

- Session **CPU Usage** and **HTTP Requests** are ordinary catalog
  rows (show/hide/reorder/lock) instead of always-on sticky chrome.
  HTTP Requests follows Size CDF, is shown by default, and uses the
  same shared time-axis gestures and tooltip as the other session
  plots.
- HTTP aggregate RPS / completion-bytes plots prefer `NGINX_SAMPLE`
  intervals when present (`REQUEST_DONE` remains the fallback).

### Fixed

- System **TCP Goodput** (and the other stacked-bucket plots: send
  size, LRO flush, HPTS lateness/batch) pin x-bounds to the shared
  zoom window so box-zoom matches CPU / Network TX.

### Parsing

- `NGINX_SAMPLE` (id 100).

## [1.1.0] - 2026-09-16

### Added

- Fanout **Subscribers** per-channel stack and channel-tab occupancy
  use `CHANNEL_SAMPLE` when the capture has it (live `subscribers` per
  title / instance). Object rate (channel tab, Fanout RX/TX, Session
  List Rate) uses `object_bytes` over each tick, spreading from the
  previous non-zero sample when a tick is empty. Older
  captures still replay `SUBSCRIBED` / `UNSUBSCRIBED` and `OBJECT_STATE`.
  `ellastats` dumps the samples.
- Session List **Stretch** and **Frame** columns from `FRAME_SAMPLE`
  (stretched-frame fraction and byte-weighted frame Mbps; TX/actual on
  Server, RX/recv on Relay). System **Frame send** plots from the same
  samples.
- Plot catalog sidebar: hide/show and reorder System plots; former
  Network plots live on System until enabled.
- nginx EventLog decode, HTTP Requests plot, request list, and
  `elog_cli nginx` / `nginxstats` / `nginxevents`.
- Machine metadata in the info popup; window title includes hostname.
- Web tab favicon: pixel-aligned navy **E** with cyan and gold bars
  (same palette as the desktop window icon; 16×16 source so the letter
  stays an E at tab size).
- Web splash **Open from a URL** field (same fetch path as `?file=`;
  Enter or Open rewrites the query so a refresh reloads that capture).
- Flame search shows matching-frame sample cost beside next/prev.
- A rolled capture set (`elog --roll-time` / `--roll-size`) opens as
  one continuous timeline.

### Changed

- nginx decode matches connection-scoped firmware sessions (one EventLog
  session per TCP connection; `request` in the payload).
- HTTP Requests per Second has **By class** / **By code**; completion
  bytes plot as Gb/s over the visible window.
- System-tab **Fanout Server** and **Fanout Relay** are separate catalog
  entries; Relay is on by default, Server starts hidden.
- **TCP Connections by State** is on by default.
- CPU Usage plots open in **Kernel vs User** mode (gear still has
  Aggregate / Per-CPU / Per-Process).
- CPU Usage uses the same box-zoom / pan / Δt-measurement gestures as
  the other time-series plots (Flame still drag-selects a time filter).
- The Δt measurement readout stays at the top of the visible plot area
  while scrolling.
- UTC x-axis ticks skip the first neighbor of the `UTC+` left-edge
  label so `UTC+HH:MM:SS` and the next clock don't overlap.
- Box zoom (and Δt measurement) clamp to the visible time window when
  the pointer is released off the plot or off the window.
- Time axis origin is the live capture start, not a drained-ring
  backlog.
- Stacked-area plots use 250 bins over the visible window.
- Web `?file=` loads report download progress via XHR `onprogress`
  (byte counts when the length is known) and yield during gzip so
  the status line moves past Fetching; the event scan still occupies
  one JS turn after "Parsing events…".
- **Dark** checkbox next to UTC (and on the splash) uses the egui
  dark palette on desktop and web (on by default). Desktop stores it
  in `~/.config/event_explorer/dark_mode`; web uses `localStorage`.
  Neither follows the OS/browser light/dark preference. The web splash
  also has a navy/cyan/gold mark and a framed card.

### Parsing

- `CHANNEL_SAMPLE` (id 152) and `FRAME_SAMPLE` (id 153).
- Packed `CONN_SET_IP_V4` / `CONN_SET_IP_V6`.
- nginx `REQUEST_START` `tcp_session_id` for TCP correlation.

## [1.0.0] - 2026-09-08

### Added

- Fanout **Server vs Relay** split when a capture has two `fanout_node`
  providers: System-tab plots, channel-list Node column, and CLI
  `ella`/`ellastats`/`ellaevents` prefixes. Role comes from session-0
  `NODE_INFO` when present, else INSTANCE_ATTACH inference.
- One channel tab per title spanning both nodes, with RX and TX object
  rate on a single plot.
- Fanout object-Mbps System stacks and a sortable channel list (Name / IDs
  / Instances) that stays visible next to TCP sessions.
- `OBJECT_STATE` decode and occupancy plots.
- Packed EventLog payload decode from the embedded EDB1 schema for every
  typed provider.
- Per-failure-site `NODE_ERROR` codes, message types, and binary peer addresses.

### Changed

- Fanout channel-tab series read `<node> - <side>` (`Relay - External`,
  `Server - TX`); a side with a lone instance on a node drops its `i<N>`
  suffix.
- The tab bar's `+` sits after System / Processes / Flame; tabs it opens
  render to its right.
- Aggregate Fanout side series step only where the value moves, so a
  1-instance side is no longer downsampled into a ramp by another side's
  timestamps.
- Per-channel Fanout stacks draw per node again (own palette and plot ids).
- CPU stack samples take `cpu` from the event header instead of casting the
  per-CPU session id.

### Fixed

- Fanout per-channel occupancy on newer ELLA captures, which insert
  `UNSUBSCRIBING` at 2 and move terminal `UNSUBSCRIBED` to 3, so every
  leave printed as `?` and reconstructed stacks never dropped. Ingest now
  resolves state through the blob's `subscriber_state` enum table.
- CI fmt/clippy/test stay green when the runner cannot save the cargo cache.

## [0.3.3] - 2026-05-01

### Added

- Web build auto-loads a capture from a `?file=<url>` query parameter.

### Changed

- Web bundle emits relative asset URLs so it can be hosted under any subpath.
- `release.sh` refuses to build while a `trunk serve` dev server is running
  (it would otherwise corrupt the release zip).

### Fixed

- Web build rejects `?file=file://` URLs with a console-visible error.

## [0.3.2] - 2026-04-30

### Added

- Aggregate page info popup with provider / event / session statistics.

### Changed

- GUI: recovery shading is now toggleable, `rwnd`/`sndbuf` lines default to
  hidden, and retransmit dots were recolored.

## [0.3.1] - 2026-04-30

### Changed

- Updated the HPTS `NIC_RATE_SAMPLE` parser for the dual-EWMA format.

## [0.3.0] - 2026-04-30

### Added

- WebAssembly target: the full GUI runs in a browser tab, packaged as a web
  bundle release artifact.
- Support for the CONN_PARAMS_V2 additions and new TCP stack / congestion
  control change events.

## [0.2.3] - 2026-04-29

### Added

- `CONN_PARAMS_V2` decoding, send-buffer tracking, and a limiter-classification
  overhaul.
- SSH remote-file support with a phase-aware loading screen.

## [0.2.2] - 2026-04-24

### Added

- Limiter classifier plus loss / retransmit signals.
- Gear-menu overlay toggles for the session plots.

### Changed

- Session view defaults to equal plot sizes; the session list scrolls
  horizontally.

## [0.2.1] - 2026-04-24

### Added

- `PACING_CALC_V2` cap visualization and the HPTS system-wide NIC TX-rate plot.
- `AGENTS.md` and a screenshot-led documentation revamp (`docs/` split).

### Changed

- Time x-axis ticks now render on every per-session time-series plot.

## [0.2.0] - 2026-04-13

### Added

- `elog_cli` command-line analysis tools.
- In-flight byte tracking on sends and a recovery-episode count in the session
  list.
- Release packaging (`release.sh`).

## [0.1.0] - 2026-04-09

### Added

- Initial release: egui desktop GUI and shared `.elog` parser.
- Per-session tabs with linked RTT / rate / send-state / size panels, a size
  CDF, goodput-span overlays, right-click Y-axis editing, window-state
  persistence, an application icon, and Linux desktop integration.
