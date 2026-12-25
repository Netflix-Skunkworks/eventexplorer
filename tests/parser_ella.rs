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

mod support;

use event_explorer::analysis::{
    build_ella_cdn_metrics_plot_for, build_ella_channel_list, build_ella_channel_plot,
    build_ella_relay_plot,
};
use event_explorer::elog_parser::*;
use support::{
    synthetic_elog_ella, synthetic_elog_ella_origin, synthetic_elog_ella_origin_blobs,
    synthetic_elog_fanout_backlog, synthetic_elog_fanout_named, synthetic_elog_fanout_node_info,
    synthetic_elog_fanout_stats_only, synthetic_elog_fanout_totals, write_temp_elog,
    BACKLOG_GAP_US, CAPTURE_START, ELLA_ORIGIN_PID, ELLA_RELAY_PID, ELLA_RELAY_SESSION,
};

#[test]
fn ella_synthetic_decodes_channel_layer() {
    let bytes = synthetic_elog_ella();
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, file_info, providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse ELLA fixture");

    assert_eq!(file_info.skipped_other_providers, 0);
    assert!(
        providers
            .iter()
            .any(|p| p.name == "ella_relay" && p.id == ELLA_RELAY_PID),
        "ella_relay provider missing"
    );

    assert_eq!(ella.channels.len(), 1);
    let ch = &ella.channels[&(ELLA_RELAY_PID, ELLA_RELAY_SESSION)];
    assert_eq!(ch.channel_name, "live/1");
    assert_eq!(ch.version, 2);
    assert_eq!(ch.channel_ids.get(&1), Some(&7));
    assert_eq!(ch.last_subscribers, 0);
    assert_eq!(ch.peak_subscribers, 1);
    assert_eq!(ch.last_state, Some(ELLA_LIFECYCLE_CREATED));
    assert_eq!(ch.destroy_reason, Some(1));
    assert_eq!(ch.end_state_name(), "DESTROYED");

    assert_eq!(
        ella.instances.get(&(ELLA_RELAY_PID, 1)),
        Some(&ELLA_SIDE_UPSTREAM)
    );
    assert_eq!(
        ella.instances.get(&(ELLA_RELAY_PID, 2)),
        Some(&ELLA_SIDE_DOWNSTREAM)
    );

    assert_eq!(ella.counts.len(), 2);
    assert_eq!(ella.counts[0].instance_id, 1);
    assert_eq!(ella.counts[0].channels, 1);
    assert_eq!(ella.counts[1].subscribers, 3);
    assert_eq!(ella.counts[1].channels_pending_leave, 1);

    assert!(ella
        .events
        .iter()
        .any(|e| matches!(e.payload, EllaPayload::SessionCreate { .. })));
    assert!(ella
        .events
        .iter()
        .any(|e| matches!(e.payload, EllaPayload::ChannelSubscriber { .. })));
    assert!(ella
        .events
        .iter()
        .any(|e| matches!(e.payload, EllaPayload::RelayError(_))));
    assert!(ella
        .events
        .iter()
        .any(|e| e.session_id == ELLA_RELAY_GLOBAL_SESSION
            && matches!(e.payload, EllaPayload::InstanceAttach { .. })));

    let series = build_ella_relay_plot(&ella, file_info.capture_start);
    assert!(!series.aggregated);
    assert_eq!(series.subscribers.len(), 1);
    assert_eq!(series.subscribers[0].data.len(), 2);

    let plot = build_ella_channel_plot(
        &ella,
        ELLA_RELAY_PID,
        ELLA_RELAY_SESSION,
        file_info.capture_start,
    );
    assert_eq!(plot.subscribers.len(), 2);
    assert!(
        plot.subscribers
            .iter()
            .any(|s| s.data.iter().any(|p| p[1] >= 1.0)),
        "SUBSCRIBED should raise occupancy"
    );
    assert!(!plot.markers.is_empty());

    let rows = build_ella_channel_list(&ella);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].peak_subscribers, 1);
    assert_eq!(rows[0].short_label, "1");
    assert_eq!(rows[0].error_count, 1);
}

