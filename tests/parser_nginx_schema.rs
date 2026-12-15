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

//! nginx captures carrying the real firmware decode blobs.

mod support;

use event_explorer::analysis::{
    build_nginx_agg, build_nginx_diag_summary, build_nginx_request_list, build_nginx_upstream_list,
    nginx_counter_group_bins, nginx_diag_bins, nginx_session_spans, NginxCounterGroup,
    NginxCounterKind, NginxDiagKind,
};
use event_explorer::elog_parser::*;
use support::*;

const CONN: u64 = 0xAAAA;
const WORKER: u64 = (1 << 63) | 1;

fn parse(bytes: &[u8]) -> (NginxProfile, Vec<Provider>) {
    let progress = LoadProgress::default();
    let (_s, _n, _p, _c, _i, _t, _e, nginx, _f, providers, _sc) =
        parse_elog_bytes_with_progress(bytes, &progress).expect("parse nginx capture");
    (nginx, providers)
}

fn request_start(request: u32, uri: &str) -> Vec<u8> {
    Packed::new()
        .u32(request)
        .i64(0)
        .i64(-1)
        .chars("GET", 16)
        .varlen(uri)
        .done()
}

#[test]
fn v1_request_start_decodes_varlen_uri() {
    let bytes = synthetic_elog_nginx_schema(
        NGINX_BLOB_V1,
        &[
            (1_000, CONN, 0, request_start(1, "/f/fa/2051805908.ismv")),
            (
                2_000,
                CONN,
                2,
                Packed::new().u32(1).u16(206).u64(4096).done(),
            ),
        ],
    );
    let (nginx, providers) = parse(&bytes);
    let p = providers.iter().find(|p| p.name == "nginx").unwrap();
    assert!(
        p.schema_divergent_events.is_empty(),
        "{:?}",
        p.schema_divergent_events
    );
    let req = &nginx.requests[&(NGINX_SCHEMA_PID, CONN, 1)];
    assert_eq!(req.method, "GET");
    assert_eq!(req.uri, "/f/fa/2051805908.ismv");
    assert_eq!(req.range_end, -1);
    assert_eq!(req.bytes_sent, Some(4096));
    assert!(req.detail.is_none());
}

/// Every connection-diagnostics event, packed as the firmware emits it.
fn v2_events() -> Vec<NginxSchemaEvent> {
    vec![
        (500, CONN, 200, Packed::new().u16(443).u8(1).done()),
        (
            800,
            CONN,
            300,
            Packed::new()
                .u16(0x0304)
                .u8(0x03)
                .u32(7)
                .chars("TLS_AES_128_GCM_SHA256", 48)
                .chars("http/1.1", 16)
                .done(),
        ),
        (1_000, CONN, 0, request_start(1, "/range/abc?o=1")),
        (
            1_100,
            CONN,
            500,
            Packed::new().u32(1).u8(0).u8(1).u8(3).u32(40).done(),
        ),
        (
            1_200,
            CONN,
            501,
            Packed::new()
                .u32(1)
                .u8(0)
                .u16(1)
                .u8(2)
                .u16(51234)
                .i32(-1)
                .u64(0x1234)
                .chars("peer", 16)
                .varlen("10.0.0.1:80")
                .done(),
        ),
        (
            1_300,
            CONN,
            502,
            Packed::new()
                .u32(1)
                .u8(0)
                .u16(1)
                .u32(0x0100_0000)
                .u16(0)
                .i32(-1)
                .i32(-1)
                .u32(3000)
                .u64(0)
                .done(),
        ),
        (
            1_400,
            CONN,
            3,
            Packed::new().u32(1).varlen("out of fill targets").done(),
        ),
        (
            1_500,
            CONN,
            1,
            Packed::new().u32(1).u16(200).i64(100).u64(0x42).done(),
        ),
        (
            1_600,
            CONN,
            400,
            Packed::new().u16(4).i64(65536).u64(0x42).u8(0).done(),
        ),
        (
            1_700,
            CONN,
            401,
            Packed::new().u8(0).i32(5).i64(65536).u64(0x42).u8(1).done(),
        ),
        (
            2_000,
            CONN,
            2,
            Packed::new()
                .u32(1)
                .u16(200)
                .u64(100)
                .u16(0x1a) // TIMEDOUT|HEADER_SENT|KEEPALIVE
                .u16(0)
                .i64(100)
                .u32(12)
                .u8(1)
                .u8(2)
                .u32(3)
                .u32(8)
                .u32(4)
                .u32(20)
                .u32(9)
                .done(),
        ),
        (
            2_100,
            CONN,
            402,
            Packed::new()
                .u32(2)
                .u16(404)
                .i32(2)
                .chars("open()", 16)
                .done(),
        ),
        (
            3_000,
            CONN,
            201,
            Packed::new().u8(7).u32(2).u64(2000).u32(1500).done(),
        ),
        (
            3_100,
            0xBBBB,
            301,
            Packed::new().u8(4).i32(0).u32(0).i32(60).u32(60000).done(),
        ),
        (
            4_000,
            WORKER,
            600,
            Packed::new()
                .u32(300)
                .u32(190)
                .u32(150)
                .chars("ngx_freebsd_sendfile_chain.c", 48)
                .chars("ngx_http_request.c", 48)
                .chars("ngx_freebsd_sendfile_chain", 64)
                .done(),
        ),
        (
            4_100,
            WORKER,
            601,
            Packed::new()
                .i64(4096)
                .u64(65536)
                .u32(1200)
                .u64(0x42)
                .done(),
        ),
    ]
}

