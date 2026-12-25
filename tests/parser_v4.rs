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

//! Integration coverage for EventLog v4: a 24-byte header, providers and
//! decode blobs announced in-band, counters in a final `EVT_COUNTERS`
//! event located by the 8-byte `ELGE` tail, and `-o stream=` segments
//! whose `SEG_END` is empty. See the `synthetic_elog_v4*` fixtures.

mod support;

use event_explorer::elog_parser::*;
use support::{
    rebuild_elsr_segments, synthetic_elog_cpu_only_split_schema, synthetic_elog_v3,
    synthetic_elog_v3_reannounced, synthetic_elog_v4, synthetic_elog_v4_announced,
    synthetic_elog_v4_cpu_only_split_schema, synthetic_elog_v4_late_provider,
    synthetic_elog_v4_ops, synthetic_elog_v4_ping_seq, synthetic_elog_v4_recycled_generic,
    synthetic_elog_v4_recycled_provider_id, synthetic_elog_v4_recycled_same_name,
    synthetic_elog_v4_stream, write_temp_elog,
    V4Op::{Announce, Machine, Ping},
    CAPTURE_START, TCP_PID,
};

fn parse(bytes: &[u8]) -> ParsedCapture {
    parse_elog_bytes_with_progress(bytes, &LoadProgress::default()).expect("parse v4 fixture")
}

/// The decoded content a v4 file must share with the same events
/// written as v3: per-session event counts, parsed/skipped totals, CPU
/// samples, and per-provider counts.
fn assert_same_events(v4: &ParsedCapture, v3: &ParsedCapture) {
    let counts = |c: &ParsedCapture| {
        let mut v: Vec<(u64, usize)> = c.0.iter().map(|(k, e)| (*k, e.len())).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(counts(v4), counts(v3));
    assert_eq!(v4.8.parsed, v3.8.parsed);
    assert_eq!(v4.8.skipped_other_providers, v3.8.skipped_other_providers);
    assert_eq!(v4.3.samples.len(), v3.3.samples.len());
    assert_eq!(v4.8.capture_start, v3.8.capture_start);
    assert_eq!(v4.8.start_utc_us, v3.8.start_utc_us);
    assert_eq!(v4.8.capture_end, v3.8.capture_end);
    for name in ["tcp", "hpts", "cpu", "if"] {
        let count = |c: &ParsedCapture| {
            c.9.iter()
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("provider {name} missing"))
                .event_count
        };
        assert_eq!(count(v4), count(v3), "provider {name}");
    }
}

fn elog_event_count(c: &ParsedCapture, name: &str) -> u64 {
    c.9.iter()
        .find(|p| p.name == "elog")
        .and_then(|p| p.events.iter().find(|e| e.name == name))
        .map_or(0, |e| e.count)
}

#[test]
fn v4_with_tail_decodes_like_v3_and_surfaces_counters() {
    let (bytes, events) = synthetic_elog_v4(&[42, 7, 3, 1], true);
    assert_eq!(&bytes[bytes.len() - 4..], b"ELGE");
    let v4 = parse(&bytes);
    let v3 = parse(&synthetic_elog_v3(&[42, 7, 3, 1]));

    let fi = &v4.8;
    assert_eq!(fi.version, 4);
    assert_eq!(fi.event_count, events);
    assert_eq!(fi.dropped, 42);
    assert_eq!(fi.user_dropped_full, 7);
    assert_eq!(fi.user_dropped_prejoin, 3);
    assert_eq!(fi.user_dropped_late, 1);
    assert_eq!(fi.event_count, v3.8.event_count);
    assert_same_events(&v4, &v3);
    assert_eq!(elog_event_count(&v4, "PROVIDER_INFO"), 4);
    assert_eq!(elog_event_count(&v4, "COUNTERS"), 1);
}

#[test]
fn v4_without_tail_uses_the_last_counters_event() {
    let (mut bytes, events) = synthetic_elog_v4(&[5, 0, 0, 2], true);
    bytes.truncate(bytes.len() - 8);
    let v4 = parse(&bytes);
    assert_eq!(v4.8.version, 4);
    assert_eq!(v4.8.event_count, events);
    assert_eq!(v4.8.dropped, 5);
    assert_eq!(v4.8.user_dropped_late, 2);
    assert_same_events(&v4, &parse(&synthetic_elog_v3(&[])));
}

#[test]
fn v4_killed_writer_still_decodes_without_counters() {
    // No COUNTERS event and no tail, then a partial event: a writer
    // killed mid-write.
    let (full, _) = synthetic_elog_v4(&[9, 9, 9, 9], false);
    let counters_len = 32 + 5 * 8;
    let mut bytes = full[..full.len() - counters_len].to_vec();
    let v4 = parse(&bytes);
    assert_eq!(v4.8.event_count, 0);
    assert_eq!(v4.8.dropped, 0);
    assert_same_events(&v4, &parse(&synthetic_elog_v3(&[])));

    bytes.extend_from_slice(&[0x40, 0x00, 0x00]);
    let cut = parse(&bytes);
    assert_eq!(cut.8.parsed, v4.8.parsed);
}

#[test]
fn v4_bad_tail_magic_falls_back_to_the_forward_walk() {
    let (mut bytes, events) = synthetic_elog_v4(&[1, 2, 3, 4], true);
    let n = bytes.len();
    bytes[n - 1] = b'X';
    let v4 = parse(&bytes);
    assert_eq!(v4.8.event_count, events);
    assert_eq!(v4.8.dropped, 1);
}