#[test]
fn node_info_declares_the_role_over_the_attach_set() {
    for (role, expected) in [
        (ELLA_ROLE_ORIGIN, EllaNodeRole::Server),
        (ELLA_ROLE_RELAY, EllaNodeRole::Relay),
    ] {
        let bytes = synthetic_elog_fanout_node_info(role);
        let progress = LoadProgress::default();
        let (
            _sessions,
            _nic,
            _pace,
            _cpu,
            _if,
            _tcp,
            ella,
            _nginx,
            _file_info,
            _providers,
            _schema,
        ) = parse_elog_bytes_with_progress(&bytes, &progress).expect("parse NODE_INFO fixture");

        assert_eq!(ella.roles.get(&ELLA_RELAY_PID), Some(&role));
        assert_eq!(ella.node_role(ELLA_RELAY_PID), expected);
        assert!(ella
            .events
            .iter()
            .any(|e| matches!(e.payload, EllaPayload::NodeInfo { role: r, .. } if r == role)));
    }
}

/// `fanout` is `fanout_node` renamed; both decode the same.
#[test]
fn fanout_node_provider_and_five_u32_count() {
    for name in ["fanout_node", "fanout"] {
        check_fanout_provider(name);
    }
}

fn check_fanout_provider(name: &str) {
    let bytes = synthetic_elog_fanout_named(name);
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, _file_info, providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse fanout fixture");

    assert!(
        providers
            .iter()
            .any(|p| p.name == name && p.id == ELLA_RELAY_PID),
        "{name} provider missing"
    );
    assert_eq!(ella.counts.len(), 1);
    assert_eq!(ella.counts[0].channels, 2);
    assert_eq!(ella.counts[0].sessions, 0);
    assert_eq!(ella.counts_total.len(), 1);
    assert_eq!(ella.counts_total[0].channels_dn, 10);
    assert_eq!(ella.counts_total[0].channels_pending_leave_up, 1);
    assert_eq!(ella.counts_total[0].channels_pending_leave_dn, 5);
    assert_eq!(ella.counts_total[0].subscribers_dn, 40);
    assert!(ella
        .events
        .iter()
        .any(|e| matches!(e.payload, EllaPayload::RelayError(_))));

    let plot = build_ella_relay_plot(&ella, 0);
    assert!(!plot.aggregated);
}

#[test]
fn fanout_node_stats_only_plots_from_total() {
    let bytes = synthetic_elog_fanout_stats_only();
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, file_info, _providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse STATS-only fixture");

    assert!(ella.counts.is_empty());
    assert_eq!(ella.counts_total.len(), 2);
    assert_eq!(ella.counts_total[1].channels_pending_leave_up, 2);
    assert_eq!(ella.counts_total[1].channels_pending_leave_dn, 6);
    let plot = build_ella_relay_plot(&ella, file_info.capture_start);
    assert!(plot.aggregated);
    assert!(plot.dn_channels_max.is_empty());
    let peak = plot
        .dn_channels_sum
        .iter()
        .map(|p| p[1])
        .fold(0.0_f64, f64::max);
    assert!((peak - 20.0).abs() < 1e-6, "STATS-only dn peak {peak}");
    let leave_up = plot
        .pending
        .iter()
        .find(|s| s.label == "Upstream Leave")
        .unwrap();
    let leave_peak = leave_up.data.iter().map(|p| p[1]).fold(0.0_f64, f64::max);
    assert!(
        (leave_peak - 2.0).abs() < 1e-6,
        "STATS-only upstream leave {leave_peak}"
    );
    let dn_leave = plot
        .dn_leave_sum
        .iter()
        .map(|p| p[1])
        .fold(0.0_f64, f64::max);
    assert!(
        (dn_leave - 6.0).abs() < 1e-6,
        "STATS-only downstream leave {dn_leave}"
    );
}