#[test]
fn v2_events_decode_and_fold() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V2, &v2_events());
    let (nginx, providers) = parse(&bytes);
    let p = providers.iter().find(|p| p.name == "nginx").unwrap();
    assert!(
        p.schema_divergent_events.is_empty(),
        "{:?}",
        p.schema_divergent_events
    );
    assert!(p.schema_new_fields.is_empty(), "{:?}", p.schema_new_fields);
    assert_eq!(nginx.events.len(), v2_events().len());

    let req = &nginx.requests[&(NGINX_SCHEMA_PID, CONN, 1)];
    assert_eq!(req.uri, "/range/abc?o=1");
    assert_eq!(req.dev, Some(0x42));
    let d = req.detail.expect("REQUEST_DONE detail");
    assert_eq!(d.flags, 0x1a);
    assert_eq!(d.request_time_ms, 12);
    assert_eq!((d.cache_status, d.upstream_tries), (1, 2));
    assert_eq!((d.busy_events, d.busy_defer_ms), (3, 8));
    assert_eq!((d.aio_reads, d.aio_wait_ms, d.aio_max_ms), (4, 20, 9));
    assert_eq!(req.messages, vec!["out of fill targets".to_string()]);
    let cache = req.cache.as_ref().expect("cache lookup");
    assert_eq!(cache.fas_state, "ENABLE");
    assert_eq!(cache.lock_wait_ms, 40);
    assert_eq!(req.upstream.len(), 1);
    let a = &req.upstream[0];
    assert_eq!(a.peer, "10.0.0.1:80");
    assert_eq!(a.target_type, "peer");
    assert_eq!(a.connect_rc, "AGAIN");
    assert_eq!(a.upstream_session, 0x1234);
    assert_eq!(a.ft, 0x0100_0000);
    assert!(a.end_ts.is_some());

    let missing = &nginx.requests[&(NGINX_SCHEMA_PID, CONN, 2)];
    assert_eq!(missing.open_fail, Some((404, 2, "open()".to_string())));

    let conn = &nginx.conns[&(NGINX_SCHEMA_PID, CONN)];
    assert_eq!(conn.server_port, 443);
    assert_eq!(conn.flags, NGINX_CONN_SSL);
    assert_eq!(conn.close_reason.as_deref(), Some("CLIENT_CLOSED"));
    assert_eq!((conn.requests, conn.bytes_sent), (2, 2000));
    let tls = conn.tls.as_ref().expect("tls");
    assert_eq!(tls.version, 0x0304);
    assert_eq!(tls.cipher, "TLS_AES_128_GCM_SHA256");
    assert_eq!(tls.alpn, "http/1.1");
    assert_eq!(tls.flags, NGINX_TLS_REUSED | NGINX_TLS_KTLS_TX);
    assert_eq!((conn.busy_defers, conn.busy_defer_ms), (1, 4));
    assert_eq!(conn.sendfile_errors, 1);

    let failed = &nginx.conns[&(NGINX_SCHEMA_PID, 0xBBBB)];
    assert_eq!(failed.tls_fail.as_ref().unwrap().kind, "TIMEOUT");

    assert!(nginx.events.iter().any(|e| matches!(
        &e.payload,
        NginxPayload::WorkerStall { stall_ms: 300, func, .. } if func == "ngx_freebsd_sendfile_chain"
    )));
}

