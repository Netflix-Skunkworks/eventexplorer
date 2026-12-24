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
use std::collections::BTreeMap;

/// One RING_STATE / RING_REPOINT as `ellarings` and `ellaevents` print it.
fn ring_detail(p: &EllaPayload) -> Option<String> {
    Some(match p {
        EllaPayload::RingState(payload_data) => { let RingStateData {
            phase,
            reason,
            instance_id,
            channel_id,
            ring_id,
            old_ring_id,
            old_slots,
            new_slots,
            slot_size,
            depth,
            rate_pps,
            chain,
            consumers,
            position,
            held_kb,
            arena_used_kb,
            rings,
            zone,
            zone_wanted,
            fill,
            ring_index,
        } = &**payload_data;
            let ring = if *old_ring_id != 0 {
                format!("{old_ring_id}->{ring_id}")
            } else {
                ring_id.to_string()
            };
            format!(
                "{} reason={} instance={instance_id} channel={channel_id} ring={ring} index={ring_index} slots={old_slots}->{new_slots}x{slot_size} depth={depth} pps={rate_pps} chain={chain} consumers={consumers} pos={position} zone={}/{} fill={} held_kb={held_kb} arena_kb={arena_used_kb} rings={rings}",
                ella_ring_phase_name(*phase),
                ella_ring_reason_name(*reason),
                ella_ring_zone_name(*zone),
                ella_ring_zone_name(*zone_wanted),
                ella_ring_fill_name(*fill)
            )
        }
        EllaPayload::RingRepoint {
            action,
            instance_id,
            channel_id,
            old_ring_id,
            ring_id,
            old_fill,
            fill,
            old_ring_index,
            ring_index,
        } => format!(
            "REPOINT {} instance={instance_id} channel={channel_id} ring={old_ring_id}->{ring_id} index={old_ring_index}->{ring_index} fill={}->{}",
            ella_ring_repoint_name(*action),
            ella_ring_fill_name(*old_fill),
            ella_ring_fill_name(*fill)
        ),
        _ => return None,
    })
}

/// Dump the in-process ring lifecycle (RING_REGISTRY, RING_STATE,
/// RING_REPOINT), optionally for one channel id.
pub fn cmd_ella_rings(prof: &EllaProfile, capture_start: u64, channel: Option<u32>) {
    let mut n = 0usize;
    for e in &prof.events {
        let detail = match &e.payload {
            EllaPayload::RingRegistry { .. } if channel.is_none() => payload_detail(&e.payload),
            EllaPayload::RingState(_) | EllaPayload::RingRepoint { .. } => {
                let channel_id = match &e.payload {
                    EllaPayload::RingState(d) => d.channel_id,
                    EllaPayload::RingRepoint { channel_id, .. } => *channel_id,
                    _ => unreachable!(),
                };
                if channel.is_some_and(|c| c != channel_id) {
                    continue;
                }
                ring_detail(&e.payload).unwrap_or_default()
            }
            _ => continue,
        };
        n += 1;
        let t = e.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        println!(
            "{:>10.6}  {:<8}  {:<13}  {}",
            t,
            prof.node_cli_prefix(e.provider_id),
            ella_relay_event_name(e.event_id),
            detail
        );
    }
    if n == 0 {
        println!("No RING_REGISTRY / RING_STATE / RING_REPOINT events in this capture.");
    }
}