#[test]
fn drained_backlog_does_not_backdate_the_capture_origin() {
    let bytes = synthetic_elog_fanout_backlog();
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, file_info, _providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse backlog fixture");

    assert_eq!(file_info.header_capture_start, CAPTURE_START);
    assert_eq!(file_info.backlog_events, 1);
    assert_eq!(file_info.capture_start, CAPTURE_START + BACKLOG_GAP_US);
    // The origin lands on the live start, so the capture reads as the 19s
    // of samples it holds rather than the 1500s the header implies.
    let duration_s = file_info
        .capture_end
        .saturating_sub(file_info.capture_start) as f64
        / 1_000_000.0;
    assert!(
        (duration_s - 19.0).abs() < 1e-6,
        "duration {duration_s}s should span only the live capture"
    );
    // The backlog NODE_INFO still applies -- the origin moved, the event
    // was not discarded.
    assert_eq!(ella.node_role(ELLA_RELAY_PID), EllaNodeRole::Relay);
}

#[test]
fn a_capture_without_backlog_keeps_its_header_origin() {
    let bytes = synthetic_elog_fanout_named("fanout_node");
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, _ella, _nginx, file_info, _providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse fanout fixture");

    assert_eq!(file_info.capture_start, file_info.header_capture_start);
    assert_eq!(file_info.backlog_events, 0);
}

#[test]
fn fanout_node_cumulative_totals_plot_as_rates() {
    let bytes = synthetic_elog_fanout_totals();
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, file_info, _providers, _schema) =
        parse_elog_bytes_with_progress(&bytes, &progress).expect("parse totals fixture");

    let bytes_dn: Vec<u64> = ella.counts_total.iter().map(|s| s.bytes_dn).collect();
    assert_eq!(bytes_dn, vec![0, 125_000_000, 125_000_000]);
    assert_eq!(ella.counts_total[2].packets_dn, 1000);
    assert_eq!(ella.counts_total[2].clients_dn, 4);
    let cdn = build_ella_cdn_metrics_plot_for(&ella, ELLA_RELAY_PID, file_info.capture_start);
    let dn = cdn
        .traffic
        .iter()
        .find(|s| s.label == "Downstream")
        .expect("downstream traffic");
    assert!(
        dn.data[1..].iter().all(|p| (p[1] - 1000.0).abs() < 1e-6),
        "downstream Mbps {:?}",
        dn.data
    );

    let object_bytes: Vec<u32> = ella
        .channel_samples
        .iter()
        .filter(|s| s.session_id == 5)
        .map(|s| s.object_bytes)
        .collect();
    assert_eq!(object_bytes, vec![0, 1_000_000, 1_000_000]);
    assert_eq!(ella.channels[&(ELLA_RELAY_PID, 5)].peak_subscribers, 4);
}

fn parse_ella(bytes: &[u8]) -> (EllaProfile, Vec<Provider>) {
    let progress = LoadProgress::default();
    let (_sessions, _nic, _pace, _cpu, _if, _tcp, ella, _nginx, _info, providers, _schema) =
        parse_elog_bytes_with_progress(bytes, &progress).expect("parse ELLA origin fixture");
    (ella, providers)
}

/// The events the `ella` provider took over, as decoded.
fn moved_events(prof: &EllaProfile) -> Vec<String> {
    prof.events
        .iter()
        .filter(|e| {
            matches!(
                e.payload,
                EllaPayload::FrameSent { .. }
                    | EllaPayload::ObjectTiming(_)
                    | EllaPayload::HistorySend(_)
                    | EllaPayload::SegmentFetch(_)
            )
        })
        .map(|e| {
            format!(
                "{} {} {} {} {:?}",
                e.ts, e.provider_id, e.session_id, e.event_id, e.payload
            )
        })
        .collect()
}

#[test]
fn ella_origin_provider_joins_fanout_node_channel() {
    for fanout in ["fanout_node", "fanout"] {
        check_ella_origin_join(fanout);
    }
}