#[test]
fn v2_diag_summary_and_series() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V2, &v2_events());
    let (nginx, _) = parse(&bytes);

    let d = build_nginx_diag_summary(&nginx, CAPTURE_START);
    assert_eq!(d.connections, 2);
    assert_eq!(d.close_reasons, vec![("CLIENT_CLOSED".to_string(), 1)]);
    assert_eq!((d.tls_handshakes, d.tls_ktls, d.tls_reused), (1, 1, 1));
    assert_eq!(d.tls_failures, vec![("TIMEOUT".to_string(), 1)]);
    assert_eq!(d.abnormal_requests, vec![("TIMEDOUT".to_string(), 1)]);
    assert_eq!(d.cache_status, vec![("MISS".to_string(), 1)]);
    assert_eq!(d.upstream_failures, vec![("TIMEOUT_CONN".to_string(), 1)]);
    assert_eq!((d.busy_defers, d.busy_defer_ms), (1, 4));
    assert_eq!(d.aio_sync_reads, 1);
    assert_eq!(d.stalls.len(), 1);
    assert_eq!(d.messages, vec![("out of fill targets".to_string(), 1)]);

    let agg = build_nginx_agg(&nginx, CAPTURE_START);
    let kinds: Vec<NginxDiagKind> = nginx_diag_bins(&agg, 0.0, 0.01, 10)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert_eq!(kinds, NginxDiagKind::ALL.to_vec());

    let spans = nginx_session_spans(&nginx, CONN, CAPTURE_START);
    let span = spans.iter().find(|s| s.request == 1).unwrap();
    assert_eq!(
        span.detail(),
        "cache MISS · 2 upstream tries · fill 0x1234 · disk busy 8 ms · aio 20 ms · TIMEDOUT · 1 message"
    );
}

const FILL: u64 = 0xF111;

/// NGINX_SAMPLE values 1..=29 in schema order.
fn v3_sample(scale: u64) -> Vec<u8> {
    let mut p = Packed::new();
    for i in 1..=29u64 {
        p = match i {
            13 | 14 | 22 | 23 | 29 => p.u32((i * scale) as u32),
            _ => p.u64(i * scale),
        };
    }
    p.done()
}

/// One client request filled over an upstream connection, as the
/// upstream-fill integration build logs it.
fn v3_events() -> Vec<NginxSchemaEvent> {
    let attempt_start = |uri: &str| {
        Packed::new()
            .u32(1) // request
            .u8(0) // subrequest
            .u16(1) // attempt
            .u8(2) // connect_rc AGAIN
            .u16(40000)
            .i32(3)
            .u64(FILL)
            .chars("peer", 16)
            .chars("10.0.0.9:443", 64)
            .varlen(uri)
            .done()
    };
    vec![
        (500, CONN, 200, Packed::new().u16(443).u8(1).done()),
        (1_000, CONN, 0, request_start(1, "/live/s_1.cmfv")),
        (
            1_050,
            CONN,
            500,
            Packed::new()
                .u32(1)
                .u8(0)
                .u8(1) // MISS
                .u8(1) // ENABLE
                .u32(0)
                .u8(NGINX_CACHE_LOCK_HOLDER)
                .done(),
        ),
        (1_100, CONN, 501, attempt_start("")),
        (1_150, FILL, 200, Packed::new().u16(443).u8(0x05).done()),
        (1_200, FILL, 501, attempt_start("/live/autofill/1/s_1.cmfv")),
        (
            1_300,
            FILL,
            502,
            Packed::new()
                .u32(1)
                .u8(0)
                .u16(1)
                .u32(0)
                .u16(200)
                .i32(2)
                .i32(150)
                .u32(220)
                .u64(79373)
                .i64(78532)
                .i64(1_795_895_997)
                .i64(1_795_896_001)
                .chars("tag:enc1", 48)
                .done(),
        ),
        (
            1_400,
            CONN,
            2,
            Packed::new()
                .u32(1)
                .u16(200)
                .u64(78532)
                .u32(3)
                .u32(8)
                .u32(4)
                .u32(20)
                .u32(9)
                .u16(NGINX_DONE_HEADER_SENT | NGINX_DONE_KEEPALIVE)
                .u16(0)
                .i64(78532)
                .u32(5)
                .u8(1) // MISS
                .u8(1)
                .done(),
        ),
        (1_500, WORKER, 100, v3_sample(1)),
        (2_500, WORKER, 100, v3_sample(2)),
        (
            1_600,
            WORKER,
            403,
            Packed::new()
                .i64(4096)
                .u64(65536)
                .u32(1200)
                .u64(0x42)
                .done(),
        ),
        (
            1_700,
            WORKER,
            602,
            Packed::new()
                .u32(10)
                .u32(20)
                .u64(4096)
                .i64(1)
                .u8(0)
                .chars("ocadb.cdb", 48)
                .done(),
        ),
    ]
}

