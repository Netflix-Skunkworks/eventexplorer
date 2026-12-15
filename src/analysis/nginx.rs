// Copyright 2026 Netflix, Inc.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! nginx request-layer analytics over the parsed `NginxProfile`. Everything
//! here is egui-free: it turns the per-request lifecycle events into list
//! rows, per-session lane spans, and the System-tab aggregate series.

use crate::elog_parser::*;

/// One row in the nginx request table (`elog_cli nginx` and the session view).
pub struct NginxRequestListRow {
    pub provider_id: u16,
    pub session_id: u64,
    pub request: u32,
    pub method: String,
    pub uri: String,
    pub status: Option<u16>,
    pub bytes_sent: Option<u64>,
    pub content_length: Option<i64>,
    /// REQUEST_START → REQUEST_DONE, seconds. `None` while still open.
    pub duration_s: Option<f64>,
    /// REQUEST_START → RESPONSE_HEADERS (time to first byte), seconds.
    pub ttfb_s: Option<f64>,
    pub start_s: f64,
    pub event_count: usize,
    /// Cache status name, "" when no cache lookup was logged.
    pub cache: String,
    pub upstream_tries: u16,
    /// `REQUEST_DONE` flags as `A|B`.
    pub flags: String,
    pub err_status: Option<u16>,
    pub messages: Vec<String>,
}

/// Status-class bucket for completed nginx requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NginxStatusClass {
    Informational,
    Success,
    Redirect,
    ClientError,
    ServerError,
}

impl NginxStatusClass {
    pub fn of(status: u16) -> Option<Self> {
        match status {
            100..=199 => Some(Self::Informational),
            200..=299 => Some(Self::Success),
            300..=399 => Some(Self::Redirect),
            400..=499 => Some(Self::ClientError),
            500..=599 => Some(Self::ServerError),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Informational => "1xx",
            Self::Success => "2xx",
            Self::Redirect => "3xx",
            Self::ClientError => "4xx",
            Self::ServerError => "5xx",
        }
    }
}

/// Cache status from the main-request CACHE_LOOKUP, else REQUEST_DONE.
fn request_cache_name(r: &NginxRequestInfo) -> &'static str {
    let v = r
        .cache
        .as_ref()
        .map(|c| c.cache_status)
        .or(r.detail.map(|d| d.cache_status))
        .unwrap_or(0);
    nginx_cache_status_name(v)
}

/// Upstream attempts from REQUEST_DONE, else the attempts logged.
fn request_upstream_tries(r: &NginxRequestInfo) -> u16 {
    r.detail
        .map(|d| d.upstream_tries)
        .filter(|&t| t != 0)
        .unwrap_or_else(|| {
            r.upstream
                .iter()
                .filter(|a| !a.subrequest)
                .count()
                .min(u16::MAX as usize) as u16
        })
}

/// Build the request-list rows, one per HTTP request, sorted by start.
pub fn build_nginx_request_list(prof: &NginxProfile, t0_us: u64) -> Vec<NginxRequestListRow> {
    let mut rows: Vec<NginxRequestListRow> = prof
        .requests
        .values()
        .map(|r| NginxRequestListRow {
            provider_id: r.provider_id,
            session_id: r.session_id,
            request: r.request,
            method: r.method.clone(),
            uri: r.uri.clone(),
            status: r.status,
            bytes_sent: r.bytes_sent,
            content_length: r.content_length,
            duration_s: r.duration_us().map(|us| us as f64 / 1_000_000.0),
            ttfb_s: r
                .headers_ts
                .map(|h| h.saturating_sub(r.start_ts) as f64 / 1_000_000.0),
            start_s: r.start_ts.saturating_sub(t0_us) as f64 / 1_000_000.0,
            event_count: r.event_count,
            cache: request_cache_name(r).to_string(),
            upstream_tries: request_upstream_tries(r),
            flags: r
                .detail
                .map(|d| nginx_done_flag_names(d.flags))
                .unwrap_or_default(),
            err_status: r.detail.map(|d| d.err_status).filter(|&e| e != 0),
            messages: r.messages.clone(),
        })
        .collect();
    rows.sort_by(|a, b| {
        a.start_s
            .partial_cmp(&b.start_s)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.session_id.cmp(&b.session_id))
            .then(a.request.cmp(&b.request))
    });
    rows
}

// ---------------------------------------------------------------------------
// Per-session rollup (shared session id with the `tcp` provider)
// ---------------------------------------------------------------------------

/// nginx activity rolled up by transport session id (the TCP connection's
/// EventLog session id), for merging into the TCP session list.
#[derive(Debug, Clone, Copy, Default)]
pub struct NginxSessionCounts {
    pub requests: u32,
    pub event_count: usize,
    pub bytes_sent: u64,
    pub first_ts: u64,
    pub last_ts: u64,
}

pub fn nginx_session_counts(prof: &NginxProfile) -> FxHashMap<u64, NginxSessionCounts> {
    let mut map: FxHashMap<u64, NginxSessionCounts> = FxHashMap::default();
    for r in prof.requests.values() {
        let c = map.entry(r.session_id).or_default();
        c.requests += 1;
        c.event_count += r.event_count;
        c.bytes_sent += r.bytes_sent.unwrap_or(0);
        let end = r.done_ts.unwrap_or(r.start_ts);
        if c.requests == 1 {
            c.first_ts = r.start_ts;
            c.last_ts = end;
        } else {
            c.first_ts = c.first_ts.min(r.start_ts);
            c.last_ts = c.last_ts.max(end);
        }
    }
    // Connections with no logged request (TLS failures, idle closes).
    for conn in prof.conns.values() {
        let (Some(first), Some(last)) =
            (conn.start_ts.or(conn.end_ts), conn.end_ts.or(conn.start_ts))
        else {
            continue;
        };
        map.entry(conn.session_id)
            .or_insert_with(|| NginxSessionCounts {
                first_ts: first,
                last_ts: last,
                ..Default::default()
            });
    }
    map
}

/// Fold nginx per-connection activity into the TCP session list: set
/// `nginx_requests` on matching rows and append stub rows for connections
/// seen only in the nginx provider (e.g. a `-c nginx` capture).
pub fn merge_nginx_session_summaries(
    summaries: &mut Vec<super::SessionSummary>,
    sessions: &Sessions,
    prof: &NginxProfile,
) {
    let counts = nginx_session_counts(prof);
    if counts.is_empty() {
        return;
    }
    for s in summaries.iter_mut() {
        if let Some(c) = counts.get(&s.session_id) {
            s.nginx_requests = c.requests;
        }
    }
    for (sid, c) in &counts {
        if !sessions.contains_key(sid) {
            summaries.push(super::nginx_stub_summary(*sid, c));
        }
    }
}

/// One nginx request as a lane span on the TCP session's HTTP Requests
/// plot. `t_end` is `None` while the request is still open.
#[derive(Debug, Clone, Copy)]
pub struct NginxReqSpan {
    pub provider_id: u16,
    pub request: u32,
    pub lane: u32,
    pub t_start: f64,
    pub t_end: Option<f64>,
    pub status: Option<u16>,
    pub bytes_sent: Option<u64>,
    /// `NGX_HTTP_CACHE_*`, 0 when none.
    pub cache_status: u8,
    /// `CACHE_LOOKUP` flags, 0 when none.
    pub cache_flags: u8,
    pub upstream_tries: u16,
    pub done_flags: u16,
    pub busy_defer_ms: u32,
    pub aio_wait_ms: u32,
    pub messages: u16,
    /// Fill connection session of the last upstream attempt (0 = none).
    pub fill_session: u64,
}

