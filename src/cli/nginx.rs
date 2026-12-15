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

#[allow(unused_imports)]
use super::*;

fn fmt_bytes(n: Option<u64>) -> String {
    match n {
        Some(v) => format!("{v}"),
        None => "-".into(),
    }
}

fn fmt_dur(s: Option<f64>) -> String {
    match s {
        Some(v) => format!("{v:.3}"),
        None => "-".into(),
    }
}

/// List nginx HTTP requests seen in the capture.
pub fn cmd_nginx(prof: &NginxProfile, capture_start: u64) {
    if prof.is_empty() {
        println!("No nginx data in this capture.");
        return;
    }
    let rows = build_nginx_request_list(prof, capture_start);
    let done = rows.iter().filter(|r| r.duration_s.is_some()).count();
    println!(
        "=== nginx requests ({} requests, {} completed) ===",
        rows.len(),
        done
    );
    println!(
        "{:>10} {:>18} {:>8} {:<6} {:<6} {:>10} {:>12} {:>10} {:<12} {:>5} {:<12}  uri",
        "start_s",
        "session",
        "request",
        "method",
        "status",
        "dur_s",
        "ttfb_s",
        "bytes",
        "cache",
        "tries",
        "flags"
    );
    for r in rows {
        let dash = |s: &str| {
            if s.is_empty() {
                "-".to_string()
            } else {
                s.to_string()
            }
        };
        // Keepalive/header-sent are the normal case; show only the rest.
        let flags: Vec<&str> = r
            .flags
            .split('|')
            .filter(|f| !f.is_empty() && *f != "KEEPALIVE" && *f != "HEADER_SENT")
            .collect();
        println!(
            "{:>10.3} {:>18} {:>8} {:<6} {:<6} {:>10} {:>12} {:>10} {:<12} {:>5} {:<12}  {}",
            r.start_s,
            format!("{:#x}", r.session_id),
            r.request,
            r.method,
            r.status
                .map(|s| s.to_string())
                .unwrap_or_else(|| "-".into()),
            fmt_dur(r.duration_s),
            fmt_dur(r.ttfb_s),
            fmt_bytes(r.bytes_sent),
            dash(&r.cache),
            if r.upstream_tries == 0 {
                "-".to_string()
            } else {
                r.upstream_tries.to_string()
            },
            dash(&flags.join("|")),
            r.uri,
        );
        for m in &r.messages {
            println!("{:>10}   message: {m}", "");
        }
    }
}

fn print_counts(title: &str, rows: &NginxCounts) {
    if rows.is_empty() {
        return;
    }
    println!("  {title}:");
    for (k, n) in rows {
        println!("    {n:>10}  {k}");
    }
}