#[test]
fn v4_header_only_file_is_valid() {
    let (bytes, _) = synthetic_elog_v4(&[], false);
    let v4 = parse(&bytes[..24]);
    assert_eq!(v4.8.version, 4);
    assert_eq!(v4.8.parsed, 0);
}

#[test]
fn v4_late_provider_is_announced_in_band() {
    let (bytes, late_session, late_pid) = synthetic_elog_v4_late_provider();
    let v4 = parse(&bytes);
    assert_eq!(v4.8.version, 4);
    assert_eq!(v4.8.event_count, 2);

    let early = v4.9.iter().find(|p| p.id == 1).expect("opening provider");
    assert_eq!(early.name, "tcp");
    assert_eq!(early.event_count, 1);
    let late =
        v4.9.iter()
            .find(|p| p.id == late_pid)
            .expect("late-announced provider");
    assert_eq!(late.name, "tcp");
    assert_eq!(late.event_count, 1);
    assert_eq!(late.schema_name.as_deref(), Some("tcp"));
    assert!(late.schema_divergent_events.is_empty());

    let events = v4.0.get(&late_session).expect("late provider's session");
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0].payload,
        EventPayload::In { seq: 5000, .. }
    ));
    assert_eq!(elog_event_count(&v4, "PROVIDER_INFO"), 2);
    assert_eq!(elog_event_count(&v4, "PROVIDER_BLOB"), 1);
}

#[test]
fn v4_in_band_cpu_provider_detects_split_schema() {
    let v4 = parse(&synthetic_elog_v4_cpu_only_split_schema(50));
    let v1 = parse(&synthetic_elog_cpu_only_split_schema(50));
    assert_eq!(v1.3.samples.len(), 50);
    assert_eq!(v4.3.samples.len(), v1.3.samples.len());
    assert!(v4.3.threads.is_empty());

    let sizes = run_cli(
        "v4_split_sizes.elog",
        &synthetic_elog_v4_cpu_only_split_schema(50),
        &["sizes"],
    );
    assert!(sizes.contains("CPU_SAMPLE"), "{sizes}");
    assert!(!sizes.contains("THREAD_CREATE"), "{sizes}");
}

#[test]
fn v4_recycled_provider_id_starts_a_new_provider() {
    let (bytes, pid) = synthetic_elog_v4_recycled_provider_id();
    let v4 = parse(&bytes);
    let entries: Vec<(&str, u64, Option<&str>)> =
        v4.9.iter()
            .filter(|p| p.id == pid)
            .map(|p| (p.name.as_str(), p.event_count, p.schema_name.as_deref()))
            .collect();
    assert_eq!(entries, [("tcp", 1, Some("tcp")), ("renamed", 2, None)]);
    let names: Vec<Vec<&str>> =
        v4.9.iter()
            .filter(|p| p.id == pid)
            .map(|p| p.events.iter().map(|e| e.name.as_str()).collect())
            .collect();
    assert_eq!(names, [vec!["IN"], vec!["id_100"]]);
    assert_eq!(v4.8.skipped_other_providers, 2);
    assert!(!v4.0.contains_key(&0x3000));

    let sizes = run_cli("v4_recycled_sizes.elog", &bytes, &["sizes"]);
    assert!(
        sizes
            .lines()
            .any(|l| l.starts_with("renamed") && l.contains("id_100")),
        "{sizes}"
    );

    let paths: Vec<String> = ["v4_recycled_0.elog", "v4_recycled_1.elog"]
        .iter()
        .map(|name| {
            let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
            std::fs::write(&path, &bytes).expect("write fixture");
            path.to_string_lossy().into_owned()
        })
        .collect();
    let merged = parse_elogs(&paths).expect("merge recycled-id files");
    let counts: Vec<(&str, u64)> = merged
        .9
        .iter()
        .filter(|p| p.id == pid)
        .map(|p| (p.name.as_str(), p.event_count))
        .collect();
    assert_eq!(counts, [("tcp", 2), ("renamed", 4)]);
}

#[test]
fn v4_same_name_reannounced_with_another_schema_starts_a_new_provider() {
    let v4 = parse(&synthetic_elog_v4_recycled_same_name());
    assert_eq!(v4.10.generic_events.len(), 1);
    assert_eq!(v4.8.skipped_other_providers, 2);
    let entries: Vec<(u64, Option<&str>)> =
        v4.9.iter()
            .filter(|p| p.id == 7)
            .map(|p| (p.event_count, p.schema_name.as_deref()))
            .collect();
    assert_eq!(entries, [(1, Some("probe")), (2, None)]);
    assert_eq!(
        provider_event_names(&v4.9, 7),
        [("probe", vec!["PROBE_PING"]), ("probe", vec!["id_100"])]
    );
}

#[test]
fn generic_events_name_the_provider_that_held_a_recycled_id() {
    let bytes = synthetic_elog_v4_recycled_generic();
    let out = run_cli("v4_recycled_generic.elog", &bytes, &["generic"]);
    let names: Vec<(&str, &str)> = out
        .lines()
        .filter(|l| l.contains("PING"))
        .filter_map(|l| {
            let mut cols = l.split_whitespace().skip(1);
            Some((cols.next()?, cols.next()?))
        })
        .collect();
    assert_eq!(
        names,
        [("alpha", "ALPHA_PING"), ("beta", "BETA_PING")],
        "{out}"
    );
    assert_eq!(
        provider_event_names(&parse(&bytes).9, 7),
        [("alpha", vec!["ALPHA_PING"]), ("beta", vec!["BETA_PING"])]
    );
}