#[test]
fn v3_schema_validates_cleanly() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V3, &v3_events());
    let (_, providers) = parse(&bytes);
    let p = providers.iter().find(|p| p.name == "nginx").unwrap();
    assert!(
        p.schema_divergent_events.is_empty(),
        "{:?}",
        p.schema_divergent_events
    );
    assert!(p.schema_new_fields.is_empty(), "{:?}", p.schema_new_fields);
}

#[test]
fn v3_upstream_attempt_joins_fill_session() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V3, &v3_events());
    let (nginx, _) = parse(&bytes);
    assert_eq!(nginx.events.len(), v3_events().len());

    // The fill session gets no request entry of its own.
    assert_eq!(nginx.requests.len(), 1);
    assert_eq!(build_nginx_request_list(&nginx, CAPTURE_START).len(), 1);

    let req = &nginx.requests[&(NGINX_SCHEMA_PID, CONN, 1)];
    let d = req.detail.expect("REQUEST_DONE detail");
    assert!(d.outcome);
    assert_eq!(
        (d.request_time_ms, d.cache_status, d.upstream_tries),
        (5, 1, 1)
    );
    assert_eq!((d.busy_events, d.busy_defer_ms), (3, 8));
    assert_eq!((d.aio_reads, d.aio_wait_ms, d.aio_max_ms), (4, 20, 9));
    assert_eq!(req.upstream.len(), 1);
    let a = &req.upstream[0];
    assert_eq!(a.peer, "10.0.0.9:443");
    assert_eq!(a.upstream_session, FILL);
    assert_eq!(a.client_session, CONN);
    assert_eq!(a.uri, "/live/autofill/1/s_1.cmfv");
    assert_eq!(
        (a.status, a.connect_ms, a.header_ms, a.elapsed_ms),
        (200, 2, 150, 220)
    );
    assert_eq!(a.bytes_received, 79373);
    let resp = a.response.as_ref().expect("upstream response");
    assert_eq!(resp.content_length, 78532);
    assert_eq!(resp.encoder, "tag:enc1");

    let fill = &nginx.conns[&(NGINX_SCHEMA_PID, FILL)];
    assert!(fill.is_upstream());
    assert_eq!(fill.flags, NGINX_CONN_SSL | NGINX_CONN_UPSTREAM);
    assert_eq!(fill.fill_attempts.len(), 1);
    assert_eq!(fill.fill_attempts[0].client_session, CONN);
    assert!(fill.fill_attempts[0].end_ts.is_some());
    assert!(!nginx.conns[&(NGINX_SCHEMA_PID, CONN)].is_upstream());

    let rows = build_nginx_upstream_list(&nginx, CAPTURE_START);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].uri, "/live/autofill/1/s_1.cmfv");

    let d = build_nginx_diag_summary(&nginx, CAPTURE_START);
    assert_eq!((d.connections, d.upstream_conns), (1, 1));
    assert_eq!(d.upstream_header_ms, Some((150, 150, 150)));
    assert_eq!((d.cache_lock_holders, d.cache_lock_timeouts), (1, 0));

    let spans = nginx_session_spans(&nginx, CONN, CAPTURE_START);
    assert_eq!(
        spans[0].detail(),
        "cache MISS · LOCK_HOLDER · 1 upstream try · fill 0xf111 · disk busy 8 ms · aio 20 ms"
    );
}

#[test]
fn v3_worker_events_and_renumbered_aio() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V3, &v3_events());
    let (nginx, _) = parse(&bytes);
    let aio = nginx
        .events
        .iter()
        .find(|e| matches!(e.payload, NginxPayload::AioSyncFallback { .. }))
        .expect("AIO_SYNC_FALLBACK at 403");
    assert_eq!(aio.event_id, EVT_NGINX_AIO_SYNC_FALLBACK);
    assert!(nginx.events.iter().any(|e| matches!(
        &e.payload,
        NginxPayload::DbReopen { failed: false, file, .. } if file == "ocadb.cdb"
    )));
    assert_eq!(
        build_nginx_diag_summary(&nginx, CAPTURE_START).aio_sync_reads,
        1
    );
}