impl NginxReqSpan {
    /// Extra hover detail after the status/duration, e.g.
    /// `cache MISS · 2 tries · busy 12 ms · TIMEDOUT`. Empty when none.
    pub fn detail(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let cache = nginx_cache_status_name(self.cache_status);
        if !cache.is_empty() {
            parts.push(format!("cache {cache}"));
        }
        if self.cache_flags != 0 {
            parts.push(nginx_cache_lookup_flag_names(self.cache_flags));
        }
        if self.upstream_tries > 0 {
            let noun = if self.upstream_tries == 1 {
                "try"
            } else {
                "tries"
            };
            parts.push(format!("{} upstream {noun}", self.upstream_tries));
        }
        if self.fill_session != 0 {
            parts.push(format!("fill {:#x}", self.fill_session));
        }
        if self.busy_defer_ms > 0 {
            parts.push(format!("disk busy {} ms", self.busy_defer_ms));
        }
        if self.aio_wait_ms > 0 {
            parts.push(format!("aio {} ms", self.aio_wait_ms));
        }
        let abnormal =
            self.done_flags & (NGINX_DONE_TERMINATED | NGINX_DONE_TIMEDOUT | NGINX_DONE_CONN_ERROR);
        if abnormal != 0 {
            parts.push(nginx_done_flag_names(abnormal));
        }
        if self.messages > 0 {
            let s = if self.messages == 1 { "" } else { "s" };
            parts.push(format!("{} message{s}", self.messages));
        }
        parts.join(" · ")
    }
}

/// Requests for one transport session as lane spans, in capture-relative
/// seconds. Lanes are assigned greedily (lowest lane whose previous request
/// finished), so serial keepalive requests share lane 0 and only concurrent
/// (e.g. HTTP/2) requests stack.
pub fn nginx_session_spans(prof: &NginxProfile, session_id: u64, t0_us: u64) -> Vec<NginxReqSpan> {
    let rel = |ts: u64| ts.saturating_sub(t0_us) as f64 / 1_000_000.0;
    let mut reqs: Vec<&NginxRequestInfo> = prof
        .requests
        .values()
        .filter(|r| r.session_id == session_id)
        .collect();
    reqs.sort_by_key(|r| r.start_ts);

    // Lane occupancy: last end time per lane; None = open request.
    let mut lanes: Vec<Option<u64>> = Vec::new();
    reqs.iter()
        .map(|r| {
            let lane = lanes
                .iter()
                .position(|end| end.is_some_and(|e| e <= r.start_ts))
                .unwrap_or(lanes.len());
            if lane == lanes.len() {
                lanes.push(r.done_ts);
            } else {
                lanes[lane] = r.done_ts;
            }
            NginxReqSpan {
                provider_id: r.provider_id,
                request: r.request,
                lane: lane as u32,
                t_start: rel(r.start_ts),
                t_end: r.done_ts.map(rel),
                status: r.status,
                bytes_sent: r.bytes_sent,
                cache_status: r
                    .cache
                    .as_ref()
                    .map(|c| c.cache_status)
                    .or(r.detail.map(|d| d.cache_status))
                    .unwrap_or(0),
                cache_flags: r.cache.as_ref().map(|c| c.flags).unwrap_or(0),
                upstream_tries: request_upstream_tries(r),
                done_flags: r.detail.map(|d| d.flags).unwrap_or(0),
                busy_defer_ms: r.detail.map(|d| d.busy_defer_ms).unwrap_or(0),
                aio_wait_ms: r.detail.map(|d| d.aio_wait_ms).unwrap_or(0),
                messages: r.messages.len().min(u16::MAX as usize) as u16,
                fill_session: r
                    .upstream
                    .iter()
                    .rev()
                    .map(|a| a.upstream_session)
                    .find(|&s| s != 0)
                    .unwrap_or(0),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// System-tab aggregate series
// ---------------------------------------------------------------------------

/// One completed `REQUEST_DONE`, capture-relative seconds.
#[derive(Debug, Clone, Copy)]
pub struct NginxCompletion {
    pub ts_s: f64,
    pub status: u16,
    pub bytes_sent: u64,
}

/// Named `[t, y]` series for one System-tab stack.
#[derive(Debug, Clone)]
pub struct NginxNamedSeries {
    pub label: String,
    pub data: Vec<[f64; 2]>,
}

/// One completed request's START→DONE interval, capture-relative seconds.
#[derive(Debug, Clone, Copy)]
pub struct NginxLatencySample {
    pub ts_s: f64,
    pub latency_s: f64,
    pub bytes_sent: Option<u64>,
}

/// Response bodies below this (bytes) are the small-object HTTP Duration
/// series; the rest share the other series.
pub const NGINX_SMALL_RESP_BYTES: u64 = 5_000;
pub const NGINX_LATENCY_SMALL_LABEL: &str = "Small";
pub const NGINX_LATENCY_LARGE_LABEL: &str = "Large";

/// Completions used by the System-tab HTTP plots. Rates and latency
/// are binned at render time into a fixed 250 bins over the visible
/// window (same count as the other stacked System plots). When the
/// capture carries `NGINX_SAMPLE` events, `samples` is the preferred
/// source for the aggregate rate plots and `completions` still feeds
/// the request-list views. `latencies` is START→DONE per completed
/// request (binned as a mean at render time).
#[derive(Debug, Clone, Default)]
pub struct NginxAggData {
    pub completions: Vec<NginxCompletion>,
    pub samples: Vec<NginxSamplePoint>,
    pub latencies: Vec<NginxLatencySample>,
    /// Problem events (stalls, disk, TLS, upstream failures), sorted.
    pub diag: Vec<NginxDiagEvent>,
    /// `NGINX_SAMPLE` counters beyond status/bytes, in schema order.
    pub counters: Vec<NginxCounterSeries>,
}

/// How an `NGINX_SAMPLE` counter combines across workers and intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NginxCounterKind {
    /// Count for the interval; plotted per second.
    Rate,
    /// Largest value in the interval (`*_max`, `loop_max_ms`).
    Max,
    /// Level at the end of the interval (`conns_open`, `conn_active`);
    /// summed over workers.
    Gauge,
}

impl NginxCounterKind {
    pub fn of(name: &str) -> Self {
        if name.contains("_max") || name.starts_with("max_") {
            Self::Max
        } else if name.ends_with("_open") || name.ends_with("_active") {
            Self::Gauge
        } else {
            Self::Rate
        }
    }
}

/// System-tab plot an `NGINX_SAMPLE` counter is drawn on. Counters a
/// newer firmware adds land in a group by name; give a new family its own
/// group here (and a `PlotId`) when it shouldn't share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NginxCounterGroup {
    Upstream,
    ClientConns,
    OpenConns,
    WorkerEvents,
    MaxLatency,
}

impl NginxCounterGroup {
    pub const ALL: [NginxCounterGroup; 5] = [
        NginxCounterGroup::Upstream,
        NginxCounterGroup::ClientConns,
        NginxCounterGroup::OpenConns,
        NginxCounterGroup::WorkerEvents,
        NginxCounterGroup::MaxLatency,
    ];

    pub fn of(name: &str) -> Self {
        match NginxCounterKind::of(name) {
            NginxCounterKind::Max => Self::MaxLatency,
            NginxCounterKind::Gauge => Self::OpenConns,
            NginxCounterKind::Rate if name.starts_with("upstream_") => Self::Upstream,
            NginxCounterKind::Rate if name.starts_with("tls_") || name.starts_with("conn_") => {
                Self::ClientConns
            }
            NginxCounterKind::Rate => Self::WorkerEvents,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Upstream => "nginx Upstream Attempts",
            Self::ClientConns => "nginx Client Connections",
            Self::OpenConns => "nginx Open Connections",
            Self::WorkerEvents => "nginx Worker Events",
            Self::MaxLatency => "nginx Max Latency",
        }
    }

    pub fn unit(self) -> &'static str {
        match self {
            Self::OpenConns => "connections",
            Self::MaxLatency => "ms",
            _ => "per s",
        }
    }
}

/// One worker's value of a counter, capture-relative seconds.
#[derive(Debug, Clone, Copy)]
pub struct NginxCounterPoint {
    pub ts_s: f64,
    pub provider_id: u16,
    pub value: u64,
}

/// One `NGINX_SAMPLE` / `*_SAMPLE` counter across every worker, sorted
/// by time.
#[derive(Debug, Clone)]
pub struct NginxCounterSeries {
    pub name: String,
    pub kind: NginxCounterKind,
    pub group: NginxCounterGroup,
    /// Plotted value per raw unit: 0.001 for a `_us` counter drawn in ms.
    pub scale: f64,
    pub points: Vec<NginxCounterPoint>,
    /// Gauges only: the all-worker total as a step series.
    pub total: Vec<[f64; 2]>,
}

impl NginxCounterSeries {
    /// Capture-wide rollup: total for rates, peak for max, peak total
    /// for gauges.
    pub fn summary(&self) -> u64 {
        match self.kind {
            NginxCounterKind::Rate => self.points.iter().map(|p| p.value).sum(),
            NginxCounterKind::Max => self.points.iter().map(|p| p.value).max().unwrap_or(0),
            NginxCounterKind::Gauge => self.total.iter().map(|p| p[1] as u64).max().unwrap_or(0),
        }
    }
}

fn build_nginx_counters(prof: &NginxProfile, t0_us: u64) -> Vec<NginxCounterSeries> {
    let mut out: Vec<NginxCounterSeries> = prof
        .sample_fields
        .iter()
        .map(|name| NginxCounterSeries {
            name: name.clone(),
            kind: NginxCounterKind::of(name),
            group: NginxCounterGroup::of(name),
            scale: if name.contains("_us") && NginxCounterGroup::of(name).unit() == "ms" {
                0.001
            } else {
                1.0
            },
            points: Vec::new(),
            total: Vec::new(),
        })
        .collect();
    // NGINX_SAMPLE times per worker, and the series a `*_SAMPLE` carries.
    let mut flushes: FxHashMap<u16, Vec<f64>> = FxHashMap::default();
    let mut skippable = vec![false; out.len()];
    for e in &prof.events {
        let ts_s = e.ts.saturating_sub(t0_us) as f64 / 1_000_000.0;
        let extra = match &e.payload {
            NginxPayload::Sample { extra, .. } => {
                flushes.entry(e.provider_id).or_default().push(ts_s);
                extra
            }
            NginxPayload::Counters { extra } => {
                for &(idx, _) in extra {
                    if let Some(s) = skippable.get_mut(idx as usize) {
                        *s = true;
                    }
                }
                extra
            }
            _ => continue,
        };
        for &(idx, value) in extra {
            if let Some(series) = out.get_mut(idx as usize) {
                series.points.push(NginxCounterPoint {
                    ts_s,
                    provider_id: e.provider_id,
                    value,
                });
            }
        }
    }
    for (series, _) in out
        .iter_mut()
        .zip(&skippable)
        .filter(|(s, &skip)| skip && s.kind == NginxCounterKind::Gauge)
    {
        series
            .points
            .extend(skipped_gauge_zeros(&series.points, &flushes));
    }
    for series in &mut out {
        series.points.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
        if series.kind == NginxCounterKind::Gauge {
            let mut last: FxHashMap<u16, u64> = FxHashMap::default();
            let mut sum: u64 = 0;
            for p in &series.points {
                let prev = last.insert(p.provider_id, p.value).unwrap_or(0);
                sum = sum - prev + p.value;
                series.total.push([p.ts_s, sum as f64]);
            }
        }
    }
    out.retain(|s| !s.points.is_empty());
    out
}

/// A `*_SAMPLE` is skipped for an interval where all its counts are 0,
/// so a gauge it carries was 0 at a worker's flush (its NGINX_SAMPLE)
/// with no sample nearby. Zero points for those flushes, after a nonzero
/// value.
fn skipped_gauge_zeros(
    points: &[NginxCounterPoint],
    flushes: &FxHashMap<u16, Vec<f64>>,
) -> Vec<NginxCounterPoint> {
    const NEAR_S: f64 = 0.1;
    let mut zeros = Vec::new();
    for (&provider_id, times) in flushes {
        let mut pts: Vec<(f64, u64)> = points
            .iter()
            .filter(|p| p.provider_id == provider_id)
            .map(|p| (p.ts_s, p.value))
            .collect();
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut j, mut last) = (0, 0);
        for &f in times {
            while j < pts.len() && pts[j].0 < f - NEAR_S {
                last = pts[j].1;
                j += 1;
            }
            let near = j < pts.len() && pts[j].0 <= f + NEAR_S;
            if !near && last != 0 {
                zeros.push(NginxCounterPoint {
                    ts_s: f,
                    provider_id,
                    value: 0,
                });
                last = 0;
            }
        }
    }
    zeros
}