/// Capture-wide rollup of nginx connection, TLS, disk, cache, upstream
/// and worker events.
pub fn cmd_nginx_diag(prof: &NginxProfile, capture_start: u64) {
    if prof.is_empty() {
        println!("No nginx data in this capture.");
        return;
    }
    let d = build_nginx_diag_summary(prof, capture_start);

    println!("=== nginx connections ({}) ===", d.connections);
    print_counts("close reasons", &d.close_reasons);
    if d.tls_handshakes > 0 {
        println!(
            "  TLS handshakes: {} ({} kTLS, {} resumed)",
            d.tls_handshakes, d.tls_ktls, d.tls_reused
        );
        if let Some((p50, p90, max)) = d.tls_handshake_ms {
            println!("  TLS handshake ms (accept->done): p50 {p50}  p90 {p90}  max {max}");
        }
        print_counts("TLS versions", &d.tls_versions);
    }
    print_counts("TLS handshake failures", &d.tls_failures);

    println!();
    println!("=== nginx requests ({}) ===", d.requests);
    print_counts("abnormal completions", &d.abnormal_requests);
    print_counts("cache status", &d.cache_status);
    if d.cache_lock_waits > 0 {
        println!(
            "  cache lock waits: {} (max {} ms)",
            d.cache_lock_waits, d.cache_lock_wait_ms_max
        );
    }
    if d.cache_lock_holders > 0 || d.cache_lock_timeouts > 0 {
        println!(
            "  cache lock holders: {}  timeouts: {}",
            d.cache_lock_holders, d.cache_lock_timeouts
        );
    }
    if d.upstream_attempts > 0 {
        println!(
            "  upstream attempts: {} ({} fill connections)",
            d.upstream_attempts, d.upstream_conns
        );
        for (label, v) in [
            ("connect", d.upstream_connect_ms),
            ("header", d.upstream_header_ms),
            ("elapsed", d.upstream_elapsed_ms),
        ] {
            if let Some((p50, p90, max)) = v {
                println!("  upstream {label} ms: p50 {p50}  p90 {p90}  max {max}");
            }
        }
        print_counts("upstream status", &d.upstream_status);
    }
    print_counts("upstream attempt failures", &d.upstream_failures);
    print_counts("messages", &d.messages);

    println!();
    println!("=== nginx disk ===");
    println!(
        "  sendfile EBUSY deferrals: {} ({} ms of back-off)",
        d.busy_defers, d.busy_defer_ms
    );
    print_counts("sendfile errors", &d.sendfile_errors);
    print_counts("file open failures", &d.open_failures);
    if d.aio_sync_reads > 0 {
        println!(
            "  blocking aio reads: {} (total {:.1} ms, max {:.1} ms)",
            d.aio_sync_reads,
            d.aio_sync_read_us as f64 / 1000.0,
            d.aio_sync_read_us_max as f64 / 1000.0
        );
    }

    let agg = build_nginx_agg(prof, capture_start);
    if !agg.counters.is_empty() {
        println!();
        println!("=== nginx sample counters (all workers) ===");
        for c in &agg.counters {
            let how = match c.kind {
                NginxCounterKind::Rate => "total",
                NginxCounterKind::Max => "max",
                NginxCounterKind::Gauge => "peak",
            };
            println!("  {:>12}  {:<5} {}", c.summary(), how, c.name);
        }
    }

    if d.db_reopens > 0 || !d.db_reopen_failures.is_empty() {
        println!();
        println!("=== nginx db reloads ({}) ===", d.db_reopens);
        if d.db_reopens > 0 {
            println!(
                "  slowest open+init: {:.1} ms",
                d.db_reopen_us_max as f64 / 1000.0
            );
        }
        print_counts("reload failures", &d.db_reopen_failures);
    }

    if !d.conn_dumps.is_empty() {
        println!();
        println!("=== nginx state dumps ({}) ===", d.conn_dumps.len());
        for c in &d.conn_dumps {
            let per_conn = if c.conns == 0 {
                "-".to_string()
            } else {
                format!("{:.1}", c.dump_us as f64 / c.conns as f64)
            };
            println!(
                "  {:>10.3}  {:#x}  tid {:<8} {:>6} conns {:>6} requests {:>8} us  {} us/conn",
                c.ts_s, c.session_id, c.tid, c.conns, c.requests, c.dump_us, per_conn
            );
        }
    }

    println!();
    println!("=== nginx worker stalls ({}) ===", d.stalls.len());
    for s in &d.stalls {
        println!(
            "  {:>10.3}  tid {:<8} {:>6} ms  {}  since {}",
            s.ts_s, s.tid, s.stall_ms, s.at, s.since
        );
    }
}