fn payload_detail(p: &EllaPayload) -> String {
    match p {
        EllaPayload::InstanceAttach { instance_id, side } => {
            format!("instance={instance_id} side={}", ella_side_name(*side))
        }
        EllaPayload::NodeInfo { role, version } => {
            format!("role={} version={version}", ella_role_name(*role))
        }
        EllaPayload::ProcessInfo { version } => format!("version={version}"),
        EllaPayload::NodeIdentity { relay_id } => format!("relay_id={relay_id}"),
        EllaPayload::RingRegistry {
            max_rings,
            arena_kb,
            slot_size,
            start_slots,
            max_slots,
            buffer_ms,
            workers,
        } => format!(
            "max_rings={max_rings} arena_kb={arena_kb} slot_size={slot_size} slots={start_slots}-{max_slots} buffer_ms={buffer_ms} workers={workers}"
        ),
        EllaPayload::RingState(_) | EllaPayload::RingRepoint { .. } => {
            ring_detail(p).unwrap_or_default()
        }
        EllaPayload::ControlDrop {
            instance_id,
            msg_type,
            depth,
            capacity,
            dropped,
        } => format!(
            "instance={instance_id} msg={} depth={depth}/{capacity} dropped={dropped}",
            ella_fanout_message_type_name(*msg_type)
        ),
        EllaPayload::SessionCreate {
            channel_name,
            version,
            instance_id,
        } => format!("channel={channel_name} v{version} instance={instance_id}"),
        EllaPayload::SessionDestroy => String::new(),
        EllaPayload::ChannelState {
            state,
            reason,
            instance_id,
            subscribers,
        } => format!(
            "{} reason={} instance={instance_id} subs={subscribers}",
            ella_lifecycle_state_name(*state),
            ella_lifecycle_reason_name(*reason)
        ),
        EllaPayload::ChannelDestroyed {
            reason,
            instance_id,
            subscribers,
            late_packets,
            late_bytes,
        } => format!(
            "reason={} instance={instance_id} subs={subscribers} late_packets={late_packets} late_bytes={late_bytes}",
            ella_destroy_reason_name(*reason)
        ),
        EllaPayload::ChannelIdAssigned {
            instance_id,
            channel_id,
        } => format!("instance={instance_id} channel_id={channel_id}"),
        EllaPayload::ChannelSubscriber {
            state,
            reason,
            instance_id,
            subscriber_address,
            subscriber_port,
            subscribers,
        } => format!(
            "{} reason={} instance={instance_id} {subscriber_address}:{subscriber_port} subs={subscribers}",
            ella_subscriber_state_name(*state),
            ella_subscriber_reason_name(*reason)
        ),
        EllaPayload::SubscriberClient(payload_data) => { let SubscriberClientData {
            instance_id,
            client_id,
            subscriber_address,
            subscriber_port,
            pbcid,
        } = &**payload_data; format!(
            "instance={instance_id} client={client_id} {subscriber_address}:{subscriber_port} pbcid={pbcid}"
        ) },
        EllaPayload::SubscriberJoin(payload_data) => { let SubscriberJoinData {
            instance_id,
            sub_id,
            client_id,
            request_id,
            subscriber_address,
            subscriber_port,
            pending_ms,
            replay,
            pbcid,
        } = &**payload_data; format!(
            "instance={instance_id} sub={sub_id} client={client_id} request={request_id} {subscriber_address}:{subscriber_port} pending_ms={pending_ms} replay={} pbcid={pbcid}",
            *replay as u8
        ) },
        EllaPayload::SubscriberLeave {
            instance_id,
            sub_id,
            reason,
            duration_ms,
            packets,
            bytes,
            objects,
        } => format!(
            "instance={instance_id} sub={sub_id} reason={} duration_ms={duration_ms} packets={packets} bytes={bytes} objects={objects}",
            ella_subscriber_reason_name(*reason)
        ),
        EllaPayload::ChannelError {
            code,
            instance_id,
            detail,
            requested,
        } => format!(
            "{} instance={instance_id} detail={detail} requested={requested}",
            ella_error_code_name(*code)
        ),
        EllaPayload::ObjectState {
            state,
            instance_id,
            boundary_index,
            first_packet,
            packets,
            bytes,
        } => format!(
            "{} instance={instance_id} slot={boundary_index} first_pn={first_packet} packets={packets} bytes={bytes}",
            ella_object_state_name(*state)
        ),
        EllaPayload::ObjectTiming(payload_data) => { let ObjectTimingData {
            instance_id,
            object_id,
            first_packet,
            packets_sent,
            packets_total,
            packets_unsent,
            start_lateness_us,
            signature_duration_us,
            encode_duration_us,
            enqueue_duration_us,
        } = &**payload_data; format!(
            "instance={instance_id} object={object_id} first_pn={first_packet} sent={packets_sent}/{packets_total} unsent={packets_unsent} late_us={start_lateness_us} sign_us={signature_duration_us} encode_us={encode_duration_us} enqueue_us={enqueue_duration_us}"
        ) },
        EllaPayload::HistoryPrefetch(payload_data) => { let HistoryPrefetchData {
            phase,
            instance_id,
            stream_id,
            encode_group_id,
            history_count,
            live_edge,
            segment_lo,
            segment_hi,
            latency_us,
            http_code,
            stream_name,
        } = &**payload_data; format!(
            "{} instance={instance_id} stream={stream_id} group={encode_group_id} H={history_count} edge={live_edge} segments={segment_lo}-{segment_hi} latency_us={latency_us} http={http_code} name={stream_name}",
            ella_prefetch_phase_name(*phase)
        ) },
        EllaPayload::HistorySend(payload_data) => { let HistorySendData {
            instance_id,
            stream_id,
            encode_group_id,
            object_id,
            history_count,
            late_prefetch,
            sent_mask,
            miss_mask,
            oldest_object_id,
            oldest_segment,
            newest_object_id,
            newest_segment,
        } = &**payload_data; format!(
            "instance={instance_id} stream={stream_id} group={encode_group_id} object={object_id} H={history_count} late_prefetch={} sent=0x{sent_mask:x} miss=0x{miss_mask:x} oldest={oldest_object_id}/{oldest_segment} newest={newest_object_id}/{newest_segment}",
            *late_prefetch as u8
        ) },
        EllaPayload::SegmentFetch(payload_data) => { let SegmentFetchData {
            action,
            instance_id,
            stream_id,
            segment,
            http_code,
            curl_error,
            fetch_errors,
            request_ast_us,
            start_lag_us,
            ttfb_us,
            total_us,
            bytes,
            margin_us,
        } = &**payload_data; format!(
            "{} instance={instance_id} stream={stream_id} segment={segment} http={http_code} curl={curl_error} errors={fetch_errors} request_ast_us={request_ast_us} start_lag_us={start_lag_us} ttfb_us={ttfb_us} total_us={total_us} bytes={bytes} margin_us={margin_us}",
            ella_fetch_action_name(*action)
        ) },
        EllaPayload::FrameSent {
            instance_id,
            object_id,
            frame_index,
            first_packet,
            packets,
            is_probe,
            toggle,
            frame_len,
            planned_send_us,
            actual_send_us,
            start_lateness_us,
        } => format!(
            "instance={instance_id} object={object_id} frame={frame_index} first_pn={first_packet} packets={packets} probe={} toggle={} len={frame_len} planned_us={planned_send_us} actual_us={actual_send_us} lateness_us={start_lateness_us}",
            *is_probe as u8, *toggle as u8
        ),
        EllaPayload::FrameRelay {
            instance_id,
            first_packet,
            packets,
            toggle,
            boundary_index,
            frame_len,
            wire_send_us,
            recv_us,
            fwd_us,
            residency_us,
        } => format!(
            "instance={instance_id} first_pn={first_packet} packets={packets} toggle={} slot={boundary_index} len={frame_len} wire_us={wire_send_us} recv_us={recv_us} fwd_us={fwd_us} residency_us={residency_us}",
            *toggle as u8
        ),
        EllaPayload::RelayError(payload_data) => { let RelayErrorData {
            code,
            instance_id,
            channel_id,
            channel_id_known,
            detail,
            message_type,
            subscriber_address,
            subscriber_port,
        } = &**payload_data;
            let mut out = format!(
                "{} instance={instance_id} channel_id={channel_id} known={} detail={detail}",
                ella_relay_error_code_name(*code),
                *channel_id_known as u8
            );
            if *message_type != 0 {
                out.push_str(&format!(
                    " msg={}({message_type:#04x})",
                    ella_fanout_message_type_name(*message_type)
                ));
            }
            if !subscriber_address.is_empty() {
                out.push_str(&format!(" peer={subscriber_address}:{subscriber_port}"));
            }
            out
        }
    }
}