#[test]
fn v4_reannounced_provider_continues_its_entry() {
    let t = CAPTURE_START;
    let bytes = synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t),
            Ping(t + 1),
            Announce("beta", t + 2),
            Ping(t + 3),
            Announce("alpha", t + 4),
            Ping(t + 5),
            Ping(t + 6),
        ],
        &[],
    );
    let v4 = parse(&bytes);
    let counts: Vec<(&str, u64)> =
        v4.9.iter()
            .filter(|p| p.id == 7)
            .map(|p| (p.name.as_str(), p.event_count))
            .collect();
    assert_eq!(counts, [("alpha", 3), ("beta", 1)]);
    assert_eq!(
        provider_event_names(&v4.9, 7),
        [("alpha", vec!["ALPHA_PING"]), ("beta", vec!["BETA_PING"])]
    );
    let names: Vec<&str> = v4
        .10
        .generic_events
        .iter()
        .map(|e| e.event_name.as_str())
        .collect();
    assert_eq!(
        names,
        ["ALPHA_PING", "BETA_PING", "ALPHA_PING", "ALPHA_PING"]
    );
    let out = run_cli("v4_reannounced.elog", &bytes, &["generic"]);
    let pnames: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("PING"))
        .filter_map(|l| l.split_whitespace().nth(1))
        .collect();
    assert_eq!(pnames, ["alpha", "beta", "alpha", "alpha"], "{out}");
}

/// Each provider entry on `id` with the names of its events.
fn provider_event_names(providers: &[Provider], id: u16) -> Vec<(&str, Vec<&str>)> {
    providers
        .iter()
        .filter(|p| p.id == id)
        .map(|p| {
            let events = p.events.iter().map(|e| e.name.as_str()).collect();
            (p.name.as_str(), events)
        })
        .collect()
}

#[test]
fn merged_ping_pong_recycling_keeps_one_entry_per_provider() {
    let t = CAPTURE_START;
    let files: [&[(&str, u64)]; 2] = [
        &[("alpha", t), ("beta", t + 10)],
        &[("beta", t + 15), ("alpha", t + 20), ("beta", t + 30)],
    ];
    let paths: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(i, seq)| {
            let bytes = synthetic_elog_v4_ping_seq(7, seq, &[], true);
            let path = write_temp_elog(&format!("v4_pingpong_{i}.elog"), &bytes);
            path.to_string_lossy().into_owned()
        })
        .collect();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_elog_cli"))
        .args(&paths)
        .arg("generic")
        .output()
        .expect("run elog_cli");
    let out = String::from_utf8_lossy(&out.stdout);
    let pnames: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("PING"))
        .filter_map(|l| l.split_whitespace().nth(1))
        .collect();
    assert_eq!(pnames, ["alpha", "beta", "beta", "alpha", "beta"], "{out}");
    let merged = parse_elogs(&paths).expect("merge ping-pong files");
    let entries: Vec<(&str, u64)> = merged
        .9
        .iter()
        .filter(|p| p.id == 7)
        .map(|p| (p.name.as_str(), p.event_count))
        .collect();
    assert_eq!(entries, [("alpha", 2), ("beta", 3)]);
    assert_eq!(
        provider_event_names(&merged.9, 7),
        [("alpha", vec!["ALPHA_PING"]), ("beta", vec!["BETA_PING"])]
    );
}

#[test]
fn v4_id_recycled_between_rolled_files_starts_a_new_provider() {
    let paths: Vec<String> = [("tcp", 1_000), ("renamed", 2_000)]
        .iter()
        .enumerate()
        .map(|(i, &(name, dt))| {
            let bytes = synthetic_elog_v4_announced(5, name, CAPTURE_START + dt, 2, &[]);
            let path = write_temp_elog(&format!("v4_recycled_across_{i}.elog"), &bytes);
            path.to_string_lossy().into_owned()
        })
        .collect();
    let merged = parse_elogs(&paths).expect("merge files with a recycled id");
    let entries: Vec<(&str, u64)> = merged
        .9
        .iter()
        .filter(|p| p.id == 5)
        .map(|p| (p.name.as_str(), p.event_count))
        .collect();
    assert_eq!(entries, [("tcp", 2), ("renamed", 2)]);
}

#[test]
fn v4_same_name_with_another_schema_across_files_starts_a_new_provider() {
    let t = CAPTURE_START;
    let files = [
        synthetic_elog_v4_ping_seq(7, &[("probe", t)], &[], true),
        synthetic_elog_v4_announced(7, "probe", t + 10, 2, &[]),
    ];
    let paths: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            let path = write_temp_elog(&format!("v4_reschema_across_{i}.elog"), bytes);
            path.to_string_lossy().into_owned()
        })
        .collect();
    let merged = parse_elogs(&paths).expect("merge files with a re-schemed provider");
    let entries: Vec<(u64, Option<&str>)> = merged
        .9
        .iter()
        .filter(|p| p.id == 7)
        .map(|p| (p.event_count, p.schema_name.as_deref()))
        .collect();
    assert_eq!(entries, [(1, Some("probe")), (2, None)]);
}

#[test]
fn v4_file_after_a_v3_file_can_recycle_its_ids() {
    let v3 = write_temp_elog("v3_before_v4.elog", &synthetic_elog_v3(&[]));
    let v4 = synthetic_elog_v4_announced(TCP_PID, "renamed", CAPTURE_START + 60_000_000, 2, &[]);
    let v4 = write_temp_elog("v4_after_v3.elog", &v4);
    let paths = [v3, v4].map(|p| p.to_string_lossy().into_owned());
    let merged = parse_elogs(&paths).expect("merge a v3 and a v4 file");
    let names: Vec<&str> = merged
        .9
        .iter()
        .filter(|p| p.id == TCP_PID)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["tcp", "renamed"]);
}