/// One row per nginx connection with its lifecycle and TLS details.
pub fn cmd_nginx_conns(prof: &NginxProfile, capture_start: u64) {
    let conns = nginx_conn_list(prof);
    if conns.is_empty() {
        println!("No nginx connection events in this capture.");
        return;
    }
    let rel = |ts: Option<u64>| {
        ts.map(|t| format!("{:.3}", t.saturating_sub(capture_start) as f64 / 1e6))
            .unwrap_or_else(|| "-".into())
    };
    println!("=== nginx connections ({}) ===", conns.len());
    println!(
        "{:>18} {:<8} {:>10} {:>10} {:>5} {:<18} {:>5} {:>12} {:>8} {:>6} {:>6} {:<16}  tls",
        "session",
        "kind",
        "start_s",
        "end_s",
        "port",
        "close",
        "reqs",
        "bytes",
        "dur_ms",
        "busy",
        "sferr",
        "error"
    );
    for c in conns {
        let tls = match (&c.tls, &c.tls_fail) {
            (Some(t), _) => {
                let flags = nginx_tls_flag_names(t.flags);
                format!(
                    "{} {} alpn={} {}ms{}",
                    nginx_tls_version_name(t.version),
                    t.cipher,
                    if t.alpn.is_empty() { "-" } else { &t.alpn },
                    t.handshake_ms,
                    if flags.is_empty() {
                        String::new()
                    } else {
                        format!(" {flags}")
                    }
                )
            }
            (None, Some(f)) => format!(
                "FAILED {} ssl_error={} reason={} errno={} after {}ms",
                f.kind, f.ssl_error, f.reason, f.sys_errno, f.handshake_ms
            ),
            (None, None) if c.flags & NGINX_CONN_SSL != 0 => "(ssl)".into(),
            (None, None) => "-".into(),
        };
        let tls = match c.fill_attempts.iter().rev().find(|a| !a.peer.is_empty()) {
            Some(a) => format!("{tls}  peer={} attempts={}", a.peer, c.fill_attempts.len()),
            None if c.is_upstream() => format!("{tls}  attempts={}", c.fill_attempts.len()),
            None => tls,
        };
        println!(
            "{:>18} {:<8} {:>10} {:>10} {:>5} {:<18} {:>5} {:>12} {:>8} {:>6} {:>6} {:<16}  {}",
            format!("{:#x}", c.session_id),
            if c.is_upstream() {
                "upstream"
            } else {
                "client"
            },
            rel(c.start_ts),
            rel(c.end_ts),
            if c.server_port == 0 {
                "-".to_string()
            } else {
                c.server_port.to_string()
            },
            c.close_reason.as_deref().unwrap_or("-"),
            c.requests,
            c.bytes_sent,
            c.duration_ms,
            c.busy_defers,
            c.sendfile_errors,
            match (&c.close_err_source, c.close_errno) {
                (Some(src), Some(errno)) if src != "NONE" || errno != 0 => {
                    format!("{src} errno={errno}")
                }
                _ => "-".to_string(),
            },
            tls,
        );
    }
}

/// Dump the System-tab aggregate series (bytes/sec, status mix) as TSV.
pub fn cmd_nginx_stats(prof: &NginxProfile, capture_start: u64) {
    if prof.is_empty() {
        println!("No nginx data in this capture.");
        return;
    }
    let agg = build_nginx_agg(prof, capture_start);
    if agg.completions.is_empty() && agg.samples.is_empty() {
        println!("No completed nginx requests in this capture.");
        return;
    }
    let vx0 = 0.0;
    let mut vx1 = agg
        .samples
        .last()
        .map(|s| s.ts_s)
        .or_else(|| agg.completions.last().map(|c| c.ts_s))
        .unwrap_or(1.0);
    if vx1 <= vx0 {
        vx1 = 1.0;
    }
    let gbps = nginx_bytes_gbps_bins(&agg, vx0, vx1, crate::app::STACK_BINS);
    println!("=== nginx completion Gb/s ===");
    for p in &gbps {
        println!("{:>10.3}  {:>14.3}", p[0], p[1]);
    }
    let status = nginx_status_bins(&agg, vx0, vx1, crate::app::STACK_BINS);
    if !status.is_empty() {
        println!();
        println!("=== nginx status mix (responses/sec) ===");
        print!("{:>10}", "t(s)");
        for s in &status {
            print!("  {:>10}", s.label);
        }
        println!();
        let n = status.first().map(|s| s.data.len()).unwrap_or(0);
        for i in 0..n {
            print!("{:>10.3}", status[0].data[i][0]);
            for s in &status {
                print!("  {:>10.1}", s.data[i][1]);
            }
            println!();
        }
    }
    for group in NginxCounterGroup::ALL {
        let series = nginx_counter_group_bins(&agg, group, vx0, vx1, crate::app::STACK_BINS);
        if series.is_empty() {
            continue;
        }
        println!();
        println!("=== {} ({}) ===", group.label(), group.unit());
        print!("{:>10}", "t(s)");
        for s in &series {
            print!("  {:>12}", s.label);
        }
        println!();
        for i in 0..series[0].data.len() {
            print!("{:>10.3}", series[0].data[i][0]);
            for s in &series {
                print!("  {:>12.1}", s.data[i][1]);
            }
            println!();
        }
    }
    let lat = nginx_latency_mean_bins(&agg, vx0, vx1, crate::app::STACK_BINS);
    if !lat.is_empty() {
        println!();
        println!("=== nginx latency mean (ms) ===");
        print!("{:>10}", "t(s)");
        for s in &lat {
            print!("  {:>10}", s.label);
        }
        println!();
        let n = lat.first().map(|s| s.data.len()).unwrap_or(0);
        for i in 0..n {
            print!("{:>10.3}", lat[0].data[i][0]);
            for s in &lat {
                print!("  {:>10.1}", s.data[i][1]);
            }
            println!();
        }
    }
}