/// One counter binned over `[vx0, vx1]`: per-second rate, per-bin max,
/// or the time-weighted all-worker total for gauges.
pub fn nginx_counter_bins(
    series: &NginxCounterSeries,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<[f64; 2]> {
    if nbins == 0 || vx1 <= vx0 {
        return Vec::new();
    }
    if series.kind == NginxCounterKind::Gauge {
        return super::step_series_bins(&series.total, vx0, vx1, nbins);
    }
    let width = (vx1 - vx0) / nbins as f64;
    let mut acc = vec![0u64; nbins];
    for p in in_window(&series.points, |p| p.ts_s, vx0, vx1) {
        if let Some(i) = bin_index_in_window(p.ts_s, vx0, vx1, nbins) {
            acc[i] = match series.kind {
                NginxCounterKind::Max => acc[i].max(p.value),
                _ => acc[i].saturating_add(p.value),
            };
        }
    }
    let scale = match series.kind {
        NginxCounterKind::Rate => series.scale / width,
        _ => series.scale,
    };
    bin_centers(vx0, vx1, nbins)
        .into_iter()
        .zip(acc)
        .map(|(x, v)| [x, v as f64 * scale])
        .collect()
}

/// Every counter in `group`, binned, as `(name, data)`. Counters with no
/// nonzero bin in the window are omitted.
pub fn nginx_counter_group_bins(
    agg: &NginxAggData,
    group: NginxCounterGroup,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<NginxNamedSeries> {
    agg.counters
        .iter()
        .filter(|s| s.group == group)
        .filter_map(|s| {
            let data = nginx_counter_bins(s, vx0, vx1, nbins);
            data.iter().any(|p| p[1] != 0.0).then(|| NginxNamedSeries {
                label: if s.scale == 1.0 {
                    s.name.clone()
                } else {
                    format!("{} (ms)", s.name)
                },
                data,
            })
        })
        .collect()
}

/// `[first, last]` sample time of the counters in `group`.
pub fn nginx_counter_group_span(
    agg: &NginxAggData,
    group: NginxCounterGroup,
) -> Option<(f64, f64)> {
    let mut span: Option<(f64, f64)> = None;
    for s in agg.counters.iter().filter(|s| s.group == group) {
        if let (Some(f), Some(l)) = (s.points.first(), s.points.last()) {
            span = Some(match span {
                Some((lo, hi)) => (lo.min(f.ts_s), hi.max(l.ts_s)),
                None => (f.ts_s, l.ts_s),
            });
        }
    }
    span
}

/// Kinds of nginx problem event plotted on the System tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NginxDiagKind {
    WorkerStall,
    AioSyncRead,
    SendfileBusyDefer,
    SendfileError,
    FileOpenFail,
    TlsFail,
    UpstreamFail,
}

impl NginxDiagKind {
    pub const ALL: [NginxDiagKind; 7] = [
        NginxDiagKind::WorkerStall,
        NginxDiagKind::AioSyncRead,
        NginxDiagKind::SendfileBusyDefer,
        NginxDiagKind::SendfileError,
        NginxDiagKind::FileOpenFail,
        NginxDiagKind::TlsFail,
        NginxDiagKind::UpstreamFail,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NginxDiagKind::WorkerStall => "Worker stalls",
            NginxDiagKind::AioSyncRead => "Blocking aio reads",
            NginxDiagKind::SendfileBusyDefer => "Sendfile EBUSY deferrals",
            NginxDiagKind::SendfileError => "Sendfile errors",
            NginxDiagKind::FileOpenFail => "File open failures",
            NginxDiagKind::TlsFail => "TLS handshake failures",
            NginxDiagKind::UpstreamFail => "Upstream attempt failures",
        }
    }

    /// Classify one decoded event, `None` for non-problem events.
    pub fn of(p: &NginxPayload) -> Option<Self> {
        Some(match p {
            NginxPayload::WorkerStall { .. } => NginxDiagKind::WorkerStall,
            NginxPayload::AioSyncFallback { .. } => NginxDiagKind::AioSyncRead,
            NginxPayload::SendfileBusyDefer { .. } => NginxDiagKind::SendfileBusyDefer,
            NginxPayload::SendfileError { .. } => NginxDiagKind::SendfileError,
            NginxPayload::FileOpenFail { .. } => NginxDiagKind::FileOpenFail,
            NginxPayload::TlsHandshakeFail(_) => NginxDiagKind::TlsFail,
            NginxPayload::UpstreamAttemptEnd { ft, .. } if *ft != 0 => NginxDiagKind::UpstreamFail,
            _ => return None,
        })
    }
}