#[test]
fn v3_sample_counters_plot_by_group() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V3, &v3_events());
    let (nginx, _) = parse(&bytes);
    assert_eq!(nginx.sample_fields.len(), 22);
    assert_eq!(nginx.sample_fields[0], "upstream_attempts");
    assert_eq!(nginx.sample_fields[16], "kqueue_change_overflow");
    assert_eq!(nginx.sample_fields[21], "lock_wait_ms_max");
    let NginxPayload::Sample {
        resp_2xx,
        bytes_sent,
        extra,
        ..
    } = &nginx
        .events
        .iter()
        .find(|e| e.event_id == EVT_NGINX_SAMPLE)
        .unwrap()
        .payload
    else {
        unreachable!()
    };
    assert_eq!((*resp_2xx, *bytes_sent), (2, 7));
    let named: Vec<(&str, u64)> = extra
        .iter()
        .map(|(i, v)| (nginx.sample_fields[*i as usize].as_str(), *v))
        .collect();
    assert_eq!(named[0], ("upstream_attempts", 8));
    assert_eq!(named[5], ("upstream_connect_ms_max", 13));
    assert_eq!(named[9], ("conns_open", 17));
    assert_eq!(named[15], ("loop_max_ms", 23));
    assert_eq!(named[20], ("lock_waits", 28));
    assert_eq!(named[21], ("lock_wait_ms_max", 29));

    let agg = build_nginx_agg(&nginx, CAPTURE_START);
    let kind = |n: &str| agg.counters.iter().find(|c| c.name == n).unwrap().kind;
    assert_eq!(kind("upstream_attempts"), NginxCounterKind::Rate);
    assert_eq!(kind("loop_max_ms"), NginxCounterKind::Max);
    assert_eq!(kind("conns_open"), NginxCounterKind::Gauge);

    // Two samples 1 ms apart in one 10 ms bin.
    let label_set = |g| {
        nginx_counter_group_bins(&agg, g, 0.0, 0.01, 1)
            .into_iter()
            .map(|s| (s.label, s.data[0][1]))
            .collect::<Vec<_>>()
    };
    let up = label_set(NginxCounterGroup::Upstream);
    assert_eq!(
        up[0],
        ("upstream_attempts".to_string(), (8.0 + 16.0) / 0.01)
    );
    assert_eq!(up.len(), 5);
    let max = label_set(NginxCounterGroup::MaxLatency);
    let loop_max = max.iter().find(|(l, _)| l == "loop_max_ms").unwrap();
    assert_eq!(loop_max.1, 46.0);
    assert_eq!(max.len(), 5);
    let conns = label_set(NginxCounterGroup::ClientConns);
    let names: Vec<&str> = conns.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(names, ["tls_handshakes", "tls_fails", "conn_accepts"]);
    let workers = label_set(NginxCounterGroup::WorkerEvents);
    let names: Vec<&str> = workers.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        names,
        [
            "sendfile_busy",
            "sendfile_errors",
            "aio_sync_fallbacks",
            "kqueue_change_overflow",
            "cache_hit",
            "cache_miss",
            "cache_lockexp",
            "lock_waits"
        ]
    );
    // One worker: the gauge holds its latest value.
    let open = nginx_counter_group_bins(&agg, NginxCounterGroup::OpenConns, 0.0015, 0.0025, 1);
    assert_eq!(open[0].label, "conns_open");
    assert_eq!(open[0].data[0][1], 17.0);
}