/// List ELLA channel sessions seen in the capture.
pub fn cmd_ella(prof: &EllaProfile, _capture_start: u64) {
    if prof.is_empty() {
        println!("No ELLA (`fanout_node`) data in this capture.");
        return;
    }
    let rows = build_ella_channel_list(prof);
    println!(
        "=== ELLA channels ({} titles, {} sessions) ===",
        rows.len(),
        prof.channels.len()
    );
    println!(
        "{:<15} {:<12} {:<18} {:<48} {:>8} {:>6} {:>10} {:>10} {:>8} {:>5} {:>6} {:>10} {:>5} {:>8} {:>14} {:>8}",
        "node",
        "ids",
        "channel",
        "name",
        "dur_s",
        "peak",
        "rate",
        "frame",
        "stretch",
        "inst",
        "errors",
        "events",
        "r",
        "joins",
        "sent_bytes",
        "frames"
    );
    for r in rows {
        let name = if r.channel_name.is_empty() {
            "-"
        } else {
            &r.channel_name
        };
        let r_col = match (r.history, r.synthetic) {
            (Some(i), _) => i.to_string(),
            (None, true) => "syn".to_string(),
            (None, false) => "-".to_string(),
        };
        println!(
            "{:<15} {:<12} {:<18} {:<48} {:>8.3} {:>6} {:>10} {:>10} {:>8} {:>5} {:>6} {:>10} {:>5} {:>8} {:>14} {:>8}",
            r.node,
            r.ids_label,
            if r.short_label.is_empty() {
                "-"
            } else {
                &r.short_label
            },
            name,
            r.duration_s,
            r.peak_subscribers,
            format_ella_rx_rate(r.rx_rate_mbps),
            format_ella_rx_rate(r.frame_rate_mbps),
            format_ella_stretch(r.stretch_frac),
            r.instance_count,
            r.error_count,
            r.event_count,
            r_col,
            r.joins,
            r.sent_bytes,
            r.frames
        );
    }
    print_ella_history_summary(&ella_history_summary(prof));
}