/// One problem event, capture-relative seconds.
#[derive(Debug, Clone, Copy)]
pub struct NginxDiagEvent {
    pub ts_s: f64,
    pub kind: NginxDiagKind,
}

/// One worker's `NGINX_SAMPLE` interval, capture-relative seconds. `resp`
/// is completions by status class (1xx, 2xx, 3xx, 4xx, 5xx, other) and
/// `bytes_sent` the response bytes served during the interval.
#[derive(Debug, Clone, Copy)]
pub struct NginxSamplePoint {
    pub ts_s: f64,
    pub resp: [u64; 6],
    pub bytes_sent: u64,
}

/// Build the aggregate series from `REQUEST_DONE` completions,
/// `NGINX_SAMPLE` intervals, and per-request START→DONE latencies.
pub fn build_nginx_agg(prof: &NginxProfile, t0_us: u64) -> NginxAggData {
    let rel = |ts: u64| ts.saturating_sub(t0_us) as f64 / 1_000_000.0;
    let mut completions: Vec<NginxCompletion> = prof
        .events
        .iter()
        .filter_map(|e| match &e.payload {
            NginxPayload::RequestDone {
                status, bytes_sent, ..
            } => Some(NginxCompletion {
                ts_s: rel(e.ts),
                status: *status,
                bytes_sent: *bytes_sent,
            }),
            _ => None,
        })
        .collect();
    let mut samples: Vec<NginxSamplePoint> = prof
        .events
        .iter()
        .filter_map(|e| match &e.payload {
            NginxPayload::Sample {
                resp_1xx,
                resp_2xx,
                resp_3xx,
                resp_4xx,
                resp_5xx,
                resp_other,
                bytes_sent,
                ..
            } => Some(NginxSamplePoint {
                ts_s: rel(e.ts),
                resp: [
                    *resp_1xx,
                    *resp_2xx,
                    *resp_3xx,
                    *resp_4xx,
                    *resp_5xx,
                    *resp_other,
                ],
                bytes_sent: *bytes_sent,
            }),
            _ => None,
        })
        .collect();
    completions.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
    samples.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
    let mut latencies: Vec<NginxLatencySample> = prof
        .requests
        .values()
        .filter_map(|r| {
            let done = r.done_ts?;
            Some(NginxLatencySample {
                ts_s: rel(done),
                latency_s: done.saturating_sub(r.start_ts) as f64 / 1_000_000.0,
                bytes_sent: r.bytes_sent,
            })
        })
        .collect();
    latencies.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
    let diag: Vec<NginxDiagEvent> = prof
        .events
        .iter()
        .filter_map(|e| {
            NginxDiagKind::of(&e.payload).map(|kind| NginxDiagEvent {
                ts_s: rel(e.ts),
                kind,
            })
        })
        .collect();
    NginxAggData {
        completions,
        samples,
        latencies,
        diag,
        counters: build_nginx_counters(prof, t0_us),
    }
}