/// One filled request, connection and worker events, as the review's
/// restructured schema (v4) logs them.
fn v4_events() -> Vec<NginxSchemaEvent> {
    let attempt_start = |uri: &str| {
        Packed::new()
            .u32(1) // request
            .u8(0) // subrequest
            .u16(1) // attempt
            .u8(1) // connect_rc AGAIN
            .u16(40000)
            .i32(3)
            .u64(FILL)
            .chars("peer", 16)
            .chars("10.0.0.9:443", 64)
            .varlen(uri)
            .done()
    };
    let u32s = |vals: &[u32]| vals.iter().fold(Packed::new(), |p, &v| p.u32(v)).done();
    let nginx_sample = || (1..=7u64).fold(Packed::new(), |p, v| p.u64(v)).done();
    vec![
        (500, CONN, 200, Packed::new().u16(443).u8(1).done()),
        (1_000, CONN, 0, request_start(1, "/live/s_1.cmfv")),
        (
            1_050,
            CONN,
            500,
            Packed::new()
                .u32(1)
                .u8(0)
                .u8(9) // CACHELOCKEXP
                .u8(1)
                .u32(1000)
                .u8(NGINX_CACHE_LOCK_TIMEOUT)
                .done(),
        ),
        (1_100, CONN, 700, attempt_start("")),
        (1_150, FILL, 200, Packed::new().u16(443).u8(0x05).done()),
        (1_200, FILL, 700, attempt_start("/live/autofill/1/s_1.cmfv")),
        (
            1_300,
            FILL,
            701,
            Packed::new()
                .u32(1)
                .u8(0)
                .u16(1)
                .u32(0x0400_0000) // TIMEOUT_RECV
                .u16(0)
                .i32(2)
                .i32(-1)
                .u32(5000)
                .u64(0)
                .i64(-1)
                .i64(-1)
                .i64(-1)
                .chars("", 48)
                .done(),
        ),
        (
            1_400,
            CONN,
            2,
            Packed::new()
                .u32(1)
                .u16(504)
                .u64(0)
                .u32(3) // sendfile_busy
                .u32(8) // sendfile_defer_ms
                .u32(4) // aio_reads
                .u32(20) // aio_wait_ms
                .u32(9) // aio_wait_ms_max
                .u16(NGINX_DONE_HEADER_SENT)
                .u16(504)
                .i64(-1)
                .u32(5000)
                .u8(9)
                .u16(300) // upstream_attempts
                .done(),
        ),
        (
            1_410,
            CONN,
            5,
            Packed::new().u32(1).varlen("upstream timed out").done(),
        ),
        (
            1_420,
            CONN,
            401,
            Packed::new()
                .u8(2) // SSL
                .i32(0)
                .i64(4096)
                .u64(0x42)
                .u8(1)
                .done(),
        ),
        (
            1_450,
            CONN,
            201,
            Packed::new()
                .u8(7) // PEER_CLOSED
                .u32(1)
                .u64(0)
                .u32(5100)
                .i32(54) // ECONNRESET
                .u8(2) // RECV
                .done(),
        ),
        // Flush 1: every sample. Flush 2: CONN_SAMPLE skipped (all 0).
        (1_500, WORKER, 100, nginx_sample()),
        (1_500, WORKER, 101, u32s(&[2, 1, 0, 1, 0, 7, 0, 3])),
        (1_500, WORKER, 102, u32s(&[4, 6, 2, 1])),
        (1_500, WORKER, 103, u32s(&[5, 2, 1, 0, 30])),
        (1_500, WORKER, 104, u32s(&[2500, 1])),
        (1_500, WORKER, 105, u32s(&[10, 1, 1, 2, 1000])),
        (1_001_500, WORKER, 100, nginx_sample()),
        (1_001_500, WORKER, 101, u32s(&[1, 0, 0, 0, 0, 3, 0, 0])),
        (
            1_600,
            WORKER,
            600,
            Packed::new()
                .u32(350)
                .u32(2436)
                .u32(127)
                .chars("nflx_shod_variables.c", 48)
                .chars("nflx_db_file.c", 48)
                .chars("nflx_shod_variable_next_segment_sizes_json", 64)
                .chars("nflx_db_file_reopen", 64)
                .done(),
        ),
        (
            1_700,
            WORKER,
            601,
            Packed::new()
                .u8(2) // SHORT
                .i32(0)
                .i64(100)
                .chars("ocadb.cdb", 48)
                .done(),
        ),
        (
            1_800,
            WORKER,
            602,
            Packed::new()
                .u32(10)
                .u32(1200)
                .u64(4096)
                .i64(1)
                .chars("ocadb.cdb", 48)
                .done(),
        ),
    ]
}

#[test]
fn v4_schema_validates_cleanly() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V4, &v4_events());
    let (nginx, providers) = parse(&bytes);
    let p = providers.iter().find(|p| p.name == "nginx").unwrap();
    assert!(
        p.schema_divergent_events.is_empty(),
        "{:?}",
        p.schema_divergent_events
    );
    assert!(p.schema_new_fields.is_empty(), "{:?}", p.schema_new_fields);
    assert_eq!(nginx.events.len(), v4_events().len());
}