/// Merges `files` and returns provider 7's `(name, event_count)` entries.
fn merged_entries(tag: &str, files: &[Vec<u8>]) -> Vec<(String, u64)> {
    let paths: Vec<String> = files
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            let path = write_temp_elog(&format!("v4_{tag}_{i}.elog"), bytes);
            path.to_string_lossy().into_owned()
        })
        .collect();
    let merged = parse_elogs(&paths).expect("merge v4 files");
    merged
        .9
        .iter()
        .filter(|p| p.id == 7)
        .map(|p| (p.name.clone(), p.event_count))
        .collect()
}

fn entries(v: &[(&str, u64)]) -> Vec<(String, u64)> {
    v.iter().map(|&(n, c)| (n.to_string(), c)).collect()
}

fn merged_paths(tag: &str, files: &[Vec<u8>]) -> Vec<String> {
    files
        .iter()
        .enumerate()
        .map(|(i, bytes)| {
            let path = write_temp_elog(&format!("{tag}_{i}.elog"), bytes);
            path.to_string_lossy().into_owned()
        })
        .collect()
}

/// Provider 7's `(name, event_count, has schema)` entries.
fn id7(providers: &[Provider]) -> Vec<(&str, u64, bool)> {
    providers
        .iter()
        .filter(|p| p.id == 7)
        .map(|p| (p.name.as_str(), p.event_count, p.schema_id.is_some()))
        .collect()
}

#[test]
fn merged_v3_files_with_an_in_band_recycle_keep_both_holders() {
    let paths = merged_paths(
        "v3_recycle",
        &[
            synthetic_elog_v3_reannounced(CAPTURE_START, "beta", [0; 16]),
            synthetic_elog_v3_reannounced(CAPTURE_START + 10_000_000, "beta", [0; 16]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v3 files");
    assert_eq!(id7(&merged.9), [("alpha", 2, false), ("beta", 2, false)]);
}

#[test]
fn merged_v3_file_recycling_an_id_under_a_new_name_starts_a_new_entry() {
    let paths = merged_paths(
        "v3_cross_file_recycle",
        &[
            synthetic_elog_v3_reannounced(CAPTURE_START, "alpha", [0; 16]),
            synthetic_elog_v3_reannounced(CAPTURE_START + 10_000_000, "beta", [0; 16]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v3 files");
    assert_eq!(id7(&merged.9), [("alpha", 3, false), ("beta", 1, false)]);
}

#[test]
fn merged_v3_in_band_recycle_then_v4() {
    let paths = merged_paths(
        "v3_recycle_v4",
        &[
            synthetic_elog_v3_reannounced(CAPTURE_START, "beta", [0; 16]),
            synthetic_elog_v4_announced(9, "gamma", CAPTURE_START + 10_000_000, 2, &[]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v3 then v4");
    assert_eq!(id7(&merged.9), [("alpha", 1, false), ("beta", 1, false)]);
    assert!(merged.9.iter().any(|p| p.id == 9 && p.name == "gamma"));
}

#[test]
fn merged_v3_reschema_keeps_one_entry_per_schema() {
    let paths = merged_paths(
        "v3_reschema",
        &[
            synthetic_elog_v3_reannounced(CAPTURE_START, "alpha", [0xAB; 16]),
            synthetic_elog_v3_reannounced(CAPTURE_START + 10_000_000, "alpha", [0xAB; 16]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v3 files");
    assert_eq!(id7(&merged.9), [("alpha", 2, false), ("alpha", 2, true)]);
}

#[test]
fn merged_elog_bookkeeping_keeps_one_entry() {
    // Only the first file has events from an unannounced id.
    let t = CAPTURE_START;
    let paths = merged_paths(
        "v4_elog_row",
        &[
            synthetic_elog_v4_ops(7, &[Ping(t)], &[]),
            synthetic_elog_v4_ops(7, &[Announce("alpha", t + 10), Ping(t + 11)], &[]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v4 files");
    let elog: Vec<u16> = merged
        .9
        .iter()
        .filter(|p| p.name == "elog")
        .map(|p| p.id)
        .collect();
    assert_eq!(elog.len(), 1);
    assert!(merged.9.iter().any(|p| p.name == "provider_7" && p.id == 7));
}

#[test]
fn unknown_id_later_announced_keeps_its_id_and_one_elog_entry() {
    // Id 7 logs before any announcement, then is announced as alpha.
    let t = CAPTURE_START;
    let unknown_first =
        synthetic_elog_v4_ops(7, &[Ping(t), Announce("alpha", t + 1), Ping(t + 2)], &[]);
    let single = parse(&unknown_first);
    let ids = |providers: &[Provider]| -> Vec<(String, u16, u64)> {
        let mut v: Vec<_> = providers
            .iter()
            .map(|p| (p.name.clone(), p.id, p.event_count))
            .filter(|(name, ..)| name != "elog")
            .collect();
        v.sort();
        v
    };
    let elog_ids = |providers: &[Provider]| -> Vec<u16> {
        providers
            .iter()
            .filter(|p| p.name == "elog")
            .map(|p| p.id)
            .collect()
    };
    assert_eq!(
        ids(&single.9),
        [("alpha".into(), 7, 1), ("provider_7".into(), 7, 1)]
    );
    assert_eq!(elog_ids(&single.9), [u16::MAX]);

    let paths = merged_paths(
        "v4_unknown_then_announced",
        &[
            unknown_first,
            synthetic_elog_v4_ops(7, &[Announce("alpha", t + 10), Ping(t + 11)], &[]),
        ],
    );
    let merged = parse_elogs(&paths).expect("merge v4 files");
    assert_eq!(
        ids(&merged.9),
        [("alpha".into(), 7, 2), ("provider_7".into(), 7, 1)]
    );
    assert_eq!(elog_ids(&merged.9), [u16::MAX]);
}

#[test]
fn merged_idle_holder_of_a_recycled_id_is_continued() {
    let t = CAPTURE_START;
    let got = merged_entries(
        "idle_holder",
        &[
            synthetic_elog_v4_ops(
                7,
                &[Announce("alpha", t), Ping(t + 1), Announce("beta", t + 5)],
                &[],
            ),
            synthetic_elog_v4_ops(7, &[Announce("beta", t + 100), Ping(t + 101)], &[]),
            synthetic_elog_v4_ops(7, &[Announce("beta", t + 200)], &[]),
        ],
    );
    assert_eq!(got, entries(&[("alpha", 1), ("beta", 1)]));
}

#[test]
fn merged_old_name_after_an_idle_holder_continues_its_entry() {
    let t = CAPTURE_START;
    let got = merged_entries(
        "idle_return",
        &[
            synthetic_elog_v4_ops(
                7,
                &[Announce("alpha", t), Ping(t + 1), Announce("beta", t + 5)],
                &[],
            ),
            synthetic_elog_v4_ops(7, &[Announce("alpha", t + 100), Ping(t + 101)], &[]),
        ],
    );
    assert_eq!(got, entries(&[("alpha", 2), ("beta", 0)]));
}

#[test]
fn merged_overlapping_session_files_keep_one_provider() {
    // `-r -o` per-session files all open at the input start; s2 logs first.
    let t = CAPTURE_START;
    let got = merged_entries(
        "overlap",
        &[
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 50), Ping(t + 90)], &[]),
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 20)], &[]),
        ],
    );
    assert_eq!(got, entries(&[("alpha", 3)]));
}

#[test]
fn review_overlap_tie_by_filename() {
    // Per-session `-r -o` files: every snapshot stamped with the same
    // capture_start.
    let t = CAPTURE_START;
    let got = merged_entries(
        "review_tie",
        &[
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 10)], &[]),
            synthetic_elog_v4_ops(7, &[Announce("beta", t), Ping(t + 60)], &[]),
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 20)], &[]),
        ],
    );
    assert_eq!(got, entries(&[("alpha", 2), ("beta", 1)]));
}

#[test]
fn review_stale_snapshot_before_drained_late_bind() {
    // file1 rolls at t+100: its opening snapshot still names alpha, and
    // beta's late-bind announcement drains in after it, stamped t+99.
    let t = CAPTURE_START;
    let got = merged_entries(
        "review_stale",
        &[
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 1)], &[]),
            synthetic_elog_v4_ops(
                7,
                &[
                    Announce("alpha", t + 100),
                    Announce("beta", t + 99),
                    Ping(t + 105),
                ],
                &[],
            ),
            synthetic_elog_v4_ops(7, &[Announce("beta", t + 200), Ping(t + 201)], &[]),
        ],
    );
    assert_eq!(got, entries(&[("alpha", 1), ("beta", 2)]));
}