/// Problem events/sec per kind in `[vx0, vx1]`, `nbins` bins. Kinds with
/// no events in the window are omitted.
pub fn nginx_diag_bins(
    agg: &NginxAggData,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<(NginxDiagKind, Vec<[f64; 2]>)> {
    if nbins == 0 || vx1 <= vx0 {
        return Vec::new();
    }
    let width = (vx1 - vx0) / nbins as f64;
    let centers = bin_centers(vx0, vx1, nbins);
    NginxDiagKind::ALL
        .iter()
        .filter_map(|&kind| {
            let mut counts = vec![0u64; nbins];
            let mut any = false;
            for e in agg.diag.iter().filter(|e| e.kind == kind) {
                if let Some(i) = bin_index_in_window(e.ts_s, vx0, vx1, nbins) {
                    counts[i] += 1;
                    any = true;
                }
            }
            any.then(|| {
                let data = centers
                    .iter()
                    .zip(counts)
                    .map(|(&x, n)| [x, n as f64 / width])
                    .collect();
                (kind, data)
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Diagnostic summary (`elog_cli nginxdiag`)
// ---------------------------------------------------------------------------

/// `(label, count)` rows, most frequent first.
pub type NginxCounts = Vec<(String, u64)>;

fn sorted_counts(map: FxHashMap<String, u64>) -> NginxCounts {
    let mut v: NginxCounts = map.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// One worker stall, capture-relative seconds.
#[derive(Debug, Clone)]
pub struct NginxStall {
    pub ts_s: f64,
    pub provider_id: u16,
    pub tid: i32,
    pub stall_ms: u32,
    /// `file:line (func)`.
    pub at: String,
    /// `file:line (func)` of the previous checkpoint.
    pub since: String,
}

/// One worker's `CONN_DUMP`, capture-relative seconds.
#[derive(Debug, Clone)]
pub struct NginxConnDump {
    pub ts_s: f64,
    pub session_id: u64,
    pub tid: i32,
    pub conns: u32,
    pub requests: u32,
    pub dump_us: u32,
}

/// Capture-wide rollup of the connection, TLS, disk, cache, upstream and
/// worker events.
#[derive(Debug, Clone, Default)]
pub struct NginxDiagSummary {
    pub connections: u64,
    pub close_reasons: NginxCounts,
    pub tls_handshakes: u64,
    pub tls_versions: NginxCounts,
    pub tls_ktls: u64,
    pub tls_reused: u64,
    /// Handshake time (accept → done), ms: (p50, p90, max).
    pub tls_handshake_ms: Option<(u32, u32, u32)>,
    pub tls_failures: NginxCounts,
    pub requests: u64,
    pub abnormal_requests: NginxCounts,
    pub cache_status: NginxCounts,
    pub cache_lock_waits: u64,
    pub cache_lock_wait_ms_max: u32,
    /// Main-request lookups with `LOCK_HOLDER` / `LOCK_TIMEOUT`.
    pub cache_lock_holders: u64,
    pub cache_lock_timeouts: u64,
    pub upstream_attempts: u64,
    pub upstream_failures: NginxCounts,
    /// Upstream fill connections (CONN_START with UPSTREAM, or attempts).
    pub upstream_conns: u64,
    pub upstream_status: NginxCounts,
    /// Completed attempts' phase times, ms: (p50, p90, max).
    pub upstream_connect_ms: Option<(u32, u32, u32)>,
    pub upstream_header_ms: Option<(u32, u32, u32)>,
    pub upstream_elapsed_ms: Option<(u32, u32, u32)>,
    pub busy_defers: u64,
    pub busy_defer_ms: u64,
    pub sendfile_errors: NginxCounts,
    pub open_failures: NginxCounts,
    pub aio_sync_reads: u64,
    pub aio_sync_read_us: u64,
    pub aio_sync_read_us_max: u32,
    pub stalls: Vec<NginxStall>,
    pub conn_dumps: Vec<NginxConnDump>,
    /// CDB reload failures by `file step errno=N`.
    pub db_reopen_failures: NginxCounts,
    pub db_reopens: u64,
    /// Slowest successful reload, open + init.
    pub db_reopen_us_max: u32,
    pub messages: NginxCounts,
}

fn p50_p90_max(mut v: Vec<u32>) -> Option<(u32, u32, u32)> {
    v.sort_unstable();
    let max = *v.last()?;
    Some((percentile(&v, 0.5), percentile(&v, 0.9), max))
}

fn percentile(sorted: &[u32], p: f64) -> u32 {
    if sorted.is_empty() {
        return 0;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Strip a leading `file(line) ` source location so the same message from
/// different requests counts together.
fn message_key(msg: &str) -> &str {
    msg.split_once(") ")
        .filter(|(loc, _)| loc.contains('('))
        .map(|(_, rest)| rest)
        .unwrap_or(msg)
}

pub fn build_nginx_diag_summary(prof: &NginxProfile, t0_us: u64) -> NginxDiagSummary {
    let rel = |ts: u64| ts.saturating_sub(t0_us) as f64 / 1_000_000.0;
    let mut out = NginxDiagSummary::default();
    let mut close: FxHashMap<String, u64> = FxHashMap::default();
    let mut versions: FxHashMap<String, u64> = FxHashMap::default();
    let mut tls_fail: FxHashMap<String, u64> = FxHashMap::default();
    let mut hs: Vec<u32> = Vec::new();
    for c in prof.conns.values() {
        if c.is_upstream() {
            out.upstream_conns += 1;
            continue;
        }
        out.connections += 1;
        if let Some(r) = c.close_detail() {
            *close.entry(r).or_default() += 1;
        }
        if let Some(t) = &c.tls {
            out.tls_handshakes += 1;
            *versions
                .entry(nginx_tls_version_name(t.version))
                .or_default() += 1;
            if t.flags & NGINX_TLS_KTLS_TX != 0 {
                out.tls_ktls += 1;
            }
            if t.flags & NGINX_TLS_REUSED != 0 {
                out.tls_reused += 1;
            }
            hs.push(t.handshake_ms);
        }
        if let Some(f) = &c.tls_fail {
            *tls_fail.entry(f.kind.clone()).or_default() += 1;
        }
    }
    hs.sort_unstable();
    if !hs.is_empty() {
        out.tls_handshake_ms = Some((
            percentile(&hs, 0.5),
            percentile(&hs, 0.9),
            *hs.last().unwrap(),
        ));
    }

    let mut abnormal: FxHashMap<String, u64> = FxHashMap::default();
    let mut cache: FxHashMap<String, u64> = FxHashMap::default();
    let mut ups_fail: FxHashMap<String, u64> = FxHashMap::default();
    let mut ups_status: FxHashMap<String, u64> = FxHashMap::default();
    let (mut ups_connect, mut ups_header, mut ups_elapsed) = (Vec::new(), Vec::new(), Vec::new());
    let mut open: FxHashMap<String, u64> = FxHashMap::default();
    let mut msgs: FxHashMap<String, u64> = FxHashMap::default();
    for r in prof.requests.values() {
        out.requests += 1;
        if let Some(d) = r.detail {
            let bad =
                d.flags & (NGINX_DONE_TERMINATED | NGINX_DONE_TIMEDOUT | NGINX_DONE_CONN_ERROR);
            if bad != 0 {
                *abnormal.entry(nginx_done_flag_names(bad)).or_default() += 1;
            }
        }
        let name = request_cache_name(r);
        if !name.is_empty() {
            *cache.entry(name.to_string()).or_default() += 1;
        }
        if let Some(c) = &r.cache {
            if c.lock_wait_ms > 0 {
                out.cache_lock_waits += 1;
                out.cache_lock_wait_ms_max = out.cache_lock_wait_ms_max.max(c.lock_wait_ms);
            }
            if c.flags & NGINX_CACHE_LOCK_HOLDER != 0 {
                out.cache_lock_holders += 1;
            }
            if c.flags & NGINX_CACHE_LOCK_TIMEOUT != 0 {
                out.cache_lock_timeouts += 1;
            }
        }
        for a in &r.upstream {
            out.upstream_attempts += 1;
            if a.ft != 0 {
                *ups_fail.entry(nginx_upstream_ft_names(a.ft)).or_default() += 1;
            }
            if a.end_ts.is_some() {
                *ups_status
                    .entry(if a.status == 0 {
                        "-".to_string()
                    } else {
                        a.status.to_string()
                    })
                    .or_default() += 1;
                if a.connect_ms >= 0 {
                    ups_connect.push(a.connect_ms as u32);
                }
                if a.header_ms >= 0 {
                    ups_header.push(a.header_ms as u32);
                }
                ups_elapsed.push(a.elapsed_ms);
            }
        }
        if let Some((status, errno, syscall)) = &r.open_fail {
            *open
                .entry(format!("{syscall} errno={errno} -> {status}"))
                .or_default() += 1;
        }
        for m in &r.messages {
            *msgs.entry(message_key(m).to_string()).or_default() += 1;
        }
    }

    let mut sf_err: FxHashMap<String, u64> = FxHashMap::default();
    let mut db_fail: FxHashMap<String, u64> = FxHashMap::default();
    for e in &prof.events {
        match &e.payload {
            NginxPayload::SendfileBusyDefer { delay_ms, .. } => {
                out.busy_defers += 1;
                out.busy_defer_ms += *delay_ms as u64;
            }
            NginxPayload::SendfileError {
                kind, sys_errno, ..
            } => {
                *sf_err
                    .entry(format!("{kind} errno={sys_errno}"))
                    .or_default() += 1;
            }
            NginxPayload::AioSyncFallback { read_us, .. } => {
                out.aio_sync_reads += 1;
                out.aio_sync_read_us += *read_us as u64;
                out.aio_sync_read_us_max = out.aio_sync_read_us_max.max(*read_us);
            }
            NginxPayload::WorkerStall {
                stall_ms,
                file,
                line,
                prev_file,
                prev_line,
                func,
                prev_func,
            } => out.stalls.push(NginxStall {
                ts_s: rel(e.ts),
                provider_id: e.provider_id,
                tid: e.tid,
                stall_ms: *stall_ms,
                at: format!("{file}:{line} ({func})"),
                since: if prev_func.is_empty() {
                    format!("{prev_file}:{prev_line}")
                } else {
                    format!("{prev_file}:{prev_line} ({prev_func})")
                },
            }),
            NginxPayload::ConnDump {
                conns,
                requests,
                dump_us,
            } => out.conn_dumps.push(NginxConnDump {
                ts_s: rel(e.ts),
                session_id: e.session_id,
                tid: e.tid,
                conns: *conns,
                requests: *requests,
                dump_us: *dump_us,
            }),
            NginxPayload::DbReopen {
                open_us,
                init_us,
                failed,
                file,
                ..
            } => {
                if *failed {
                    *db_fail.entry(format!("{file} ERROR")).or_default() += 1;
                } else {
                    out.db_reopens += 1;
                    out.db_reopen_us_max =
                        out.db_reopen_us_max.max(open_us.saturating_add(*init_us));
                }
            }
            NginxPayload::DbReopenFail {
                step,
                sys_errno,
                file,
                ..
            } => {
                *db_fail
                    .entry(format!("{file} {step} errno={sys_errno}"))
                    .or_default() += 1;
            }
            _ => {}
        }
    }
    out.stalls.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));
    out.conn_dumps.sort_by(|a, b| a.ts_s.total_cmp(&b.ts_s));

    out.close_reasons = sorted_counts(close);
    out.tls_versions = sorted_counts(versions);
    out.tls_failures = sorted_counts(tls_fail);
    out.abnormal_requests = sorted_counts(abnormal);
    out.cache_status = sorted_counts(cache);
    out.upstream_failures = sorted_counts(ups_fail);
    out.upstream_status = sorted_counts(ups_status);
    out.upstream_connect_ms = p50_p90_max(ups_connect);
    out.upstream_header_ms = p50_p90_max(ups_header);
    out.upstream_elapsed_ms = p50_p90_max(ups_elapsed);
    out.sendfile_errors = sorted_counts(sf_err);
    out.db_reopen_failures = sorted_counts(db_fail);
    out.open_failures = sorted_counts(open);
    out.messages = sorted_counts(msgs);
    out
}

/// One upstream attempt for `elog_cli nginxupstream`.
#[derive(Debug, Clone)]
pub struct NginxUpstreamRow {
    pub start_s: f64,
    pub provider_id: u16,
    pub attempt: NginxUpstreamAttempt,
    /// Fill path when logged, else the client request's URI.
    pub uri: String,
}

/// Every upstream attempt, from the client requests plus fill-session
/// attempts no client request claimed, sorted by start.
pub fn build_nginx_upstream_list(prof: &NginxProfile, t0_us: u64) -> Vec<NginxUpstreamRow> {
    let rel = |ts: u64| ts.saturating_sub(t0_us) as f64 / 1_000_000.0;
    let mut rows: Vec<NginxUpstreamRow> = Vec::new();
    for r in prof.requests.values() {
        for a in &r.upstream {
            rows.push(NginxUpstreamRow {
                start_s: rel(a.start_ts),
                provider_id: r.provider_id,
                attempt: a.clone(),
                uri: if a.uri.is_empty() {
                    r.uri.clone()
                } else {
                    a.uri.clone()
                },
            });
        }
    }
    for c in prof.conns.values() {
        for a in c.fill_attempts.iter().filter(|a| {
            a.client_session == 0
                || !prof
                    .requests
                    .contains_key(&(c.provider_id, a.client_session, a.request))
        }) {
            rows.push(NginxUpstreamRow {
                start_s: rel(a.start_ts),
                provider_id: c.provider_id,
                attempt: NginxUpstreamAttempt {
                    upstream_session: c.session_id,
                    ..a.clone()
                },
                uri: a.uri.clone(),
            });
        }
    }
    rows.sort_by(|a, b| {
        a.start_s
            .total_cmp(&b.start_s)
            .then(a.attempt.client_session.cmp(&b.attempt.client_session))
            .then(a.attempt.attempt.cmp(&b.attempt.attempt))
    });
    rows
}

/// Connections sorted by start (or end, for ones that predate the capture).
pub fn nginx_conn_list(prof: &NginxProfile) -> Vec<&NginxConnInfo> {
    let mut v: Vec<&NginxConnInfo> = prof.conns.values().collect();
    v.sort_by_key(|c| (c.start_ts.or(c.end_ts).unwrap_or(0), c.session_id));
    v
}

fn bin_index_in_window(ts_s: f64, vx0: f64, vx1: f64, nbins: usize) -> Option<usize> {
    if nbins == 0 || vx1 <= vx0 || ts_s < vx0 {
        return None;
    }
    if ts_s >= vx1 {
        return (ts_s == vx1).then_some(nbins - 1);
    }
    let i = ((ts_s - vx0) / (vx1 - vx0) * nbins as f64).floor() as usize;
    Some(i.min(nbins - 1))
}

/// The part of a `ts_s`-sorted slice inside `[vx0, vx1]`, the same
/// range [`bin_index_in_window`] accepts.
fn in_window<T>(v: &[T], ts: impl Fn(&T) -> f64, vx0: f64, vx1: f64) -> &[T] {
    let lo = v.partition_point(|e| ts(e) < vx0);
    let hi = v.partition_point(|e| ts(e) <= vx1).max(lo);
    &v[lo..hi]
}

fn bin_centers(vx0: f64, vx1: f64, nbins: usize) -> Vec<f64> {
    let w = (vx1 - vx0) / nbins as f64;
    (0..nbins).map(|i| vx0 + (i as f64 + 0.5) * w).collect()
}

/// Mean of `y` in each bin of `[vx0, vx1]`. Empty bins are 0, matching
/// the other nginx stacked series.
pub fn nginx_mean_bins(
    samples: impl IntoIterator<Item = (f64, f64)>,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<[f64; 2]> {
    if nbins == 0 || vx1 <= vx0 {
        return Vec::new();
    }
    let mut sums = vec![0.0; nbins];
    let mut counts = vec![0u64; nbins];
    for (ts, y) in samples {
        if let Some(i) = bin_index_in_window(ts, vx0, vx1, nbins) {
            sums[i] += y;
            counts[i] += 1;
        }
    }
    bin_centers(vx0, vx1, nbins)
        .into_iter()
        .zip(sums.into_iter().zip(counts))
        .map(|(x, (sum, n))| [x, if n == 0 { 0.0 } else { sum / n as f64 }])
        .collect()
}

/// Mean START→DONE latency in milliseconds, `nbins` bins over `[vx0, vx1]`.
/// Two series: bodies `< 5K` bytes vs the rest.
pub fn nginx_latency_mean_bins(
    agg: &NginxAggData,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<NginxNamedSeries> {
    let ms = |s: &NginxLatencySample| (s.ts_s, s.latency_s * 1000.0);
    let latencies = in_window(&agg.latencies, |s| s.ts_s, vx0, vx1);
    let small = nginx_mean_bins(
        latencies
            .iter()
            .filter(|s| s.bytes_sent.is_some_and(|b| b < NGINX_SMALL_RESP_BYTES))
            .map(ms),
        vx0,
        vx1,
        nbins,
    );
    let rest = nginx_mean_bins(
        latencies
            .iter()
            .filter(|s| !s.bytes_sent.is_some_and(|b| b < NGINX_SMALL_RESP_BYTES))
            .map(ms),
        vx0,
        vx1,
        nbins,
    );
    let mut out = Vec::new();
    if small.iter().any(|p| p[1] > 0.0) {
        out.push(NginxNamedSeries {
            label: NGINX_LATENCY_SMALL_LABEL.into(),
            data: small,
        });
    }
    if rest.iter().any(|p| p[1] > 0.0) {
        out.push(NginxNamedSeries {
            label: NGINX_LATENCY_LARGE_LABEL.into(),
            data: rest,
        });
    }
    out
}

/// Completed responses/sec in `[vx0, vx1]`, `nbins` bins, one series per
/// status class (`2xx`, `4xx`, …). `NGINX_SAMPLE` intervals, when present,
/// are the source (they already carry class counts).
pub fn nginx_status_bins(
    agg: &NginxAggData,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<NginxNamedSeries> {
    if !agg.samples.is_empty() {
        return nginx_sample_status_bins(&agg.samples, vx0, vx1, nbins);
    }
    let completions = &agg.completions;
    if nbins == 0 || vx1 <= vx0 || completions.is_empty() {
        return Vec::new();
    }
    let width = (vx1 - vx0) / nbins as f64;
    if width <= 0.0 {
        return Vec::new();
    }
    let centers = bin_centers(vx0, vx1, nbins);
    let mut keys: Vec<NginxStatusClass> = completions
        .iter()
        .filter_map(|c| NginxStatusClass::of(c.status))
        .collect();
    keys.sort();
    keys.dedup();
    let mut counts = vec![vec![0u64; nbins]; keys.len()];
    for c in in_window(completions, |c| c.ts_s, vx0, vx1) {
        let Some(k) =
            NginxStatusClass::of(c.status).and_then(|cls| keys.iter().position(|&k| k == cls))
        else {
            continue;
        };
        if let Some(i) = bin_index_in_window(c.ts_s, vx0, vx1, nbins) {
            counts[k][i] += 1;
        }
    }
    keys.into_iter()
        .zip(counts)
        .map(|(class, counts)| NginxNamedSeries {
            label: class.label().to_string(),
            data: centers
                .iter()
                .zip(&counts)
                .map(|(&x, &n)| [x, n as f64 / width])
                .collect(),
        })
        .collect()
}

/// Per-class requests/sec from `NGINX_SAMPLE` intervals, summing all
/// workers into each bin. Classes with no completions in the window are
/// omitted.
fn nginx_sample_status_bins(
    samples: &[NginxSamplePoint],
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<NginxNamedSeries> {
    if nbins == 0 || vx1 <= vx0 {
        return Vec::new();
    }
    let width = (vx1 - vx0) / nbins as f64;
    if width <= 0.0 {
        return Vec::new();
    }
    let centers = bin_centers(vx0, vx1, nbins);
    let labels = ["1xx", "2xx", "3xx", "4xx", "5xx", "other"];
    let mut by_class = vec![vec![0u64; nbins]; labels.len()];
    let mut any = [0u64; 6];
    for s in in_window(samples, |s| s.ts_s, vx0, vx1) {
        if let Some(i) = bin_index_in_window(s.ts_s, vx0, vx1, nbins) {
            for cls in 0..labels.len() {
                by_class[cls][i] += s.resp[cls];
                any[cls] += s.resp[cls];
            }
        }
    }
    labels
        .iter()
        .zip(by_class)
        .enumerate()
        .filter_map(|(cls, (label, counts))| {
            if any[cls] == 0 {
                return None;
            }
            Some(NginxNamedSeries {
                label: label.to_string(),
                data: centers
                    .iter()
                    .zip(&counts)
                    .map(|(&x, &n)| [x, n as f64 / width])
                    .collect(),
            })
        })
        .collect()
}

/// Completion `bytes_sent` in `[vx0, vx1]` as Gb/s, `nbins` bins.
/// `NGINX_SAMPLE` intervals, when present, are the source.
pub fn nginx_bytes_gbps_bins(
    agg: &NginxAggData,
    vx0: f64,
    vx1: f64,
    nbins: usize,
) -> Vec<[f64; 2]> {
    if nbins == 0 || vx1 <= vx0 {
        return Vec::new();
    }
    let width = (vx1 - vx0) / nbins as f64;
    if width <= 0.0 {
        return Vec::new();
    }
    let mut bytes = vec![0u64; nbins];
    if !agg.samples.is_empty() {
        for s in in_window(&agg.samples, |s| s.ts_s, vx0, vx1) {
            if let Some(i) = bin_index_in_window(s.ts_s, vx0, vx1, nbins) {
                bytes[i] = bytes[i].saturating_add(s.bytes_sent);
            }
        }
    } else {
        if agg.completions.is_empty() {
            return Vec::new();
        }
        for c in in_window(&agg.completions, |c| c.ts_s, vx0, vx1) {
            if let Some(i) = bin_index_in_window(c.ts_s, vx0, vx1, nbins) {
                bytes[i] = bytes[i].saturating_add(c.bytes_sent);
            }
        }
    }
    bin_centers(vx0, vx1, nbins)
        .into_iter()
        .zip(bytes)
        .map(|(x, n)| [x, (n as f64 / width) * super::BYTES_PER_S_TO_GBPS])
        .collect()
}

/// Distinct `nginx` provider ids in this capture (one per worker process).
pub fn nginx_provider_ids(prof: &NginxProfile) -> Vec<u16> {
    let mut ids = FxHashSet::default();
    for e in &prof.events {
        ids.insert(e.provider_id);
    }
    for (pid, _, _) in prof.requests.keys() {
        ids.insert(*pid);
    }
    let mut v: Vec<u16> = ids.into_iter().collect();
    v.sort_unstable();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(ts_s: f64, resp: [u64; 6], bytes_sent: u64) -> NginxSamplePoint {
        NginxSamplePoint {
            ts_s,
            resp,
            bytes_sent,
        }
    }

    #[test]
    fn samples_bin_per_class_and_bytes() {
        let agg = NginxAggData {
            completions: vec![],
            samples: vec![
                sample(1.0, [0, 10, 0, 2, 0, 0], 1000),
                sample(1.0, [0, 5, 0, 1, 0, 0], 500), // second worker, same interval
                sample(2.0, [0, 20, 0, 0, 1, 0], 2000),
            ],
            latencies: vec![],
            diag: vec![],
            counters: vec![],
        };
        // 10 bins over 0-10s: each sample lands in its own 1s bin.
        let series = nginx_status_bins(&agg, 0.0, 10.0, 10);
        let get = |label: &str| series.iter().find(|s| s.label == label).unwrap();
        assert_eq!(get("2xx").data[1][1], 15.0); // both workers summed
        assert_eq!(get("2xx").data[2][1], 20.0);
        assert_eq!(get("4xx").data[1][1], 3.0);
        assert_eq!(get("5xx").data[2][1], 1.0);
        assert!(series.iter().all(|s| s.label != "1xx"));

        let gbps = nginx_bytes_gbps_bins(&agg, 0.0, 10.0, 10);
        let expect = 1500.0 * super::super::BYTES_PER_S_TO_GBPS;
        assert!((gbps[1][1] - expect).abs() < 1e-12);
    }

    #[test]
    fn completions_used_when_no_samples() {
        let agg = NginxAggData {
            completions: vec![
                NginxCompletion {
                    ts_s: 1.0,
                    status: 200,
                    bytes_sent: 100,
                },
                NginxCompletion {
                    ts_s: 1.5,
                    status: 404,
                    bytes_sent: 50,
                },
            ],
            samples: vec![],
            latencies: vec![],
            diag: vec![],
            counters: vec![],
        };
        let series = nginx_status_bins(&agg, 0.0, 10.0, 10);
        assert_eq!(series.len(), 2);
        assert!(series.iter().any(|s| s.label == "2xx"));
        assert!(series.iter().any(|s| s.label == "4xx"));
    }

    fn req(
        pid: u16,
        sid: u64,
        request: u32,
        start_us: u64,
        done_us: Option<u64>,
        status: Option<u16>,
    ) -> NginxRequestInfo {
        NginxRequestInfo {
            provider_id: pid,
            session_id: sid,
            request,
            method: "GET".into(),
            uri: "/".into(),
            range_start: -1,
            range_end: -1,
            start_ts: start_us,
            headers_ts: None,
            done_ts: done_us,
            status,
            content_length: None,
            bytes_sent: done_us.map(|_| 100),
            event_count: if done_us.is_some() { 3 } else { 1 },
            ..NginxRequestInfo::new(pid, sid, request, start_us)
        }
    }

    fn profile_with(reqs: Vec<NginxRequestInfo>) -> NginxProfile {
        NginxProfile {
            requests: reqs
                .into_iter()
                .map(|r| ((r.provider_id, r.session_id, r.request), r))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn counts_rollup_by_session() {
        let prof = profile_with(vec![
            req(1, 7, 1, 1_000_000, Some(1_100_000), Some(200)),
            req(1, 7, 2, 2_000_000, Some(2_100_000), Some(404)),
            req(2, 9, 1, 500_000, None, None),
        ]);
        let counts = nginx_session_counts(&prof);
        assert_eq!(counts.len(), 2);
        let c7 = counts[&7];
        assert_eq!(c7.requests, 2);
        assert_eq!(c7.event_count, 6);
        assert_eq!(c7.bytes_sent, 200);
        assert_eq!(c7.first_ts, 1_000_000);
        assert_eq!(c7.last_ts, 2_100_000);
        assert_eq!(counts[&9].requests, 1);
    }

    #[test]
    fn spans_share_lane_when_serial() {
        let prof = profile_with(vec![
            req(1, 7, 2, 2_000_000, Some(2_100_000), Some(200)),
            req(1, 7, 1, 1_000_000, Some(1_100_000), Some(200)),
        ]);
        let spans = nginx_session_spans(&prof, 7, 0);
        assert_eq!(spans.len(), 2);
        assert!(spans.iter().all(|s| s.lane == 0));
        assert_eq!(spans[0].request, 1);
        assert!((spans[0].t_start - 1.0).abs() < 1e-9);
        assert!((spans[1].t_end.unwrap() - 2.1).abs() < 1e-9);
    }

    #[test]
    fn spans_stack_when_concurrent() {
        let prof = profile_with(vec![
            req(1, 7, 1, 1_000_000, Some(3_000_000), Some(200)),
            req(1, 7, 2, 2_000_000, Some(2_500_000), Some(200)),
            req(1, 7, 3, 2_600_000, None, None),
        ]);
        let spans = nginx_session_spans(&prof, 7, 0);
        assert_eq!(spans.iter().map(|s| s.lane).collect::<Vec<_>>(), [0, 1, 1]);
        // The open request keeps its lane and has no end.
        assert_eq!(spans[2].t_end, None);
    }

    #[test]
    fn merge_counts_and_stub_rows() {
        let prof = profile_with(vec![
            req(1, 7, 1, 1_000_000, Some(1_100_000), Some(200)),
            req(1, 9, 1, 500_000, Some(600_000), Some(200)),
        ]);
        let mut sessions = Sessions::default();
        sessions.insert(9, vec![]);
        let mut summaries = vec![super::super::session_summary_for(9, &sessions[&9])];
        merge_nginx_session_summaries(&mut summaries, &sessions, &prof);
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].nginx_requests, 1);
        let stub = summaries.iter().find(|s| s.session_id == 7).unwrap();
        assert_eq!(stub.nginx_requests, 1);
        assert_eq!(stub.total_bytes_sent, 100);
        assert!((stub.duration_sec - 0.1).abs() < 1e-9);
    }

    #[test]
    fn latency_mean_bins_averages_per_bucket() {
        let prof = profile_with(vec![
            req(1, 7, 1, 1_000_000, Some(1_100_000), Some(200)),
            req(1, 7, 2, 2_000_000, Some(2_300_000), Some(200)),
            req(1, 7, 3, 3_000_000, None, None),
        ]);
        let agg = build_nginx_agg(&prof, 0);
        assert_eq!(agg.latencies.len(), 2);
        let series = nginx_latency_mean_bins(&agg, 0.0, 10.0, 10);
        let small = series
            .iter()
            .find(|s| s.label == NGINX_LATENCY_SMALL_LABEL)
            .unwrap();
        assert_eq!(small.data.len(), 10);
        assert!((small.data[1][1] - 100.0).abs() < 1e-9);
        assert!((small.data[2][1] - 300.0).abs() < 1e-9);
        assert_eq!(small.data[0][1], 0.0);
        assert!(series.iter().all(|s| s.label != NGINX_LATENCY_LARGE_LABEL));
    }

    #[test]
    fn latency_mean_bins_split_small_and_rest() {
        let mut small = req(1, 7, 1, 1_000_000, Some(1_100_000), Some(200));
        small.bytes_sent = Some(100);
        let mut large = req(1, 7, 2, 2_000_000, Some(2_300_000), Some(200));
        large.bytes_sent = Some(50_000);
        let agg = build_nginx_agg(&profile_with(vec![small, large]), 0);
        let series = nginx_latency_mean_bins(&agg, 0.0, 10.0, 10);
        let get = |label: &str| series.iter().find(|s| s.label == label).unwrap();
        assert!((get(NGINX_LATENCY_SMALL_LABEL).data[1][1] - 100.0).abs() < 1e-9);
        assert_eq!(get(NGINX_LATENCY_SMALL_LABEL).data[2][1], 0.0);
        assert_eq!(get(NGINX_LATENCY_LARGE_LABEL).data[1][1], 0.0);
        assert!((get(NGINX_LATENCY_LARGE_LABEL).data[2][1] - 300.0).abs() < 1e-9);
    }
}