#[test]
fn v4_renumbered_upstream_and_renamed_done_fields() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V4, &v4_events());
    let (nginx, _) = parse(&bytes);
    assert_eq!(nginx.requests.len(), 1);
    let req = &nginx.requests[&(NGINX_SCHEMA_PID, CONN, 1)];
    let d = req.detail.expect("REQUEST_DONE detail");
    assert!(d.outcome);
    assert_eq!(
        (d.request_time_ms, d.cache_status, d.upstream_tries),
        (5000, 9, 300)
    );
    assert_eq!((d.busy_events, d.busy_defer_ms), (3, 8));
    assert_eq!((d.aio_reads, d.aio_wait_ms, d.aio_max_ms), (4, 20, 9));
    assert_eq!(req.messages, ["upstream timed out"]);
    let c = req.cache.as_ref().unwrap();
    assert_eq!(c.flags, NGINX_CACHE_LOCK_TIMEOUT);

    assert_eq!(req.upstream.len(), 1);
    let a = &req.upstream[0];
    assert_eq!(a.connect_rc, "AGAIN");
    assert_eq!(a.uri, "/live/autofill/1/s_1.cmfv");
    assert_eq!((a.ft, a.elapsed_ms), (0x0400_0000, 5000));
    assert!(a.end_ts.is_some());
    let fill = &nginx.conns[&(NGINX_SCHEMA_PID, FILL)];
    assert_eq!(fill.fill_attempts.len(), 1);
    assert_eq!(fill.fill_attempts[0].client_session, CONN);

    let d = build_nginx_diag_summary(&nginx, CAPTURE_START);
    assert_eq!(d.upstream_failures, vec![("TIMEOUT_RECV".to_string(), 1)]);
    assert_eq!((d.cache_lock_holders, d.cache_lock_timeouts), (0, 1));
    assert_eq!(d.cache_status, vec![("CACHELOCKEXP".to_string(), 1)]);
}

#[test]
fn v4_conn_end_errno_sendfile_kind_and_worker_events() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V4, &v4_events());
    let (nginx, _) = parse(&bytes);
    let conn = &nginx.conns[&(NGINX_SCHEMA_PID, CONN)];
    assert_eq!(conn.close_reason.as_deref(), Some("PEER_CLOSED"));
    assert_eq!(conn.close_errno, Some(54));
    assert_eq!(conn.close_err_source.as_deref(), Some("RECV"));
    assert_eq!(
        conn.close_detail().as_deref(),
        Some("PEER_CLOSED (RECV errno=54)")
    );
    assert_eq!(conn.sendfile_errors, 1);

    let d = build_nginx_diag_summary(&nginx, CAPTURE_START);
    assert_eq!(
        d.close_reasons,
        vec![("PEER_CLOSED (RECV errno=54)".to_string(), 1)]
    );
    assert_eq!(d.sendfile_errors, vec![("SSL errno=0".to_string(), 1)]);
    assert_eq!(d.stalls.len(), 1);
    assert_eq!(
        d.stalls[0].at,
        "nflx_shod_variables.c:2436 (nflx_shod_variable_next_segment_sizes_json)"
    );
    assert_eq!(
        d.stalls[0].since,
        "nflx_db_file.c:127 (nflx_db_file_reopen)"
    );
    assert_eq!((d.db_reopens, d.db_reopen_us_max), (1, 1210));
    assert_eq!(
        d.db_reopen_failures,
        vec![("ocadb.cdb SHORT errno=0".to_string(), 1)]
    );
    let fail = nginx
        .events
        .iter()
        .find(|e| e.event_id == EVT_NGINX_DB_REOPEN_FAIL)
        .expect("DB_REOPEN_FAIL");
    assert!(matches!(
        &fail.payload,
        NginxPayload::DbReopenFail { step, size: 100, .. } if step == "SHORT"
    ));
}