#[test]
fn merged_drop_counters_add_up_across_runs() {
    // Cumulative per run; the third file starts a new run.
    let drops = [[5, 1, 0, 0], [9, 1, 0, 2], [3, 0, 0, 0], [4, 0, 1, 0]];
    let mut paths: Vec<String> = drops
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let ts = CAPTURE_START + 1_000 * (i as u64 + 1);
            let bytes = synthetic_elog_v4_announced(5, "tcp", ts, 2, d);
            let path = write_temp_elog(&format!("v4_drops_{i}.elog"), &bytes);
            path.to_string_lossy().into_owned()
        })
        .collect();
    paths.reverse();
    let fi = parse_elogs(&paths).expect("merge drop-counter files").8;
    assert_eq!(
        [
            fi.dropped,
            fi.user_dropped_full,
            fi.user_dropped_prejoin,
            fi.user_dropped_late
        ],
        [13, 1, 1, 2]
    );
    assert_eq!(fi.event_count, 8);
}

/// Writes each `(name, seq, drops, closed)` as a
/// [`synthetic_elog_v4_ping_seq`] file on provider 5 and returns the
/// merged drop counters.
fn merged_drops(files: &[(&str, &[u64], &[u64], bool)]) -> [u64; 4] {
    let paths: Vec<String> = files
        .iter()
        .map(|&(name, at, drops, closed)| {
            let seq: Vec<(&str, u64)> = at.iter().map(|&dt| ("tcp", CAPTURE_START + dt)).collect();
            let bytes = synthetic_elog_v4_ping_seq(5, &seq, drops, closed);
            write_temp_elog(name, &bytes).to_string_lossy().into_owned()
        })
        .collect();
    let fi = parse_elogs(&paths).expect("merge drop-counter files").8;
    [
        fi.dropped,
        fi.user_dropped_full,
        fi.user_dropped_prejoin,
        fi.user_dropped_late,
    ]
}

#[test]
fn merged_drop_counters_follow_close_order() {
    // Per-session files: s1 opens first and closes last.
    let drops = merged_drops(&[
        ("v4_session_1.elog", &[1, 100], &[50], true),
        ("v4_session_2.elog", &[5], &[20], true),
    ]);
    assert_eq!(drops, [50, 0, 0, 0]);
}