fn print_ella_history_summary(nodes: &[EllaHistoryNodeSummary]) {
    if nodes.is_empty() {
        return;
    }
    println!();
    println!("=== ELLA history (r=N) vs live ===");
    println!(
        "r: history index, rows follow their live parent; syn = live parent not in capture. \
         sent_bytes / *_bytes: downstream CHANNEL_TOTALS object bytes x live subscribers \
         (SUBSCRIBER_LEAVE bytes without samples)."
    );
    println!(
        "{:<15} {:>9} {:>9} {:>10} {:>8} {:>10} {:>14} {:>14} {:>7}",
        "node",
        "hist_sess",
        "live_sess",
        "hist_joins",
        "joins/s",
        "live_joins",
        "hist_bytes",
        "live_bytes",
        "hist%"
    );
    for n in nodes {
        println!(
            "{:<15} {:>9} {:>9} {:>10} {:>8.1} {:>10} {:>14} {:>14} {:>6.1}%",
            n.label,
            n.history_sessions,
            n.live_sessions,
            n.history_joins,
            n.history_joins_per_s(),
            n.live_joins,
            n.history_bytes,
            n.live_bytes,
            n.history_bytes_pct()
        );
    }
}

/// Dump `CHANNEL_COUNT`, `CHANNEL_COUNT_TOTAL`, `CHANNEL_SAMPLE` and
/// `FRAME_SAMPLE`. `CHANNEL_TOTALS` / `FRAME_TOTALS` show as their
/// per-interval differences.
pub fn cmd_ella_stats(prof: &EllaProfile, capture_start: u64) {
    if prof.counts.is_empty()
        && prof.counts_total.is_empty()
        && prof.channel_samples.is_empty()
        && prof.frame_samples.is_empty()
        && prof.offload_samples.is_empty()
        && prof.ring_stats.is_empty()
        && prof.control_stats.is_empty()
        && prof.client_rx_stats.is_empty()
        && prof.pacer_stats.is_empty()
    {
        println!(
            "No CHANNEL_COUNT / CHANNEL_COUNT_TOTAL / CHANNEL_SAMPLE / CHANNEL_TOTALS samples in this capture."
        );
        return;
    }
    println!(
        "ella samples: {} channel, {} frame",
        prof.channel_samples.len(),
        prof.frame_samples.len()
    );
    if !prof.counts.is_empty() {
        println!("=== CHANNEL_COUNT ({} samples) ===", prof.counts.len());
        println!(
            "{:>10} {:<8} {:<22} {:>6} {:>6} {:>7} {:>7} {:>6}",
            "t(s)", "node", "instance", "chan", "subs", "leave", "retire", "sess"
        );
        for s in &prof.counts {
            let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
            println!(
                "{:>10.3} {:<8} {:<22} {:>6} {:>6} {:>7} {:>7} {:>6}",
                t,
                prof.node_cli_prefix(s.provider_id),
                prof.instance_label(s.provider_id, s.instance_id),
                s.channels,
                s.subscribers,
                s.channels_pending_leave,
                s.channels_pending_retire,
                s.sessions
            );
        }
    }
    if !prof.counts_total.is_empty() {
        if !prof.counts.is_empty() {
            println!();
        }
        println!(
            "=== CHANNEL_COUNT_TOTAL ({} samples) ===",
            prof.counts_total.len()
        );
        println!(
            "{:>10} {:<8} {:>6} {:>6} {:>7} {:>7} {:>10} {:>10} {:>7} {:>7} {:>8} {:>10} {:>10} {:>12} {:>8} {:>7} {:>7} {:>9}",
            "t(s)",
            "node",
            "ch_up",
            "ch_dn",
            "sub_up",
            "sub_dn",
            "pkts_up",
            "pkts_dn",
            "jn_up",
            "jn_dn",
            "jn_dlvr",
            "bytes_dn",
            "copies_dn",
            "cbytes_dn",
            "new_cli",
            "cli_up",
            "cli_dn",
            "subs_dlvr"
        );
        for s in &prof.counts_total {
            let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
            println!(
                "{:>10.3} {:<8} {:>6} {:>6} {:>7} {:>7} {:>10} {:>10} {:>7} {:>7} {:>8} {:>10} {:>10} {:>12} {:>8} {:>7} {:>7} {:>9}",
                t,
                prof.node_cli_prefix(s.provider_id),
                s.channels_up,
                s.channels_dn,
                s.subscribers_up,
                s.subscribers_dn,
                s.packets_up,
                s.packets_dn,
                s.joins_up,
                s.joins_dn,
                s.joins_dlvr,
                s.bytes_dn.max(s.bytes_up),
                s.copies_dn,
                s.copy_bytes_dn,
                s.new_clients,
                s.clients_up,
                s.clients_dn,
                s.subscribers_dlvr
            );
        }
    }
    if !prof.channel_samples.is_empty() {
        if !prof.counts.is_empty() || !prof.counts_total.is_empty() {
            println!();
        }
        println!(
            "=== CHANNEL_SAMPLE / CHANNEL_TOTALS ({} samples) ===",
            prof.channel_samples.len()
        );
        println!(
            "{:>10} {:<8} {:<24} {:<22} {:>6} {:>7} {:>7} {:>7} {:>9} {:>8} {:>8} {:>8} {:>8}",
            "t(s)",
            "node",
            "channel",
            "instance",
            "subs",
            "pending",
            "leaving",
            "objs",
            "bytes",
            "packets",
            "attached",
            "no_ring",
            "drn_skip"
        );
        for s in &prof.channel_samples {
            let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
            println!(
                "{:>10.3} {:<8} {:<24} {:<22} {:>6} {:>7} {:>7} {:>7} {:>9} {:>8} {:>8} {:>8} {:>8}",
                t,
                prof.node_cli_prefix(s.provider_id),
                prof.channel_label(s.provider_id, s.session_id),
                prof.instance_label(s.provider_id, s.instance_id),
                s.subscribers,
                s.subscribers_pending,
                s.subscribers_leaving,
                s.objects_completed,
                s.object_bytes,
                s.packets,
                s.inproc_attached,
                s.publish_no_ring,
                s.drain_skipped_pending
            );
        }
    }
    if !prof.frame_samples.is_empty() {
        if !prof.counts.is_empty()
            || !prof.counts_total.is_empty()
            || !prof.channel_samples.is_empty()
        {
            println!();
        }
        println!(
            "=== FRAME_SAMPLE / FRAME_TOTALS ({} samples) ===",
            prof.frame_samples.len()
        );
        println!(
            "{:>10} {:<8} {:<24} {:<22} {:>6} {:>9} {:>10} {:>10} {:>10} {:>10}",
            "t(s)",
            "node",
            "channel",
            "instance",
            "frames",
            "bytes",
            "plan_mbps",
            "act_mbps",
            "fwd_mbps",
            "over_us"
        );
        for s in &prof.frame_samples {
            let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
            let mbps = |us: u32| {
                if us == 0 {
                    0.0
                } else {
                    s.sum_frame_len as f64 * 8.0 / us as f64
                }
            };
            println!(
                "{:>10.3} {:<8} {:<24} {:<22} {:>6} {:>9} {:>10.2} {:>10.2} {:>10.2} {:>10}",
                t,
                prof.node_cli_prefix(s.provider_id),
                prof.channel_label(s.provider_id, s.session_id),
                prof.instance_label(s.provider_id, s.instance_id),
                s.frames,
                s.sum_frame_len,
                mbps(s.sum_planned_us),
                mbps(s.sum_actual_us),
                mbps(s.sum_fwd_us),
                s.max_overshoot_us
            );
        }
    }
    if !prof.offload_samples.is_empty() {
        println!();
        println!(
            "=== OFFLOAD_STATS ({} samples) ===",
            prof.offload_samples.len()
        );
        println!(
            "rx_open: 0 not attempted, 1 opened, 2 no socket, 3 port unbound, \
             4 catch-all refused, 5 region too big, 6 socket failed, \
             7 init failed, 8 evloop failed, 9 opened on a timer"
        );
        println!(
            "{:>10} {:<8} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7} {:>8} {:>9} {:>7} {:>6} {:>6} {:>8}",
            "t(s)",
            "node",
            "seq_ok",
            "seq_stale",
            "routed",
            "else_gate",
            "else_unreg",
            "malformed",
            "nocls",
            "overwrite",
            "truncated",
            "drop_unreg",
            "catch_ovr",
            "wired",
            "catch_all",
            "past_final",
            "rx_open",
            "port",
            "errno",
            "region"
        );
        for s in &prof.offload_samples {
            let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
            println!(
                "{:>10.3} {:<8} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7} {:>8} {:>9} {:>7} {:>6} {:>6} {:>8}",
                t,
                prof.node_cli_prefix(s.provider_id),
                s.send_seq_ok,
                s.send_seq_stale,
                s.rxring_routed,
                s.rxring_else_gate,
                s.rxring_else_unreg,
                s.rxring_else_malformed,
                s.rxring_else_nocls,
                s.rxring_overwrites,
                s.rxring_truncated,
                s.rxring_dropped_unreg,
                s.catch_overrun,
                s.rings_wired,
                s.rings_catch_all,
                s.ring_past_final,
                s.rxring_result,
                s.rxring_port,
                s.rxring_errno,
                s.rxring_region_bytes
            );
        }
    }
    print_ring_stats(prof, capture_start);
    print_control_stats(prof, capture_start);
    print_client_rx_stats(prof, capture_start);
    print_pacer_stats(prof, capture_start);
}