/// One row per upstream (fill) attempt: client request, fill session,
/// phase times, outcome and the path fetched.
pub fn cmd_nginx_upstream(prof: &NginxProfile, capture_start: u64) {
    let rows = build_nginx_upstream_list(prof, capture_start);
    if rows.is_empty() {
        println!("No nginx upstream attempts in this capture.");
        return;
    }
    let ms = |v: i32| {
        if v < 0 {
            "-".to_string()
        } else {
            v.to_string()
        }
    };
    println!("=== nginx upstream attempts ({}) ===", rows.len());
    println!(
        "{:>10} {:>18} {:>8} {:>3} {:>18} {:<22} {:<8} {:>6} {:>7} {:>8} {:>6} {:>10} {:<16} {:<24}  uri",
        "start_s",
        "client",
        "request",
        "try",
        "fill",
        "peer",
        "connect",
        "conn_ms",
        "hdr_ms",
        "total_ms",
        "status",
        "rx",
        "ft",
        "encoder"
    );
    for r in rows {
        let a = &r.attempt;
        let session = |s: u64| {
            if s == 0 {
                "-".to_string()
            } else {
                format!("{s:#x}")
            }
        };
        let ft = nginx_upstream_ft_names(a.ft);
        let done = a.end_ts.is_some();
        println!(
            "{:>10.3} {:>18} {:>8} {:>3} {:>18} {:<22} {:<8} {:>6} {:>7} {:>8} {:>6} {:>10} {:<16} {:<24}  {}",
            r.start_s,
            session(a.client_session),
            a.request,
            format!("{}{}", a.attempt, if a.subrequest { "s" } else { "" }),
            session(a.upstream_session),
            if a.peer.is_empty() { "-" } else { &a.peer },
            if a.connect_rc.is_empty() {
                "-"
            } else {
                &a.connect_rc
            },
            if done { ms(a.connect_ms) } else { "-".into() },
            if done { ms(a.header_ms) } else { "-".into() },
            if done {
                a.elapsed_ms.to_string()
            } else {
                "open".into()
            },
            if done && a.status != 0 {
                a.status.to_string()
            } else {
                "-".into()
            },
            if done {
                a.bytes_received.to_string()
            } else {
                "-".into()
            },
            if ft.is_empty() { "-" } else { &ft },
            a.response
                .as_ref()
                .map(|x| x.encoder.as_str())
                .filter(|e| !e.is_empty())
                .unwrap_or("-"),
            r.uri,
        );
    }
}

/// Dump nginx lifecycle events, optionally filtered to one session.
pub fn cmd_nginx_events(prof: &NginxProfile, capture_start: u64, session: Option<u64>) {
    if prof.events.is_empty() {
        println!("No nginx events in this capture.");
        return;
    }
    let mut n = 0usize;
    for e in &prof.events {
        if let Some(sid) = session {
            if e.session_id != sid {
                continue;
            }
        }
        n += 1;
        let t = e.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        let detail = nginx_event_detail(&e.payload, &prof.sample_fields);
        println!(
            "{:>10.6}  {:#x}  {}  {}",
            t,
            e.session_id,
            nginx_event_name(e.event_id),
            detail
        );
    }
    if n == 0 {
        println!("No matching nginx events.");
    }
}