#[test]
fn merged_drop_counters_take_the_max_of_overlapping_files() {
    // s1 idles after t+50 and holds the exit counters; s2 logs until t+80
    // and closes at its SESSION_END.
    let t = CAPTURE_START;
    let paths: Vec<String> = [
        synthetic_elog_v4_ops(5, &[Announce("tcp", t), Ping(t + 1), Ping(t + 50)], &[50]),
        synthetic_elog_v4_ops(
            5,
            &[Announce("tcp", t + 4), Ping(t + 5), Ping(t + 80)],
            &[20],
        ),
    ]
    .iter()
    .enumerate()
    .map(|(i, bytes)| {
        let path = write_temp_elog(&format!("v4_overlap_drops_{i}.elog"), bytes);
        path.to_string_lossy().into_owned()
    })
    .collect();
    let fi = parse_elogs(&paths)
        .expect("merge overlapping session files")
        .8;
    assert_eq!(fi.dropped, 50);
}

#[test]
fn merged_drop_spans_start_at_the_header_not_a_drained_announcement() {
    // The second run opens at t+100; a late-bind announcement drained from
    // its ring carries t+99, when the first file's last event landed.
    let t = CAPTURE_START;
    let paths: Vec<String> = [
        synthetic_elog_v4_ops(5, &[Announce("tcp", t), Ping(t + 1), Ping(t + 99)], &[10]),
        synthetic_elog_v4_ops(
            5,
            &[
                Announce("tcp", t + 100),
                Announce("udp", t + 99),
                Ping(t + 105),
            ],
            &[4],
        ),
    ]
    .iter()
    .enumerate()
    .map(|(i, bytes)| {
        let path = write_temp_elog(&format!("v4_drained_span_{i}.elog"), bytes);
        path.to_string_lossy().into_owned()
    })
    .collect();
    let fi = parse_elogs(&paths).expect("merge two runs").8;
    assert_eq!(fi.dropped, 14);
}

#[test]
fn merged_drop_spans_use_an_untrimmed_header_start() {
    // The second file's three early events and 70 s gap look like drained
    // backlog, which trims its origin past the first file's end.
    let t = CAPTURE_START;
    let paths = merged_paths(
        "v4_trimmed_span",
        &[
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 50)], &[10]),
            synthetic_elog_v4_ops(
                7,
                &[
                    Announce("alpha", t),
                    Ping(t + 1),
                    Ping(t + 2),
                    Ping(t + 3),
                    Ping(t + 70_000_000),
                    Ping(t + 300_000_000),
                ],
                &[5],
            ),
        ],
    );
    let fi = parse_elogs(&paths).expect("merge session files").8;
    assert_eq!(fi.dropped, 10);
    assert!(fi.sources.iter().all(|s| s.capture_start == t));
}

#[test]
fn merged_drop_counters_start_a_new_run_when_any_counter_drops() {
    let drops = merged_drops(&[
        ("v4_run_1.elog", &[1], &[100, 5], true),
        ("v4_run_2.elog", &[50], &[150, 0], true),
    ]);
    assert_eq!(drops, [250, 5, 0, 0]);
}

#[test]
fn merged_drop_counters_skip_an_unclosed_file_in_the_middle() {
    let drops = merged_drops(&[
        ("v4_unclosed_mid_0.elog", &[1], &[10, 1], true),
        ("v4_unclosed_mid_1.elog", &[20], &[], false),
        ("v4_unclosed_mid_2.elog", &[40], &[12, 1], true),
    ]);
    assert_eq!(drops, [12, 1, 0, 0]);
}

#[test]
fn merged_drop_counters_skip_an_unclosed_file_at_the_end() {
    // The last file to open never closes; the first one closes after it.
    let drops = merged_drops(&[
        ("v4_unclosed_end_0.elog", &[1, 100], &[30, 1], true),
        ("v4_unclosed_end_1.elog", &[5], &[10, 1], true),
        ("v4_unclosed_end_2.elog", &[20], &[], false),
    ]);
    assert_eq!(drops, [30, 1, 0, 0]);
}

#[test]
fn v4_stream_segment_rebuilds_with_empty_seg_end() {
    let (stream, final_counters) = synthetic_elog_v4_stream(true);
    let segs = rebuild_elsr_segments(&stream);
    assert_eq!(segs.len(), 1);
    let seg = &segs[0];
    assert_eq!(&seg[..4], b"ELOG");
    assert_eq!(&seg[seg.len() - 4..], b"ELGE");

    let v4 = parse(seg);
    assert_eq!(v4.8.version, 4);
    // Three cumulative COUNTERS events; the last one (via the tail) wins.
    assert_eq!(elog_event_count(&v4, "COUNTERS"), 3);
    assert_eq!(v4.8.dropped, final_counters[0]);
    assert_eq!(v4.8.user_dropped_full, final_counters[1]);
    assert_eq!(v4.8.user_dropped_late, final_counters[3]);
    assert_eq!(v4.8.event_count, final_counters[4]);
    let (file, events) = synthetic_elog_v4(&[], true);
    assert_eq!(v4.8.event_count, events);
    assert_same_events(&v4, &parse(&file));
}

#[test]
fn v4_stream_segment_without_seg_end_still_decodes() {
    let (stream, final_counters) = synthetic_elog_v4_stream(false);
    let segs = rebuild_elsr_segments(&stream);
    assert_eq!(segs.len(), 1);
    let v4 = parse(&segs[0]);
    assert_eq!(v4.8.event_count, final_counters[4]);
    assert_same_events(&v4, &parse(&synthetic_elog_v4(&[], true).0));
}