fn print_ring_stats(prof: &EllaProfile, capture_start: u64) {
    if prof.ring_stats.is_empty() {
        return;
    }
    println!();
    println!("=== RING_STATS ({} samples) ===", prof.ring_stats.len());
    println!(
        "{:>10} {:<8} {:>6} {:>6} {:>9} {:>9} {:>8} {:>7} {:>7} {:>7} {:>7} {:>8} {:>8} {:>10} {:>8} {:>8} {:>7} {:>9} {:>9} {:>9} {:>6} {:>6} {:>6} {:>8} {:>7}",
        "t(s)",
        "node",
        "rings",
        "repl",
        "held_kb",
        "arena_kb",
        "creates",
        "c_fail",
        "grows",
        "g_fail",
        "frees",
        "follows",
        "hops",
        "overwrite",
        "trunc",
        "no_ring",
        "att_wait",
        "wired_kb",
        "w_used",
        "l_used",
        "r_wir",
        "r_lazy",
        "early",
        "repoints",
        "q_fail"
    );
    for s in &prof.ring_stats {
        let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        println!(
            "{:>10.3} {:<8} {:>6} {:>6} {:>9} {:>9} {:>8} {:>7} {:>7} {:>7} {:>7} {:>8} {:>8} {:>10} {:>8} {:>8} {:>7} {:>9} {:>9} {:>9} {:>6} {:>6} {:>6} {:>8} {:>7}",
            t,
            prof.node_cli_prefix(s.provider_id),
            s.rings,
            s.rings_replaced,
            s.held_kb,
            s.arena_used_kb,
            s.creates,
            s.create_failed,
            s.grows,
            s.grow_failed,
            s.frees,
            s.follows,
            s.hops,
            s.overwritten,
            s.truncated,
            s.publish_no_ring,
            s.attach_waits,
            s.wired_kb,
            s.wired_used_kb,
            s.lazy_used_kb,
            s.rings_wired,
            s.rings_lazy,
            s.reuse_early,
            s.repoints,
            s.quiesce_failed
        );
    }
}