/// `CONN_START` flags as `A|B`.
fn conn_flag_names(flags: u8) -> String {
    let mut f = Vec::new();
    if flags & NGINX_CONN_SSL != 0 {
        f.push("SSL");
    }
    if flags & NGINX_CONN_PROXY_PROTOCOL != 0 {
        f.push("PROXY_PROTOCOL");
    }
    if flags & NGINX_CONN_UPSTREAM != 0 {
        f.push("UPSTREAM");
    }
    f.join("|")
}

/// One-line `key=value` rendering of an nginx event payload.
/// `sample_fields` names the extra `NGINX_SAMPLE` counters.
pub fn nginx_event_detail(p: &NginxPayload, sample_fields: &[String]) -> String {
    match p {
        NginxPayload::RequestStart {
            request,
            range_start,
            range_end,
            method,
            uri,
        } => format!("{method} {uri} request={request} range={range_start}-{range_end}"),
        NginxPayload::ResponseHeaders {
            request,
            status,
            content_length,
            dev,
        } => {
            let mut s = format!("request={request} status={status} content_length={content_length}");
            if let Some(dev) = dev {
                s.push_str(&format!(" dev={dev}"));
            }
            s
        }
        NginxPayload::RequestDone {
            request,
            status,
            bytes_sent,
            detail,
        } => {
            let mut s = format!("request={request} status={status} bytes_sent={bytes_sent}");
            if let Some(d) = detail {
                if d.outcome {
                    s.push_str(&format!(
                        " flags={} err_status={} content_length={} time={}ms cache={} tries={}",
                        nginx_done_flag_names(d.flags),
                        d.err_status,
                        d.content_length,
                        d.request_time_ms,
                        nginx_cache_status_name(d.cache_status),
                        d.upstream_tries,
                    ));
                }
                s.push_str(&format!(
                    " busy={}/{}ms aio={}/{}ms/max {}ms",
                    d.busy_events, d.busy_defer_ms, d.aio_reads, d.aio_wait_ms, d.aio_max_ms
                ));
            }
            s
        }
        NginxPayload::RequestMessage { request, msg } => format!("request={request} {msg}"),
        NginxPayload::Sample {
            resp_1xx,
            resp_2xx,
            resp_3xx,
            resp_4xx,
            resp_5xx,
            resp_other,
            bytes_sent,
            extra,
        } => {
            let mut s = format!(
                "1xx={resp_1xx} 2xx={resp_2xx} 3xx={resp_3xx} 4xx={resp_4xx} 5xx={resp_5xx} other={resp_other} bytes_sent={bytes_sent}"
            );
            for (idx, v) in extra {
                let name = sample_fields
                    .get(*idx as usize)
                    .map(String::as_str)
                    .unwrap_or("?");
                s.push_str(&format!(" {name}={v}"));
            }
            s
        }
        NginxPayload::Counters { extra } => extra
            .iter()
            .map(|(idx, v)| {
                let name = sample_fields
                    .get(*idx as usize)
                    .map(String::as_str)
                    .unwrap_or("?");
                format!("{name}={v}")
            })
            .collect::<Vec<_>>()
            .join(" "),
        NginxPayload::ConnStart { server_port, flags } => {
            format!("port={server_port} flags={}", conn_flag_names(*flags))
        }
        NginxPayload::ConnEnd {
            reason,
            requests,
            bytes_sent,
            duration_ms,
            sys_errno,
            err_source,
        } => {
            let mut s = format!(
                "reason={reason} requests={requests} bytes_sent={bytes_sent} duration={duration_ms}ms"
            );
            if let (Some(errno), Some(src)) = (sys_errno, err_source) {
                s.push_str(&format!(" errno={errno} err_source={src}"));
            }
            s
        }
        NginxPayload::ConnDump {
            conns,
            requests,
            dump_us,
        } => format!("conns={conns} requests={requests} dump={dump_us}us"),
        NginxPayload::TlsHandshakeDone(t) => format!(
            "{} {} alpn={} flags={} handshake={}ms",
            nginx_tls_version_name(t.version),
            t.cipher,
            t.alpn,
            nginx_tls_flag_names(t.flags),
            t.handshake_ms
        ),
        NginxPayload::TlsHandshakeFail(f) => format!(
            "kind={} ssl_error={} reason={} errno={} after={}ms",
            f.kind, f.ssl_error, f.reason, f.sys_errno, f.handshake_ms
        ),
        NginxPayload::SendfileBusyDefer {
            delay_ms,
            file_pos,
            dev,
            ktls,
        } => format!("delay={delay_ms}ms offset={file_pos} dev={dev} ktls={ktls}"),
        NginxPayload::SendfileError {
            kind,
            sys_errno,
            file_pos,
            dev,
            ktls,
        } => format!("kind={kind} errno={sys_errno} offset={file_pos} dev={dev} ktls={ktls}"),
        NginxPayload::FileOpenFail {
            request,
            status,
            sys_errno,
            syscall,
        } => format!("request={request} {syscall} errno={sys_errno} status={status}"),
        NginxPayload::CacheLookup(c) => {
            let mut s = format!(
                "request={} cache={} fas={} lock_wait={}ms",
                c.request,
                nginx_cache_status_name(c.cache_status),
                c.fas_state,
                c.lock_wait_ms,
            );
            if c.flags != 0 {
                s.push_str(&format!(" flags={}", nginx_cache_lookup_flag_names(c.flags)));
            }
            s.push_str(&format!(" subrequest={}", c.subrequest));
            s
        }
        NginxPayload::UpstreamAttemptStart {
            request,
            subrequest,
            attempt,
            connect_rc,
            local_port,
            dns_ms,
            upstream_session,
            target_type,
            peer,
            uri,
        } => {
            let mut s = format!(
                "request={request} attempt={attempt} peer={peer} target={target_type} connect={connect_rc} lport={local_port} dns={dns_ms}ms tcp_session={upstream_session:#x} subrequest={subrequest}"
            );
            if !uri.is_empty() {
                s.push_str(&format!(" uri={uri}"));
            }
            s
        }
        NginxPayload::UpstreamAttemptEnd {
            request,
            subrequest,
            attempt,
            ft,
            status,
            connect_ms,
            header_ms,
            elapsed_ms,
            bytes_received,
            response,
        } => {
            let mut s = format!(
                "request={request} attempt={attempt} ft={} status={status} connect={connect_ms}ms header={header_ms}ms elapsed={elapsed_ms}ms rx={bytes_received} subrequest={subrequest}",
                nginx_upstream_ft_names(*ft)
            );
            if let Some(r) = response {
                s.push_str(&format!(
                    " content_length={} last_modified={} date={} encoder={}",
                    r.content_length, r.last_modified, r.date, r.encoder
                ));
            }
            s
        }
        NginxPayload::WorkerStall {
            stall_ms,
            file,
            line,
            prev_file,
            prev_line,
            func,
            prev_func,
        } => {
            let mut s =
                format!("stall={stall_ms}ms at {file}:{line} ({func}) since {prev_file}:{prev_line}");
            if !prev_func.is_empty() {
                s.push_str(&format!(" ({prev_func})"));
            }
            s
        }
        NginxPayload::AioSyncFallback {
            offset,
            size,
            read_us,
            dev,
        } => format!("size={size} offset={offset} read={read_us}us dev={dev}"),
        NginxPayload::UpstreamHeaders {
            request,
            subrequest,
            attempt,
            status,
            content_length,
            last_modified,
            date,
            encoder,
        } => format!(
            "request={request} attempt={attempt} status={status} content_length={content_length} last_modified={last_modified} date={date} encoder={encoder} subrequest={subrequest}"
        ),
        NginxPayload::DbReopen {
            open_us,
            init_us,
            size,
            mtime,
            failed,
            file,
        } => format!(
            "{file} {}: open={open_us}us init={init_us}us size={size} mtime={mtime}",
            if *failed { "ERROR" } else { "RELOADED" }
        ),
        NginxPayload::DbReopenFail {
            step,
            sys_errno,
            size,
            file,
        } => format!("{file} FAILED at {step}: errno={sys_errno} size={size}"),
    }
}

/// Display name for an nginx event id.
pub fn nginx_event_name(event_id: u32) -> &'static str {
    NGINX_EVENT_NAMES
        .iter()
        .find(|(id, _)| *id == event_id)
        .map(|(_, name)| *name)
        .unwrap_or("UNKNOWN")
}