#[test]
fn v4_stream_segment_cut_before_close_uses_the_last_sync_counters() {
    // The shipper lost everything after the second SEG_SYNC: no tail,
    // so the counters are the last ones before that sync.
    let (stream, _) = synthetic_elog_v4_stream(false);
    let mut off = 8;
    let mut syncs = 0;
    while syncs < 2 {
        let hdr = u32::from_le_bytes(stream[off..off + 4].try_into().unwrap());
        if hdr & 0xff == 4 {
            syncs += 1;
        }
        off += 4 + (hdr >> 8) as usize;
    }
    let segs = rebuild_elsr_segments(&stream[..off]);
    let v4 = parse(&segs[0]);
    assert_eq!(v4.8.dropped, 20);
    assert_eq!(v4.8.user_dropped_full, 1);
    assert_eq!(elog_event_count(&v4, "COUNTERS"), 2);
    assert!(v4.8.event_count > 0);
    assert!(v4.8.parsed < parse(&synthetic_elog_v3(&[])).8.parsed);
}

fn run_cli(name: &str, bytes: &[u8], args: &[&str]) -> String {
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, bytes).expect("write fixture");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_elog_cli"))
        .arg(&path)
        .args(args)
        .output()
        .expect("run elog_cli");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn v4_cli_prints_counters_and_sizes() {
    let (bytes, events) = synthetic_elog_v4(&[42, 7, 3, 1], true);
    let info = run_cli("v4_info.elog", &bytes, &["stats"]);
    assert!(info.contains("version:         4"), "{info}");
    assert!(
        info.contains(&format!("events (header): {events}")),
        "{info}"
    );
    assert!(info.contains("dropped:         42"), "{info}");

    let v4 = run_cli("v4_sizes.elog", &bytes, &["sizes"]);
    let v3 = run_cli("v3_sizes.elog", &synthetic_elog_v3(&[]), &["sizes"]);
    for name in ["CPU_SAMPLE", "TCP_SAMPLE", "IF_SAMPLE"] {
        let row = |out: &str| {
            out.lines()
                .find(|l| l.contains(name))
                .map(|l| l.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        };
        assert!(row(&v4).is_some(), "{name} missing from v4 sizes:\n{v4}");
        assert_eq!(row(&v4), row(&v3), "{name}");
    }
    assert!(v4.contains("COUNTERS"), "{v4}");
    assert!(v4.contains("PROVIDER_INFO"), "{v4}");
    assert!(
        v4.lines()
            .any(|l| l.trim_start().starts_with("tail:            8 B")),
        "{v4}"
    );
    assert!(!v3.contains("tail:"), "{v3}");
}

#[test]
fn unknown_version_is_rejected() {
    let (mut bytes, _) = synthetic_elog_v4(&[], true);
    bytes[4..8].copy_from_slice(&5u32.to_le_bytes());
    let Err(err) = parse_elog_bytes_with_progress(&bytes, &LoadProgress::default()) else {
        panic!("version 5 parsed");
    };
    assert!(err.to_string().contains("version 5"), "{err}");

    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("v5_sizes.elog");
    std::fs::write(&path, &bytes).expect("write fixture");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_elog_cli"))
        .arg(&path)
        .arg("sizes")
        .output()
        .expect("run elog_cli");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("version 5"), "{stderr}");
}

#[test]
fn quiet_v4_file_starts_at_its_header() {
    // Three early events and a 70 s gap look like drained backlog.
    let t = CAPTURE_START;
    let c = parse(&synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t),
            Ping(t + 1),
            Ping(t + 2),
            Ping(t + 3),
            Ping(t + 70_000_000),
            Ping(t + 300_000_000),
        ],
        &[],
    ));
    assert_eq!(c.8.capture_start, t);
    assert_eq!(c.8.backlog_events, 0);
}

#[test]
fn merged_quiet_session_file_keeps_the_earliest_origin() {
    let t = CAPTURE_START;
    let paths = merged_paths(
        "v4_quiet_origin",
        &[
            synthetic_elog_v4_ops(
                7,
                &[
                    Announce("alpha", t),
                    Ping(t + 1),
                    Ping(t + 2),
                    Ping(t + 3),
                    Ping(t + 70_000_000),
                    Ping(t + 300_000_000),
                ],
                &[],
            ),
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 50)], &[]),
        ],
    );
    let fi = parse_elogs(&paths).expect("merge session files").8;
    assert_eq!(fi.capture_start, t);
    assert!(fi.sources.iter().all(|s| s.capture_start == t));
}

const DAY_US: u64 = 86_400_000_000;

/// The wall-clock time `fi` gives monotonic `ts`.
fn utc(fi: &FileInfo, ts: u64) -> u64 {
    event_explorer::app::utc_axis_origin(true, Some(fi), ts).expect("utc anchor")
}

#[test]
fn merged_backlog_keeps_the_header_utc_anchor() {
    // The first file drains a day-old event from a provider's ring.
    let t = CAPTURE_START + 2 * DAY_US;
    let a = synthetic_elog_v4_ops(
        7,
        &[Announce("alpha", t), Ping(t - DAY_US), Ping(t + 1_000)],
        &[],
    );
    let b = synthetic_elog_v4_ops(
        7,
        &[Announce("alpha", t + 10_000_000), Ping(t + 10_000_001)],
        &[],
    );
    let alone = parse(&a).8;
    let paths = merged_paths("v4_backlog_utc", &[a, b]);
    let merged = parse_elogs(&paths).expect("merge rolled files").8;
    assert_eq!(merged.capture_start, t);
    assert_eq!(utc(&merged, t + 1_000), utc(&alone, t + 1_000));
}