fn print_control_stats(prof: &EllaProfile, capture_start: u64) {
    if prof.control_stats.is_empty() {
        return;
    }
    println!();
    println!(
        "=== CONTROL_STATS ({} samples) ===",
        prof.control_stats.len()
    );
    println!(
        "{:>10} {:<8} {:>8} {:>5} {:>5} {:>5} {:>10} {:>8} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7}",
        "t(s)",
        "node",
        "instance",
        "cap",
        "depth",
        "max",
        "enqueued",
        "dropped",
        "join",
        "join_nx",
        "switch",
        "leave",
        "kalive",
        "resp",
        "other"
    );
    for s in &prof.control_stats {
        let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        let d = &s.drops;
        println!(
            "{:>10.3} {:<8} {:>8} {:>5} {:>5} {:>5} {:>10} {:>8} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7} {:>7}",
            t,
            prof.node_cli_prefix(s.provider_id),
            s.instance_id,
            s.capacity,
            s.depth,
            s.depth_max,
            s.enqueued,
            s.dropped,
            d[0],
            d[1],
            d[2],
            d[3],
            d[4],
            d[5],
            d[6]
        );
    }
}

fn print_client_rx_stats(prof: &EllaProfile, capture_start: u64) {
    if prof.client_rx_stats.is_empty() {
        return;
    }
    println!();
    println!(
        "=== CLIENT_RX_STATS ({} samples) ===",
        prof.client_rx_stats.len()
    );
    println!(
        "{:>10} {:<8} {:>8} {:>6} {:>12} {:>9} {:>8} {:>7} {:>7} {:>8} {:>10} {:>9}",
        "t(s)",
        "node",
        "instance",
        "slots",
        "delivered",
        "lost",
        "stale",
        "op_err",
        "add_err",
        "clients",
        "wakeups",
        "depth_max"
    );
    for s in &prof.client_rx_stats {
        let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        println!(
            "{:>10.3} {:<8} {:>8} {:>6} {:>12} {:>9} {:>8} {:>7} {:>7} {:>8} {:>10} {:>9}",
            t,
            prof.node_cli_prefix(s.provider_id),
            s.instance_id,
            s.slots,
            s.delivered,
            s.lost,
            s.stale_cookie,
            s.op_errors,
            s.add_errors,
            s.clients,
            s.wakeups,
            s.depth_max
        );
    }
}

