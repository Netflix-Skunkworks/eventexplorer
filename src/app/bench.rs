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

//! Headless GUI benchmark. Drives the real frame loop (`frame_ui` plus
//! tessellation, no GPU) over a capture and times opening it and each
//! tab. Run with:
//!
//! ```text
//! EVENT_EXPLORER_BENCH=a.elog.gz:b.elog.gz EVENT_EXPLORER_TIMING=1 \
//!     cargo test --release --lib -- --ignored --nocapture bench::gui_bench
//! ```

use super::*;
use std::path::PathBuf;
use std::time::Duration;

const SCREEN: egui::Vec2 = egui::vec2(1920.0, 1200.0);

fn rss() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(", ")
}

fn median_max(mut v: Vec<f64>) -> (f64, f64) {
    v.sort_by(|a, b| a.total_cmp(b));
    (v[v.len() / 2], v[v.len() - 1])
}

struct Bench {
    ctx: egui::Context,
}

impl Bench {
    /// One frame, returning UI plus tessellation time in ms.
    fn frame(&self, app: &mut EventExplorerApp, events: Vec<egui::Event>) -> f64 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events,
            ..Default::default()
        };
        let start = Instant::now();
        let out = self.ctx.run(input, |ctx| app.frame_ui(ctx));
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        std::hint::black_box(prims.len());
        start.elapsed().as_secs_f64() * 1e3
    }

    fn report(&self, label: &str, first: f64, rest: Vec<f64>) {
        let (med, max) = median_max(rest);
        println!("[bench] {label}: first {first:.1} ms, median {med:.1} ms, max {max:.1} ms");
    }

    /// First frame after a switch, then steady frames.
    fn tab(&self, app: &mut EventExplorerApp, label: &str) {
        let first = self.frame(app, vec![]);
        let rest = (0..5).map(|_| self.frame(app, vec![])).collect();
        self.report(label, first, rest);
    }

    /// Frames with the pointer sweeping across the plots.
    fn hover(&self, app: &mut EventExplorerApp, label: &str) {
        let v: Vec<f64> = (0..20)
            .map(|i| {
                let pos = egui::pos2(SCREEN.x * (0.2 + 0.03 * i as f32), SCREEN.y * 0.35);
                self.frame(app, vec![egui::Event::PointerMoved(pos)])
            })
            .collect();
        let (med, max) = median_max(v);
        println!("[bench] {label}: median {med:.1} ms, max {max:.1} ms");
    }

    /// Frames until `done`; reports wall time and the longest frame.
    fn until(
        &self,
        app: &mut EventExplorerApp,
        label: &str,
        done: impl Fn(&EventExplorerApp) -> bool,
    ) {
        let start = Instant::now();
        let mut longest: f64 = 0.0;
        let mut frames = 0;
        loop {
            longest = longest.max(self.frame(app, vec![]));
            frames += 1;
            if done(app) || start.elapsed() > Duration::from_secs(1800) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!(
            "[bench] {label}: {:.1} ms over {frames} frames, longest frame {longest:.1} ms ({})",
            start.elapsed().as_secs_f64() * 1e3,
            rss()
        );
    }
}

#[test]
#[ignore = "needs EVENT_EXPLORER_BENCH=<capture paths>"]
fn gui_bench() {
    let paths: Vec<PathBuf> = std::env::split_paths(
        &std::env::var_os("EVENT_EXPLORER_BENCH").expect("set EVENT_EXPLORER_BENCH"),
    )
    .collect();
    let b = Bench {
        ctx: egui::Context::default(),
    };
    let mut app = EventExplorerApp::new_empty(None);
    b.frame(&mut app, vec![]);

    println!("[bench] {} file(s)", paths.len());
    app.start_loading_paths(paths);
    b.until(&mut app, "open", |a| matches!(a.view, View::Loaded));
    println!(
        "[bench] {} sessions, {} cpu samples, {} Fanout channels",
        app.sessions.len(),
        app.cpu_profile.samples.len(),
        app.ella_profile.channels.len(),
    );

    if app.system_tab_available() {
        app.active_tab = Tab::Aggregate;
        b.tab(&mut app, "System tab");
        b.hover(&mut app, "System hover");
        let span = app
            .file_info
            .as_ref()
            .map(|fi| fi.capture_end.saturating_sub(fi.capture_start) as f64 / 1e6)
            .unwrap_or(600.0);
        let pans: Vec<f64> = (0..8)
            .map(|i| {
                let lo = span * 0.05 * i as f64;
                app.agg_time_axis.set_view_x(Some([lo, lo + span * 0.2]));
                b.frame(&mut app, vec![])
            })
            .collect();
        let (med, max) = median_max(pans);
        println!("[bench] System zoom/pan: median {med:.1} ms, max {max:.1} ms");
        app.agg_time_axis.set_view_x(None);
    }

    app.active_tab = Tab::SessionList;
    b.tab(&mut app, "Session list");

    if let Some(sid) = app
        .sessions
        .iter()
        .max_by_key(|(_, events)| events.len())
        .map(|(sid, _)| *sid)
    {
        let start = Instant::now();
        app.select_session(sid);
        println!(
            "[bench] open largest session ({} events): {:.1} ms",
            app.sessions[&sid].len(),
            start.elapsed().as_secs_f64() * 1e3
        );
        b.tab(&mut app, "Session tab");
        b.hover(&mut app, "Session hover");
    }

    if let Some((pid, sid, events)) = app
        .ella_channel_list
        .iter()
        .max_by_key(|r| r.event_count)
        .map(|r| (r.provider_id, r.session_id, r.event_count))
    {
        println!("[bench] largest Fanout channel: {events} events");
        app.select_ella_channel(pid, sid);
        b.until(&mut app, "Fanout channel build", |a| {
            a.open_ella_channels.iter().all(|c| c.pending.is_none())
        });
        b.tab(&mut app, "Fanout channel tab");
        b.hover(&mut app, "Fanout channel hover");
    }

    if !app.cpu_profile.is_empty() {
        app.active_tab = Tab::CpuFlame;
        b.until(&mut app, "Flame build", |a| {
            a.flame.is_some() && a.flame_build.is_none()
        });
        b.tab(&mut app, "Flame tab");
        b.hover(&mut app, "Flame hover");
        app.active_tab = Tab::Processes;
        b.until(&mut app, "Processes build", |a| {
            a.processes_view.is_some() && a.processes_rollup_build.is_none()
        });
        b.tab(&mut app, "Processes tab");
    }

    app.active_tab = Tab::Events;
    b.tab(&mut app, "Events tab");
    println!("[bench] done ({})", rss());
}
