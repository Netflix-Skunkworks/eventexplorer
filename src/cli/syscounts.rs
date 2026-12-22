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

//! `syscounts`: the System tab's Responses Per Second and Network Peers
//! series as a TSV, binned like the GUI, for plotting outside EE.

use crate::analysis;
use crate::elog_parser::{EllaNodeRole, EllaProfile, TcpSampleProfile};

fn relay_role(role: EllaNodeRole) -> bool {
    matches!(role, EllaNodeRole::Relay | EllaNodeRole::Other)
}

/// Value of a step series at `t` (last point at or before `t`).
fn step_at(series: &[[f64; 2]], t: f64) -> f64 {
    match series.partition_point(|p| p[0] <= t) {
        0 => 0.0,
        i => series[i - 1][1],
    }
}

pub fn cmd_syscounts(
    ella: &EllaProfile,
    tcp: &TcpSampleProfile,
    capture_start: u64,
    start_utc_us: u64,
    bin_s: f64,
) {
    let t0 = capture_start;
    let rps = analysis::build_tcp_rps_series(tcp, t0);
    let estab = analysis::build_tcp_state_series(tcp, t0).estab;
    let ids = ella.fanout_provider_ids();
    let relay_ids: Vec<u16> = ids
        .iter()
        .copied()
        .filter(|&p| relay_role(ella.node_role(p)))
        .collect();
    let server_ids: Vec<u16> = ids
        .iter()
        .copied()
        .filter(|&p| ella.node_role(p) == EllaNodeRole::Server)
        .collect();
    let relay_del = analysis::ella_deliveries(ella, &relay_ids, t0);
    let server_del = analysis::ella_deliveries(ella, &server_ids, t0);
    let subs = |pids: &[u16]| {
        let parts: Vec<Vec<[f64; 2]>> = pids
            .iter()
            .map(|&p| {
                let relay = analysis::build_ella_relay_plot_for(ella, p, t0);
                let stack = analysis::build_ella_node_title_stacks(ella, t0, p).0;
                analysis::ella_external_subscribers(&relay, &stack)
            })
            .filter(|d| !d.is_empty())
            .collect();
        if parts.is_empty() {
            Vec::new()
        } else {
            analysis::sum_step_series(&parts)
        }
    };
    let relay_subs = subs(&relay_ids);
    let server_subs = subs(&server_ids);

    let mut end = 0.0_f64;
    for s in &rps {
        if let Some(&(t, _)) = s.samples.last() {
            end = end.max(t);
        }
    }
    for d in [&relay_del, &server_del] {
        if let Some(&(t, _)) = d.last() {
            end = end.max(t);
        }
    }
    if let Some(p) = estab.last() {
        end = end.max(p[0]);
    }
    // RPS counters are cumulative, so binning starts after every stack's
    // first sample; otherwise the first bin holds the whole pre-capture count.
    let first = rps
        .iter()
        .filter_map(|s| s.samples.first().map(|&(t, _)| t))
        .fold(0.0_f64, f64::max);
    let vx0 = (first / bin_s).ceil() * bin_s;
    let nbins = ((end - vx0) / bin_s).floor().max(0.0) as usize;
    if nbins == 0 {
        println!("No TCP or Fanout sample data in this capture.");
        return;
    }
    let vx1 = vx0 + nbins as f64 * bin_s;
    let tcp_b = analysis::tcp_rps_bins(&rps, vx0, vx1, nbins);
    let rel_b = analysis::linear_cumulative_rate_bins(&relay_del, vx0, vx1, nbins);
    let srv_b = analysis::linear_cumulative_rate_bins(&server_del, vx0, vx1, nbins);
    let at = |b: &[[f64; 2]], i: usize| b.get(i).map_or(0.0, |p| p[1]);
    println!("utc_s\tt_s\ttcp_rps\trelay_deliveries\tserver_deliveries\ttcp_estab\trelay_subscribers\tserver_subscribers");
    for i in 0..nbins {
        let mid = vx0 + (i as f64 + 0.5) * bin_s;
        println!(
            "{:.0}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.0}\t{:.0}\t{:.0}",
            start_utc_us as f64 / 1e6 + mid,
            mid,
            at(&tcp_b, i),
            at(&rel_b, i),
            at(&srv_b, i),
            step_at(&estab, mid),
            step_at(&relay_subs, mid),
            step_at(&server_subs, mid),
        );
    }
}