#[test]
fn merged_files_sort_by_header_not_backlog() {
    // The later file drains an event older than the first file's header.
    let t = CAPTURE_START + 2 * DAY_US;
    let a = synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 1)], &[]);
    let b = synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t + 10_000_000),
            Ping(t - DAY_US),
            Ping(t + 10_000_001),
        ],
        &[],
    );
    let alone = parse(&a).8;
    let paths = merged_paths("v4_backlog_order", &[a, b]);
    let merged = parse_elogs(&paths).expect("merge rolled files").8;
    assert_eq!(merged.capture_start, t);
    assert_eq!(utc(&merged, t + 1), utc(&alone, t + 1));
    let names: Vec<&str> = merged.sources.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["v4_backlog_order_0.elog", "v4_backlog_order_1.elog"]
    );
}

#[test]
fn merged_drop_spans_ignore_backlog() {
    // The second run starts an hour after the first ends but drains a
    // day-old event.
    let t = CAPTURE_START + 2 * DAY_US;
    let hour = 3_600_000_000;
    let paths = merged_paths(
        "v4_backlog_drops",
        &[
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 1)], &[5]),
            synthetic_elog_v4_ops(
                7,
                &[
                    Announce("alpha", t + hour),
                    Ping(t - DAY_US),
                    Ping(t + hour + 1),
                ],
                &[3],
            ),
        ],
    );
    let fi = parse_elogs(&paths).expect("merge two runs").8;
    assert_eq!(fi.dropped, 8);
}

#[test]
fn v4_backlog_is_counted_without_moving_the_origin() {
    let t = CAPTURE_START + 2 * DAY_US;
    let bytes = synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t),
            Ping(t - DAY_US),
            Ping(t - DAY_US + 5),
            Ping(t + 1_000),
        ],
        &[],
    );
    let fi = parse(&bytes).8;
    assert_eq!(fi.capture_start, t);
    assert_eq!(fi.backlog_events, 2);
    assert_eq!(fi.backlog_start, t - DAY_US);
    let info = run_cli("v4_backlog_info.elog", &bytes, &["stats"]);
    assert!(
        info.contains("backlog:         2 event(s) spanning 86400.001s before live start"),
        "{info}"
    );
    assert!(info.contains("live start:      172801001000 us"), "{info}");
}

#[test]
fn delivery_lag_is_not_backlog() {
    // elog reads the header's clock when it writes the first event, so
    // the first drained events are stamped a little before it.
    let t = CAPTURE_START + 2 * DAY_US;
    let bytes = synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t),
            Ping(t - 300),
            Ping(t - 200),
            Ping(t + 5),
        ],
        &[],
    );
    let fi = parse(&bytes).8;
    assert_eq!(fi.backlog_events, 0);
    assert_eq!(fi.live_start, t);
}

#[test]
fn rolled_file_opening_on_backlog_keeps_its_drops() {
    // A rolled file starts at its first event, here a day-old record
    // drained an hour after the first run ended.
    let t = CAPTURE_START + 2 * DAY_US;
    let hour = 3_600_000_000;
    let run2 = synthetic_elog_v4_ops(
        7,
        &[
            Announce("alpha", t - DAY_US),
            Ping(t - DAY_US),
            Ping(t + hour + 1),
        ],
        &[3],
    );
    let alone = parse(&run2).8;
    assert_eq!(alone.capture_start, t - DAY_US);
    assert_eq!(alone.live_start, t + hour + 1);
    assert_eq!(alone.backlog_events, 1);
    let paths = merged_paths(
        "v4_rolled_backlog_drops",
        &[
            run2,
            synthetic_elog_v4_ops(7, &[Announce("alpha", t), Ping(t + 1)], &[5]),
        ],
    );
    let fi = parse_elogs(&paths).expect("merge two runs").8;
    assert_eq!(fi.dropped, 8);
    assert_eq!(fi.capture_start, t);
    assert_eq!(fi.backlog_events, 1);
    assert_eq!(fi.backlog_start, t - DAY_US);
    let names: Vec<&str> = fi.sources.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "v4_rolled_backlog_drops_1.elog",
            "v4_rolled_backlog_drops_0.elog"
        ]
    );
}

#[test]
fn merge_refuses_files_from_different_machines() {
    let t = CAPTURE_START;
    let file = |uuid: Option<&str>, at: u64| match uuid {
        Some(u) => synthetic_elog_v4_ops(
            7,
            &[Machine(u, at), Announce("alpha", at), Ping(at + 1)],
            &[],
        ),
        None => synthetic_elog_v4_ops(7, &[Announce("alpha", at), Ping(at + 1)], &[]),
    };
    let host_a = "11111111-2222-3333-4444-555555555555";
    let host_b = "66666666-7777-8888-9999-000000000000";

    // Another machine has its own boot time, so its UTC anchor differs.
    let mut b = file(Some(host_b), t + 10);
    let utc = u64::from_le_bytes(b[16..24].try_into().unwrap()) + 3_600_000_000;
    b[16..24].copy_from_slice(&utc.to_le_bytes());
    let paths = merged_paths("v4_two_hosts", &[file(Some(host_a), t), b]);
    let err = parse_elogs(&paths)
        .expect_err("files from two hosts")
        .to_string();
    assert!(err.contains("different machines"), "{err}");

    let paths = merged_paths(
        "v4_one_host",
        &[file(Some(host_a), t), file(Some(host_a), t + 10)],
    );
    let fi = parse_elogs(&paths).expect("files from one host").8;
    assert_eq!(fi.machine.expect("machine info").hostuuid, host_a);

    let paths = merged_paths(
        "v4_unnamed_host",
        &[file(Some(host_a), t), file(None, t + 10)],
    );
    parse_elogs(&paths).expect("a file without a host uuid");
}