#[test]
fn v4_subsystem_samples_plot_like_v3() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V4, &v4_events());
    let (nginx, _) = parse(&bytes);
    assert_eq!(nginx.sample_fields.len(), 24);
    assert_eq!(nginx.sample_fields[0], "upstream_attempts");
    assert_eq!(nginx.sample_fields[9], "conn_active");
    assert_eq!(nginx.sample_fields[19], "cache_hits");
    let samples = nginx
        .events
        .iter()
        .filter(|e| matches!(e.payload, NginxPayload::Sample { .. }))
        .count();
    assert_eq!(samples, 2);

    let agg = build_nginx_agg(&nginx, CAPTURE_START);
    assert_eq!(agg.samples.len(), 2);
    let series = |n: &str| agg.counters.iter().find(|c| c.name == n).unwrap();
    assert_eq!(series("upstream_attempts").kind, NginxCounterKind::Rate);
    assert_eq!(series("upstream_attempts").summary(), 3);
    assert_eq!(series("upstream_connect_ms_max").summary(), 7);
    assert_eq!(series("conn_active").kind, NginxCounterKind::Gauge);
    assert_eq!(series("loop_work_us_max").kind, NginxCounterKind::Max);
    assert_eq!(series("loop_work_us_max").summary(), 2500);

    let label_set = |g, vx0, vx1| {
        nginx_counter_group_bins(&agg, g, vx0, vx1, 1)
            .into_iter()
            .map(|s| (s.label, s.data[0][1]))
            .collect::<Vec<_>>()
    };
    let up = label_set(NginxCounterGroup::Upstream, 0.0, 0.01);
    assert_eq!(up[0], ("upstream_attempts".to_string(), 2.0 / 0.01));
    let max = label_set(NginxCounterGroup::MaxLatency, 0.0, 0.01);
    assert!(max.contains(&("loop_work_us_max (ms)".to_string(), 2.5)));
    assert!(max.contains(&("cache_lock_wait_ms_max".to_string(), 1000.0)));
    let conns = label_set(NginxCounterGroup::ClientConns, 0.0, 0.01);
    let names: Vec<&str> = conns.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(names, ["conn_accepts", "tls_handshakes", "tls_failures"]);
    let workers = label_set(NginxCounterGroup::WorkerEvents, 0.0, 0.01);
    assert!(workers
        .iter()
        .any(|(l, v)| l == "sendfile_busy_retries" && *v == 500.0));

    // conn_active holds 6 after the first flush, then reads 0 from the
    // second flush, whose CONN_SAMPLE was skipped.
    let open = |vx0, vx1| label_set(NginxCounterGroup::OpenConns, vx0, vx1);
    let held = open(0.0016, 1.0);
    assert_eq!(held[0].0, "conn_active");
    assert!((held[0].1 - 6.0).abs() < 1e-9);
    assert!(open(1.002, 1.003).is_empty());
}

/// ocafw #6323's schema (v5): a connection plus one CONN_DUMP per worker.
fn v5_events() -> Vec<NginxSchemaEvent> {
    let dump = |conns: u32, requests: u32, dump_us: u32| {
        Packed::new().u32(conns).u32(requests).u32(dump_us).done()
    };
    vec![
        (500, CONN, 200, Packed::new().u16(443).u8(1).done()),
        (1_000, CONN, 0, request_start(1, "/range/abc")),
        (2_000, WORKER + 1, 202, dump(0, 0, 3)),
        (2_100, WORKER, 202, dump(40, 12, 850)),
        (
            3_000,
            CONN,
            201,
            Packed::new()
                .u8(7)
                .u32(1)
                .u64(4096)
                .u32(2)
                .i32(0)
                .u8(0)
                .done(),
        ),
    ]
}

#[test]
fn v5_conn_dump_decodes_per_worker() {
    let bytes = synthetic_elog_nginx_schema(NGINX_BLOB_V5, &v5_events());
    let (nginx, providers) = parse(&bytes);
    let p = providers.iter().find(|p| p.name == "nginx").unwrap();
    assert!(
        p.schema_divergent_events.is_empty(),
        "{:?}",
        p.schema_divergent_events
    );
    assert!(p.schema_new_fields.is_empty(), "{:?}", p.schema_new_fields);
    assert_eq!(nginx.events.len(), v5_events().len());

    let dumps: Vec<_> = nginx
        .events
        .iter()
        .filter(|e| e.event_id == EVT_NGINX_CONN_DUMP)
        .collect();
    assert_eq!(dumps.len(), 2);
    assert_eq!(dumps[1].session_id, WORKER);
    assert!(matches!(
        dumps[1].payload,
        NginxPayload::ConnDump {
            conns: 40,
            requests: 12,
            dump_us: 850
        }
    ));
    assert!(!nginx.conns.contains_key(&(NGINX_SCHEMA_PID, WORKER)));
    let conn = &nginx.conns[&(NGINX_SCHEMA_PID, CONN)];
    assert_eq!(conn.close_reason.as_deref(), Some("PEER_CLOSED"));

    let d = build_nginx_diag_summary(&nginx, CAPTURE_START);
    let rows: Vec<_> = d
        .conn_dumps
        .iter()
        .map(|c| (c.session_id, c.conns, c.requests, c.dump_us))
        .collect();
    assert_eq!(rows, [(WORKER + 1, 0, 0, 3), (WORKER, 40, 12, 850)]);
}