fn print_pacer_stats(prof: &EllaProfile, capture_start: u64) {
    if prof.pacer_stats.is_empty() {
        return;
    }
    println!();
    println!("=== PACER_STATS ({} samples) ===", prof.pacer_stats.len());
    println!(
        "{:>10} {:<8} {:>12} {:>12} {:>10} {:>9} {:>10} {:>10} {:>9} {:>8} {:>8} {:>8} {:>8} {:>8} {:>6} {:>9} {:>9} {:>9} {:>9} {:>7}",
        "t(s)",
        "node",
        "scheduled",
        "sent",
        "late",
        "late_avg",
        "early",
        "wakeups",
        "late_wk",
        "l_slots",
        "slot>1ms",
        "overflow",
        "c_race",
        "c_drain",
        "queues",
        "max_late",
        "max_early",
        "max_wk",
        "max_slot",
        "max_pps"
    );
    for s in &prof.pacer_stats {
        let t = s.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        let late_avg = if s.packets_late > 0 {
            s.lateness_us as f64 / s.packets_late as f64
        } else {
            0.0
        };
        println!(
            "{:>10.3} {:<8} {:>12} {:>12} {:>10} {:>9.1} {:>10} {:>10} {:>9} {:>8} {:>8} {:>8} {:>8} {:>8} {:>6} {:>9} {:>9} {:>9} {:>9} {:>7}",
            t,
            prof.node_cli_prefix(s.provider_id),
            s.packets_scheduled,
            s.packets_sent,
            s.packets_late,
            late_avg,
            s.packets_early,
            s.wakeups,
            s.late_wakeups,
            s.late_slots,
            s.slots_over_1ms,
            s.overflows,
            s.catchup_races,
            s.catchup_drained,
            s.active_queues,
            s.max_lateness_us,
            s.max_earliness_us,
            s.max_wakeup_lateness_us,
            s.max_slot_processing_us,
            s.max_packets_per_slot
        );
    }
}