fn check_ella_origin_join(fanout: &str) {
    let (old, _) = parse_ella(&synthetic_elog_ella_origin("fanout_node", false));
    let (new, providers) = parse_ella(&synthetic_elog_ella_origin(fanout, true));
    assert!(providers
        .iter()
        .any(|p| p.name == "ella" && p.id == ELLA_ORIGIN_PID));

    let moved = moved_events(&old);
    assert_eq!(moved.len(), 6, "{moved:#?}");
    assert_eq!(moved_events(&new), moved);

    let mut keys: Vec<_> = new.channels.keys().copied().collect();
    keys.sort_unstable();
    assert_eq!(keys, vec![(ELLA_RELAY_PID, ELLA_RELAY_SESSION)]);
    let ch = &new.channels[&(ELLA_RELAY_PID, ELLA_RELAY_SESSION)];
    assert_eq!(ch.channel_name, "live/1");
    assert_eq!(new.frame_totals.len(), old.frame_totals.len());
}

/// `elog_cli` prints the same ELLA views for a capture taken before and
/// after the provider split. The File Info block lists the providers, so
/// it differs.
#[test]
fn ella_origin_cli_views_match_unsplit_capture() {
    let old = write_temp_elog(
        "ella_origin_unsplit.elog",
        &synthetic_elog_ella_origin("fanout_node", false),
    );
    let news: Vec<_> = [("fanout", false), ("fanout_node", true), ("fanout", true)]
        .into_iter()
        .map(|(fanout, split)| {
            let name = format!("ella_origin_{fanout}_{split}.elog");
            write_temp_elog(&name, &synthetic_elog_ella_origin(fanout, split))
        })
        .collect();
    for cmd in ["ella", "ellastats", "ellaevents", "ellarings"] {
        let before = cli_view(&old, cmd);
        assert!(!before.trim().is_empty(), "elog_cli {cmd} printed nothing");
        for new in &news {
            assert_eq!(
                cli_view(new, cmd),
                before,
                "elog_cli {cmd} differs for {new:?}"
            );
        }
    }
}

/// `elog_cli <path> <cmd>` output without the File Info block.
fn cli_view(path: &std::path::Path, cmd: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_elog_cli"))
        .arg(path)
        .arg(cmd)
        .output()
        .expect("run elog_cli");
    assert!(out.status.success(), "elog_cli {cmd} failed");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    match text.find("\n\n") {
        Some(i) if text.starts_with("=== File Info ===") => text[i + 2..].to_string(),
        _ => text,
    }
}

/// Captures carrying ELLA's real decode blobs: `fanout_node` before
/// ELLA renamed it, `fanout` and `ella` after. The hardcoded decoders
/// validate against all three and the views match.
#[test]
fn ella_origin_blob_captures_match() {
    let (old, old_providers) = parse_ella(&synthetic_elog_ella_origin_blobs(false));
    let (new, new_providers) = parse_ella(&synthetic_elog_ella_origin_blobs(true));
    let mut names = Vec::new();
    for p in old_providers.iter().chain(&new_providers) {
        assert_eq!(p.schema_name.as_deref(), Some(p.name.as_str()));
        assert!(
            p.schema_divergent_events.is_empty(),
            "{}: {:?}",
            p.name,
            p.schema_divergent_events
        );
        names.push(p.name.as_str());
    }
    assert_eq!(names, ["fanout_node", "fanout", "ella"]);

    assert_eq!(moved_events(&old).len(), 6);
    assert_eq!(moved_events(&new), moved_events(&old));
    let mut keys: Vec<_> = new.channels.keys().copied().collect();
    keys.sort_unstable();
    assert_eq!(keys, vec![(ELLA_RELAY_PID, ELLA_RELAY_SESSION)]);
    assert_eq!(new.frame_totals.len(), old.frame_totals.len());

    let old = write_temp_elog(
        "ella_origin_blob_unsplit.elog",
        &synthetic_elog_ella_origin_blobs(false),
    );
    let new = write_temp_elog(
        "ella_origin_blob_split.elog",
        &synthetic_elog_ella_origin_blobs(true),
    );
    for cmd in ["ella", "ellastats", "ellaevents", "ellarings"] {
        assert_eq!(cli_view(&new, cmd), cli_view(&old, cmd), "elog_cli {cmd}");
    }
}