/// Dump ELLA lifecycle/subscriber/object events, optionally filtered to one session.
pub fn cmd_ella_events(prof: &EllaProfile, capture_start: u64, session: Option<u64>) {
    if prof.events.is_empty() {
        println!("No ELLA channel-layer events in this capture.");
        return;
    }
    let mut n = 0usize;
    for e in &prof.events {
        if let Some(sid) = session {
            if ella_wire_session(e.session_id) != sid {
                continue;
            }
        }
        n += 1;
        let t = e.ts.saturating_sub(capture_start) as f64 / 1_000_000.0;
        let detail = payload_detail(&e.payload);
        println!(
            "{:>10.6}  {:<8}  {:#x}  {}  {}",
            t,
            prof.node_cli_prefix(e.provider_id),
            ella_wire_session(e.session_id),
            ella_event_name(e),
            detail
        );
    }
    if n == 0 {
        println!("No matching ELLA events.");
    }
    print_segment_fetch_summary(prof, session);
}

#[derive(Default)]
struct SegmentFetchStream {
    actions: [u64; 6],
    http_errors: u64,
    curl_errors: BTreeMap<u16, u64>,
    total_us: Vec<f64>,
}

/// Per (node, stream) `SEGMENT_FETCH` counts and `total_us` percentiles.
fn print_segment_fetch_summary(prof: &EllaProfile, session: Option<u64>) {
    let mut streams: BTreeMap<(u16, u32), SegmentFetchStream> = BTreeMap::new();
    for e in &prof.events {
        if session.is_some_and(|sid| ella_wire_session(e.session_id) != sid) {
            continue;
        }
        let EllaPayload::SegmentFetch(fetch) = &e.payload else {
            continue;
        };
        let SegmentFetchData {
            action,
            stream_id,
            http_code,
            curl_error,
            total_us,
            ..
        } = **fetch;
        let s = streams.entry((e.provider_id, stream_id)).or_default();
        s.actions[(action as usize).min(5)] += 1;
        if !(200..300).contains(&http_code) {
            s.http_errors += 1;
        }
        if curl_error != 0 {
            *s.curl_errors.entry(curl_error).or_default() += 1;
        }
        s.total_us.push(total_us as f64);
    }
    if streams.is_empty() {
        return;
    }
    let fetches: usize = streams.values().map(|s| s.total_us.len()).sum();
    println!();
    println!("=== SEGMENT_FETCH by stream ({fetches} fetches) ===");
    println!(
        "{:<15} {:>8} {:>8} {:>7} {:>6} {:>6} {:>6} {:>6} {:>7} {:>8} {:>10} {:>10} {:>10} {:>10}  curl_errors",
        "node",
        "stream",
        "fetches",
        "send",
        "retry",
        "skip",
        "end",
        "aband",
        "s_fail",
        "http_err",
        "p50_us",
        "p90_us",
        "p99_us",
        "max_us"
    );
    for ((provider_id, stream_id), mut s) in streams {
        s.total_us.sort_by(f64::total_cmp);
        let curl = if s.curl_errors.is_empty() {
            "-".to_string()
        } else {
            s.curl_errors
                .iter()
                .map(|(code, n)| format!("{code}x{n}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        let a = &s.actions;
        println!(
            "{:<15} {:>8} {:>8} {:>7} {:>6} {:>6} {:>6} {:>6} {:>7} {:>8} {:>10.0} {:>10.0} {:>10.0} {:>10.0}  {}",
            prof.node_cli_prefix(provider_id),
            stream_id,
            s.total_us.len(),
            a[0],
            a[1],
            a[2],
            a[3],
            a[4],
            a[5],
            s.http_errors,
            percentile(&s.total_us, 50.0),
            percentile(&s.total_us, 90.0),
            percentile(&s.total_us, 99.0),
            s.total_us.last().copied().unwrap_or(0.0),
            curl
        );
    }
}
