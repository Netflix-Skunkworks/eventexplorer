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

/// Decode and ingest one `fanout_node` / `ella_relay` channel-layer event
/// into `prof`.
#[allow(clippy::too_many_arguments)]
pub fn ingest_ella_relay(
    prof: &mut EllaProfile,
    ts: u64,
    cpu: u16,
    tid: i32,
    provider_id: u16,
    session_id: u64,
    event_id: u32,
    data: &[u8],
    off: usize,
    size: usize,
    schema: Option<&ProviderSchema>,
) -> bool {
    let r = PayloadReader::new(schema, event_id, data, off, size);
    let session_id = prof.session_key(provider_id, session_id);
    match event_id {
        EVT_ELLA_RELAY_INSTANCE_ATTACH if r.typed() || size >= 5 => {
            let instance_id = r.u32("instance_id", 0);
            let side = r.u8("side", 4);
            prof.instances.insert((provider_id, instance_id), side);
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::InstanceAttach { instance_id, side },
            );
            true
        }
        EVT_ELLA_RELAY_NODE_INFO if r.typed() || size >= 1 => {
            let role = r.u8("role", 0);
            let version = r.cstr("version", 1, 64);
            prof.roles.insert(provider_id, role);
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::NodeInfo { role, version },
            );
            true
        }
        EVT_ELLA_RELAY_NODE_IDENTITY if r.typed() || size >= 4 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::NodeIdentity {
                    relay_id: r.u32("relay_id", 0),
                },
            );
            true
        }
        EVT_ELLA_RELAY_RELAY_ERROR if r.typed() || size >= 18 => {
            let (subscriber_address, subscriber_port) = if r.typed() {
                (
                    r.ip_or_cstr("subscriber_address", 18, 48),
                    r.u16("subscriber_port", 13),
                )
            } else {
                let legacy = size == 20 || size >= 69;
                if size >= 69 {
                    (
                        read_cstr(data, off + 21, 48),
                        if size >= 72 {
                            read_u16(data, off + 70)
                        } else {
                            0
                        },
                    )
                } else if legacy {
                    (String::new(), 0)
                } else {
                    let len = data[off + 17] as usize;
                    let port = read_u16(data, off + 13);
                    if len > 0 && 18 + len <= size {
                        (format_ip_addr(&data[off + 18..off + 18 + len]), port)
                    } else {
                        (String::new(), port)
                    }
                }
            };
            let packed = r.typed() || !(size == 20 || size >= 69);
            let payload = EllaPayload::RelayError(Box::new(RelayErrorData {
                code: r.u8("code", 0),
                instance_id: r.u32("instance_id", if packed { 1 } else { 4 }),
                channel_id: r.u32("channel_id", if packed { 5 } else { 8 }),
                channel_id_known: r.u8("channel_id_known", if packed { 15 } else { 12 }) != 0,
                detail: r.u32("detail", if packed { 9 } else { 16 }),
                message_type: r.u8("message_type", if packed { 16 } else { 20 }),
                subscriber_address,
                subscriber_port,
            }));
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_SESSION_CREATE if r.typed() || size >= 69 => {
            let channel_name = r.cstr("channel_name", 0, 64);
            let session_id = prof.begin_session(provider_id, session_id, &channel_name);
            let payload = EllaPayload::SessionCreate {
                channel_name,
                version: r.u8("version", 64),
                instance_id: r.u32("instance_id", if size >= 72 { 68 } else { 65 }),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_SESSION_DESTROY => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::SessionDestroy,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_STATE if r.typed() || size >= 10 => {
            let packed = r.typed() || size < 12;
            let payload = EllaPayload::ChannelState {
                state: r.u8("state", 0),
                reason: r.u8("reason", 1),
                instance_id: r.u32("instance_id", if packed { 2 } else { 4 }),
                subscribers: r.u32("subscribers", if packed { 6 } else { 8 }),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_ID_ASSIGNED if r.typed() || size >= 8 => {
            let instance_id = r.u32("instance_id", 0);
            let channel_id = r.u32("channel_id", 4);
            let joined = prof
                .channel_id_sessions
                .entry((instance_id, channel_id))
                .or_default();
            joined.retain(|&k| k != (provider_id, session_id));
            joined.push((provider_id, session_id));
            let payload = EllaPayload::ChannelIdAssigned {
                instance_id,
                channel_id,
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_ERROR if r.typed() || size >= 9 => {
            let packed = r.typed() || size < 12 || size == 13;
            let payload = EllaPayload::ChannelError {
                code: r.u8("code", 0),
                instance_id: r.u32("instance_id", if packed { 1 } else { 4 }),
                detail: r.u32("detail", if packed { 5 } else { 8 }),
                requested: r.u32("requested", if packed { 9 } else { 12 }),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_DESTROYED if r.typed() || size >= 9 => {
            let packed = r.typed() || size < 12;
            let payload = EllaPayload::ChannelDestroyed {
                reason: r.u8("reason", 0),
                instance_id: r.u32("instance_id", if packed { 1 } else { 4 }),
                subscribers: r.u32("subscribers", if packed { 5 } else { 8 }),
                late_packets: r.u64("late_packets", if packed { 9 } else { 16 }),
                late_bytes: r.u64("late_bytes", if packed { 17 } else { 24 }),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_SUBSCRIBER if r.typed() || size >= 13 => {
            let (subscriber_address, subscriber_port, subscribers) = if r.typed() {
                (
                    r.ip_or_cstr("subscriber_address", 13, 48),
                    r.u16("subscriber_port", 10),
                    r.u32("subscribers", 6),
                )
            } else if size >= 64 {
                (
                    read_cstr(data, off + 8, 48),
                    read_u16(data, off + 56),
                    read_u32(data, off + 60),
                )
            } else {
                let subscribers = read_u32(data, off + 6);
                let port = read_u16(data, off + 10);
                let len = data[off + 12] as usize;
                let address = if len > 0 && 13 + len <= size {
                    format_ip_addr(&data[off + 13..off + 13 + len])
                } else {
                    String::new()
                };
                (address, port, subscribers)
            };
            let payload = EllaPayload::ChannelSubscriber {
                state: subscriber_state(&r, r.u8("state", 0)),
                reason: r.u8("reason", 1),
                instance_id: r.u32("instance_id", if r.typed() || size < 64 { 2 } else { 4 }),
                subscriber_address,
                subscriber_port,
                subscribers,
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_SUBSCRIBER_CLIENT if r.typed() || size >= 27 => {
            let addr = r.in6_addr("subscriber_address", 10);
            let pbcid_len = r.u8("pbcid_len", 26) as usize;
            let payload = EllaPayload::SubscriberClient(Box::new(SubscriberClientData {
                instance_id: r.u32("instance_id", 0),
                client_id: r.u32("client_id", 4),
                subscriber_address: addr
                    .to_ipv4_mapped()
                    .map_or_else(|| addr.to_string(), |a| a.to_string()),
                subscriber_port: r.u16("subscriber_port", 8),
                pbcid: r.text("pbcid", 27, pbcid_len),
            }));
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_SUBSCRIBER_JOINED if r.typed() || size >= 19 => {
            let payload = EllaPayload::SubscriberJoin(Box::new(SubscriberJoinData {
                instance_id: r.u32("instance_id", 0),
                sub_id: r.u32("sub_id", 4),
                client_id: r.u32("client_id", 8),
                request_id: r.u32("request_id", 12),
                subscriber_address: String::new(),
                subscriber_port: 0,
                pending_ms: r.u16("pending_ms", 16),
                replay: r.u8("replay", 18) != 0,
                pbcid: String::new(),
            }));
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_SUBSCRIBER_LEAVE if r.typed() || size >= 29 => {
            let payload = EllaPayload::SubscriberLeave {
                instance_id: r.u32("instance_id", 0),
                sub_id: r.u32("sub_id", 4),
                reason: r.u8("reason", 8),
                duration_ms: r.u32("duration_ms", 9),
                packets: r.u32("packets", 13),
                bytes: r.u64("bytes", 17),
                objects: r.u32("objects", 25),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_OBJECT_STATE if r.typed() || size >= 18 => {
            let packed = r.typed() || size < 24;
            let payload = EllaPayload::ObjectState {
                state: r.u8("state", 0),
                instance_id: r.u32("instance_id", if packed { 1 } else { 4 }),
                boundary_index: r.u8("boundary_index", if packed { 5 } else { 8 }),
                first_packet: r.u32("first_packet", if packed { 6 } else { 12 }),
                packets: r.u32("packets", if packed { 10 } else { 16 }),
                bytes: r.u32("bytes", if packed { 14 } else { 20 }),
            };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                payload,
            );
            true
        }
        EVT_ELLA_RELAY_CHANNEL_COUNT if r.typed() || size >= 20 => {
            prof.counts.push(EllaChannelCount {
                ts,
                provider_id,
                instance_id: r.u32("instance_id", 0),
                channels: r.u32("channels", 4),
                channels_pending_leave: r.u32("channels_pending_leave", 8),
                channels_pending_retire: r.u32("channels_pending_retire", 12),
                subscribers: r.u32("subscribers", 16),
                sessions: r.u32("sessions", 20),
            });
            true
        }
        EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL if r.typed() || size >= 8 => {
            let (leave_up, leave_dn, retire_up, retire_dn, sub_up, sub_dn) =
                if r.typed() || size >= 32 {
                    (
                        r.u32("channels_pending_leave_up", 8),
                        r.u32("channels_pending_leave_dn", 12),
                        r.u32("channels_pending_retire_up", 16),
                        r.u32("channels_pending_retire_dn", 20),
                        r.u32("subscribers_up", 24),
                        r.u32("subscribers_dn", 28),
                    )
                } else if size >= 24 {
                    (
                        0,
                        read_u32(data, off + 8),
                        0,
                        read_u32(data, off + 12),
                        read_u32(data, off + 16),
                        read_u32(data, off + 20),
                    )
                } else {
                    (0, 0, 0, 0, 0, 0)
                };
            // objects_* land at 32/36. Current 40 B stops there (the
            // counters come in TRAFFIC_STATS / DELIVERED_STATS); older
            // captures carry them inline. Typed ingest reads by name;
            // untyped needs the packed 104-byte (64-bit bytes) or the
            // earlier 92-byte layout.
            let (objects_up, objects_dn) = if r.typed() || size >= 40 {
                (r.u32("objects_up", 32), r.u32("objects_dn", 36))
            } else {
                (0, 0)
            };
            let (
                packets_up,
                packets_dn,
                bytes_up,
                bytes_dn,
                joins_up,
                joins_dn,
                switches_up,
                switches_dn,
                packets_dlvr,
                bytes_dlvr,
                joins_dlvr,
                switches_dlvr,
                new_clients,
            ) = if r.typed() || size >= 104 {
                (
                    r.u32("packets_up", 40),
                    r.u32("packets_dn", 44),
                    r.u64("bytes_up", 48),
                    r.u64("bytes_dn", 56),
                    r.u32("joins_up", 64),
                    r.u32("joins_dn", 68),
                    r.u32("switches_up", 72),
                    r.u32("switches_dn", 76),
                    r.u32("packets_dlvr", 80),
                    r.u64("bytes_dlvr", 84),
                    r.u32("joins_dlvr", 92),
                    r.u32("switches_dlvr", 96),
                    r.u32("new_clients", 100),
                )
            } else if size >= 92 {
                (
                    r.u32("packets_up", 40),
                    r.u32("packets_dn", 44),
                    u64::from(r.u32("bytes_up", 48)),
                    u64::from(r.u32("bytes_dn", 52)),
                    r.u32("joins_up", 56),
                    r.u32("joins_dn", 60),
                    r.u32("switches_up", 64),
                    r.u32("switches_dn", 68),
                    r.u32("packets_dlvr", 72),
                    u64::from(r.u32("bytes_dlvr", 76)),
                    r.u32("joins_dlvr", 80),
                    r.u32("switches_dlvr", 84),
                    r.u32("new_clients", 88),
                )
            } else {
                (0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
            };
            let (clients_up, clients_dn) = if r.typed() || size >= 112 {
                (r.u32("clients_up", 104), r.u32("clients_dn", 108))
            } else {
                (0, 0)
            };
            let subscribers_dlvr = if r.typed() || size >= 116 {
                r.u32("subscribers_dlvr", 112)
            } else {
                0
            };
            prof.counts_total.push(EllaChannelCountTotal {
                ts,
                provider_id,
                channels_up: r.u32("channels_up", 0),
                channels_dn: r.u32("channels_dn", 4),
                channels_pending_leave_up: leave_up,
                channels_pending_leave_dn: leave_dn,
                channels_pending_retire_up: retire_up,
                channels_pending_retire_dn: retire_dn,
                subscribers_up: sub_up,
                subscribers_dn: sub_dn,
                objects_up,
                objects_dn,
                packets_up,
                packets_dn,
                bytes_up,
                bytes_dn,
                joins_up,
                joins_dn,
                switches_up,
                switches_dn,
                leaves_up: 0,
                leaves_dn: 0,
                expiries_up: 0,
                expiries_dn: 0,
                rejects_up: 0,
                rejects_dn: 0,
                copies_up: 0,
                copies_dn: 0,
                copy_bytes_up: 0,
                copy_bytes_dn: 0,
                packets_dlvr,
                bytes_dlvr,
                joins_dlvr,
                switches_dlvr,
                new_clients,
                clients_up,
                clients_dn,
                subscribers_dlvr,
            });
            true
        }
        // Current ELLA widens the counters to u64 totals (69 B packed, 85 B
        // with copies / copy_bytes); earlier builds logged u32 deltas (41 B).
        EVT_ELLA_RELAY_TRAFFIC_STATS if r.typed() || size >= 41 => {
            let wide = if r.typed() {
                r.field_size("packets") == Some(8)
            } else {
                size >= 69
            };
            let n = |name: &str, wide_off: usize, narrow_off: usize| {
                if r.typed() || wide {
                    r.u64(name, wide_off)
                } else {
                    u64::from(r.u32(name, narrow_off))
                }
            };
            prof.traffic_samples.push(EllaTrafficSample {
                ts,
                provider_id,
                side: Some(r.u8("side", 0)),
                cumulative: wide,
                packets: n("packets", 1, 1),
                bytes: r.u64("bytes", if wide { 9 } else { 5 }),
                joins: n("joins", 17, 13),
                switches: n("switches", 25, 17),
                leaves: n("leaves", 33, 21),
                expiries: n("expiries", 41, 25),
                rejects: n("rejects", 49, 29),
                new_clients: n("new_clients", 57, 33),
                copies: if wide { r.u64("copies", 69) } else { 0 },
                copy_bytes: if wide { r.u64("copy_bytes", 77) } else { 0 },
                level: r.u32("clients", if wide { 65 } else { 37 }),
            });
            true
        }
        // u64 totals are 36 B packed; earlier u32-delta builds 24 B.
        EVT_ELLA_RELAY_DELIVERED_STATS if r.typed() || size >= 24 => {
            let wide = if r.typed() {
                r.field_size("packets") == Some(8)
            } else {
                size >= 36
            };
            let n = |name: &str, wide_off: usize, narrow_off: usize| {
                if r.typed() || wide {
                    r.u64(name, wide_off)
                } else {
                    u64::from(r.u32(name, narrow_off))
                }
            };
            prof.traffic_samples.push(EllaTrafficSample {
                ts,
                provider_id,
                side: None,
                cumulative: wide,
                packets: n("packets", 0, 0),
                bytes: r.u64("bytes", if wide { 8 } else { 4 }),
                joins: n("joins", 16, 12),
                switches: n("switches", 24, 16),
                level: r.u32("subscriptions", if wide { 32 } else { 20 }),
                ..Default::default()
            });
            true
        }
        EVT_ELLA_RELAY_CHANNEL_SAMPLE if r.typed() || size >= 24 => {
            let s = EllaChannelSample {
                ts,
                provider_id,
                session_id,
                instance_id: r.u32("instance_id", 0),
                subscribers: r.u32("subscribers", 4),
                subscribers_pending: r.u32("subscribers_pending", 8),
                subscribers_leaving: r.u32("subscribers_leaving", 12),
                objects_completed: r.u32("objects_completed", 16),
                object_bytes: r.u32("object_bytes", 20),
                packets: if r.typed() || size >= 28 {
                    r.u32("packets", 24)
                } else {
                    0
                },
                inproc_attached: if r.typed() || size >= 32 {
                    r.u32("inproc_attached", 28)
                } else {
                    0
                },
                publish_no_ring: if r.typed() || size >= 36 {
                    r.u32("publish_no_ring", 32)
                } else {
                    0
                },
                drain_skipped_pending: if r.typed() || size >= 40 {
                    r.u32("drain_skipped_pending", 36)
                } else {
                    0
                },
            };
            apply_channel_sample(prof, &s);
            prof.channel_samples.push(s);
            true
        }
        EVT_ELLA_RELAY_FRAME_SAMPLE if r.typed() || size >= 32 => {
            prof.frame_samples.push(EllaFrameSample {
                ts,
                provider_id,
                session_id,
                instance_id: r.u32("instance_id", 0),
                frames: r.u32("frames", 4),
                frames_stretched: r.u32("frames_stretched", 8),
                sum_frame_len: r.u32("sum_frame_len", 12),
                sum_planned_us: r.u32("sum_planned_us", 16),
                sum_actual_us: r.u32("sum_actual_us", 20),
                sum_fwd_us: r.u32("sum_fwd_us", 24),
                max_overshoot_us: r.u32("max_overshoot_us", 28),
                sum_packets: if r.typed() || size >= 36 {
                    r.u32("sum_packets", 32)
                } else {
                    0
                },
            });
            true
        }
        EVT_ELLA_RELAY_CHANNEL_TOTALS if r.typed() || size >= 40 => {
            prof.channel_totals.push(EllaChannelTotals {
                ts,
                provider_id,
                session_id,
                instance_id: r.u32("instance_id", 0),
                subscribers: r.u32("subscribers", 4),
                subscribers_pending: r.u32("subscribers_pending", 8),
                subscribers_leaving: r.u32("subscribers_leaving", 12),
                objects_completed: r.u64("objects_completed", 16),
                object_bytes: r.u64("object_bytes", 24),
                packets: r.u64("packets", 32),
                inproc_attached: if r.typed() || size >= 60 {
                    r.u32("inproc_attached", 40)
                } else {
                    0
                },
                publish_no_ring: if r.typed() || size >= 60 {
                    r.u64("publish_no_ring", 44)
                } else {
                    0
                },
                drain_skipped_pending: if r.typed() || size >= 60 {
                    r.u64("drain_skipped_pending", 52)
                } else {
                    0
                },
            });
            true
        }
        EVT_ELLA_RELAY_FRAME_TOTALS if r.typed() || size >= 64 => {
            prof.frame_totals.push(EllaFrameTotals {
                ts,
                provider_id,
                session_id,
                instance_id: r.u32("instance_id", 0),
                frames: r.u64("frames", 4),
                frames_stretched: r.u64("frames_stretched", 12),
                sum_frame_len: r.u64("sum_frame_len", 20),
                sum_planned_us: r.u64("sum_planned_us", 28),
                sum_actual_us: r.u64("sum_actual_us", 36),
                sum_fwd_us: r.u64("sum_fwd_us", 44),
                sum_packets: r.u64("sum_packets", 52),
                max_overshoot_us: r.u32("max_overshoot_us", 60),
            });
            true
        }
        EVT_ELLA_RELAY_RING_REGISTRY if r.typed() || size >= 28 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::RingRegistry {
                    max_rings: r.u32("max_rings", 0),
                    arena_kb: r.u32("arena_kb", 4),
                    slot_size: r.u32("slot_size", 8),
                    start_slots: r.u32("start_slots", 12),
                    max_slots: r.u32("max_slots", 16),
                    buffer_ms: r.u32("buffer_ms", 20),
                    workers: r.u32("workers", 24),
                },
            );
            true
        }
        EVT_ELLA_RELAY_RING_STATE if r.typed() || size >= 66 => {
            let zoned = r.typed() || size >= 73;
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::RingState(Box::new(RingStateData {
                    phase: r.u8("phase", 0),
                    reason: r.u8("reason", 1),
                    instance_id: r.u32("instance_id", 2),
                    channel_id: r.u32("channel_id", 6),
                    ring_id: r.u32("ring_id", 10),
                    old_ring_id: r.u32("old_ring_id", 14),
                    old_slots: r.u32("old_slots", 18),
                    new_slots: r.u32("new_slots", 22),
                    slot_size: r.u32("slot_size", 26),
                    depth: r.u32("depth", 30),
                    rate_pps: r.u32("rate_pps", 34),
                    chain: r.u32("chain", 38),
                    consumers: r.u32("consumers", 42),
                    position: r.u64("position", 46),
                    held_kb: r.u32("held_kb", 54),
                    arena_used_kb: r.u32("arena_used_kb", 58),
                    rings: r.u32("rings", 62),
                    zone: if zoned { r.u8("zone", 66) } else { 0 },
                    zone_wanted: if zoned { r.u8("zone_wanted", 67) } else { 0 },
                    fill: if zoned { r.u8("fill", 68) } else { 0 },
                    ring_index: if zoned { r.u32("ring_index", 69) } else { 0 },
                })),
            );
            true
        }
        EVT_ELLA_RELAY_RING_REPOINT if r.typed() || size >= 27 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::RingRepoint {
                    action: r.u8("action", 0),
                    instance_id: r.u32("instance_id", 1),
                    channel_id: r.u32("channel_id", 5),
                    old_ring_id: r.u32("old_ring_id", 9),
                    ring_id: r.u32("ring_id", 13),
                    old_fill: r.u8("old_fill", 17),
                    fill: r.u8("fill", 18),
                    old_ring_index: r.u32("old_ring_index", 19),
                    ring_index: r.u32("ring_index", 23),
                },
            );
            true
        }
        EVT_ELLA_RELAY_CONTROL_DROP if r.typed() || size >= 21 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::ControlDrop {
                    instance_id: r.u32("instance_id", 0),
                    msg_type: r.u8("msg_type", 4),
                    depth: r.u32("depth", 5),
                    capacity: r.u32("capacity", 9),
                    dropped: r.u64("dropped", 13),
                },
            );
            true
        }
        EVT_ELLA_RELAY_RING_STATS if r.typed() || size >= 104 => {
            let zoned = r.typed() || size >= 148;
            let z32 = |name, off| if zoned { r.u32(name, off) } else { 0 };
            let z64 = |name, off| if zoned { r.u64(name, off) } else { 0 };
            prof.ring_stats.push(EllaRingStats {
                ts,
                provider_id,
                rings: r.u32("rings", 0),
                rings_replaced: r.u32("rings_replaced", 4),
                held_kb: r.u32("held_kb", 8),
                arena_used_kb: r.u32("arena_used_kb", 12),
                creates: r.u64("creates", 16),
                create_failed: r.u64("create_failed", 24),
                grows: r.u64("grows", 32),
                grow_failed: r.u64("grow_failed", 40),
                frees: r.u64("frees", 48),
                follows: r.u64("follows", 56),
                hops: r.u64("hops", 64),
                overwritten: r.u64("overwritten", 72),
                truncated: r.u64("truncated", 80),
                publish_no_ring: r.u64("publish_no_ring", 88),
                attach_waits: r.u64("attach_waits", 96),
                wired_kb: z32("wired_kb", 104),
                wired_used_kb: z32("wired_used_kb", 108),
                lazy_used_kb: z32("lazy_used_kb", 112),
                rings_wired: z32("rings_wired", 116),
                rings_lazy: z32("rings_lazy", 120),
                reuse_early: z64("reuse_early", 124),
                repoints: z64("repoints", 132),
                quiesce_failed: z64("quiesce_failed", 140),
            });
            true
        }
        EVT_ELLA_RELAY_CONTROL_STATS if r.typed() || size >= 88 => {
            let names = [
                "drop_join",
                "drop_join_next",
                "drop_switch",
                "drop_leave",
                "drop_keepalive",
                "drop_response",
                "drop_other",
            ];
            let mut drops = [0u64; 7];
            for (i, name) in names.iter().enumerate() {
                drops[i] = r.u64(name, 32 + 8 * i);
            }
            prof.control_stats.push(EllaControlStats {
                ts,
                provider_id,
                instance_id: r.u32("instance_id", 0),
                capacity: r.u32("capacity", 4),
                depth: r.u32("depth", 8),
                depth_max: r.u32("depth_max", 12),
                enqueued: r.u64("enqueued", 16),
                dropped: r.u64("dropped", 24),
                drops,
            });
            true
        }
        EVT_ELLA_RELAY_CLIENT_RX_STATS if r.typed() || size >= 64 => {
            prof.client_rx_stats.push(EllaClientRxStats {
                ts,
                provider_id,
                instance_id: r.u32("instance_id", 0),
                slots: r.u32("slots", 4),
                delivered: r.u64("delivered", 8),
                lost: r.u64("lost", 16),
                stale_cookie: r.u64("stale_cookie", 24),
                op_errors: r.u64("op_errors", 32),
                add_errors: r.u64("add_errors", 40),
                clients: r.u32("clients", 48),
                wakeups: r.u64("wakeups", 52),
                depth_max: r.u32("depth_max", 60),
            });
            true
        }
        EVT_ELLA_RELAY_PACER_STATS if r.typed() || size >= 144 => {
            prof.pacer_stats.push(EllaPacerStats {
                ts,
                provider_id,
                packets_scheduled: r.u64("packets_scheduled", 0),
                packets_sent: r.u64("packets_sent", 8),
                packets_late: r.u64("packets_late", 16),
                lateness_us: r.u64("lateness_us", 24),
                packets_early: r.u64("packets_early", 32),
                earliness_us: r.u64("earliness_us", 40),
                wakeups: r.u64("wakeups", 48),
                late_wakeups: r.u64("late_wakeups", 56),
                wakeup_lateness_us: r.u64("wakeup_lateness_us", 64),
                late_slots: r.u64("late_slots", 72),
                slots_over_1ms: r.u64("slots_over_1ms", 80),
                slot_processing_us: r.u64("slot_processing_us", 88),
                overflows: r.u64("overflows", 96),
                catchup_races: r.u64("catchup_races", 104),
                catchup_drained: r.u64("catchup_drained", 112),
                active_queues: r.u32("active_queues", 120),
                max_lateness_us: r.u32("max_lateness_us", 124),
                max_earliness_us: r.u32("max_earliness_us", 128),
                max_wakeup_lateness_us: r.u32("max_wakeup_lateness_us", 132),
                max_slot_processing_us: r.u32("max_slot_processing_us", 136),
                max_packets_per_slot: r.u32("max_packets_per_slot", 140),
            });
            true
        }
        EVT_ELLA_RELAY_OFFLOAD_STATS if r.typed() || size >= 32 => {
            let tail = r.typed() || size >= 48;
            prof.offload_samples.push(EllaOffloadSample {
                ts,
                provider_id,
                send_seq_ok: r.u32("send_seq_ok", 0),
                send_seq_stale: r.u32("send_seq_stale", 4),
                rxring_routed: r.u32("rxring_routed", 8),
                rxring_else_gate: r.u32("rxring_else_gate", 12),
                rxring_else_unreg: r.u32("rxring_else_unreg", 16),
                rxring_else_malformed: r.u32("rxring_else_malformed", 20),
                rxring_overwrites: r.u32("rxring_overwrites", 24),
                rxring_truncated: if r.has("rxring_truncated") {
                    r.u32("rxring_truncated", 24)
                } else {
                    0
                },
                rxring_dropped_unreg: r.u32("rxring_dropped_unreg", 28),
                rxring_result: if tail { r.u32("rxring_result", 32) } else { 0 },
                rxring_port: if tail { r.u32("rxring_port", 36) } else { 0 },
                rxring_errno: if tail { r.u32("rxring_errno", 40) } else { 0 },
                rxring_region_bytes: if tail {
                    r.u32("rxring_region_bytes", 44)
                } else {
                    0
                },
                rxring_else_nocls: if r.typed() || size >= 52 {
                    r.u32("rxring_else_nocls", 48)
                } else {
                    0
                },
                catch_overrun: if r.typed() || size >= 56 {
                    r.u32("catch_overrun", 52)
                } else {
                    0
                },
                rings_wired: if r.typed() || size >= 64 {
                    r.u32("rings_wired", 56)
                } else {
                    0
                },
                rings_catch_all: if r.typed() || size >= 64 {
                    r.u32("rings_catch_all", 60)
                } else {
                    0
                },
                ring_past_final: if r.typed() || size >= 68 {
                    r.u32("ring_past_final", 64)
                } else {
                    0
                },
            });
            true
        }
        EVT_ELLA_RELAY_OBJECT_TIMING if r.typed() || size >= 36 => {
            // Untyped 40 B carries first_packet after object_id.
            let o = if r.typed() || size < 40 { 0 } else { 4 };
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::ObjectTiming(Box::new(ObjectTimingData {
                    instance_id: r.u32("instance_id", 0),
                    object_id: r.u32("object_id", 4),
                    first_packet: if r.typed() || o != 0 {
                        r.u32("first_packet", 8)
                    } else {
                        0
                    },
                    packets_sent: r.u32("packets_sent", 8 + o),
                    packets_total: r.u32("packets_total", 12 + o),
                    packets_unsent: r.u32("packets_unsent", 16 + o),
                    start_lateness_us: r.i32("start_lateness_us", 20 + o),
                    signature_duration_us: r.u32("signature_duration_us", 24 + o),
                    encode_duration_us: r.u32("encode_duration_us", 28 + o),
                    enqueue_duration_us: r.u32("enqueue_duration_us", 32 + o),
                })),
            );
            true
        }
        EVT_ELLA_RELAY_HISTORY_PREFETCH if r.typed() || size >= 33 => {
            let name_len = r.u8("stream_name_len", 32) as usize;
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::HistoryPrefetch(Box::new(HistoryPrefetchData {
                    phase: r.u8("phase", 0),
                    instance_id: r.u32("instance_id", 1),
                    stream_id: r.u32("stream_id", 5),
                    encode_group_id: r.u32("encode_group_id", 9),
                    history_count: r.u8("history_count", 13),
                    live_edge: r.u32("live_edge", 14),
                    segment_lo: r.u32("segment_lo", 18),
                    segment_hi: r.u32("segment_hi", 22),
                    latency_us: r.u32("latency_us", 26),
                    http_code: r.u16("http_code", 30),
                    stream_name: r.text("stream_name", 33, name_len),
                })),
            );
            true
        }
        EVT_ELLA_RELAY_HISTORY_SEND if r.typed() || size >= 42 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::HistorySend(Box::new(HistorySendData {
                    instance_id: r.u32("instance_id", 0),
                    stream_id: r.u32("stream_id", 4),
                    encode_group_id: r.u32("encode_group_id", 8),
                    object_id: r.u32("object_id", 12),
                    history_count: r.u8("history_count", 16),
                    late_prefetch: r.u8("late_prefetch", 17) != 0,
                    sent_mask: r.u32("sent_mask", 18),
                    miss_mask: r.u32("miss_mask", 22),
                    oldest_object_id: r.u32("oldest_object_id", 26),
                    oldest_segment: r.u32("oldest_segment", 30),
                    newest_object_id: r.u32("newest_object_id", 34),
                    newest_segment: r.u32("newest_segment", 38),
                })),
            );
            true
        }
        EVT_ELLA_RELAY_SEGMENT_FETCH if r.typed() || size >= 43 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::SegmentFetch(Box::new(SegmentFetchData {
                    action: r.u8("action", 0),
                    instance_id: r.u32("instance_id", 1),
                    stream_id: r.u32("stream_id", 5),
                    segment: r.u32("segment", 9),
                    http_code: r.u16("http_code", 13),
                    curl_error: r.u16("curl_error", 15),
                    fetch_errors: r.u16("fetch_errors", 17),
                    request_ast_us: r.i32("request_ast_us", 19),
                    start_lag_us: r.i32("start_lag_us", 23),
                    ttfb_us: r.u32("ttfb_us", 27),
                    total_us: r.u32("total_us", 31),
                    bytes: r.u32("bytes", 35),
                    margin_us: r.i32("margin_us", 39),
                })),
            );
            true
        }
        EVT_ELLA_RELAY_FRAME_SENT if r.typed() || size >= 38 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::FrameSent {
                    instance_id: r.u32("instance_id", 0),
                    object_id: r.u32("object_id", 4),
                    frame_index: r.u32("frame_index", 8),
                    first_packet: r.u32("first_packet", 12),
                    packets: r.u32("packets", 16),
                    is_probe: r.u8("is_probe", 20) != 0,
                    toggle: r.u8("toggle", 21) != 0,
                    frame_len: r.u32("frame_len", 22),
                    planned_send_us: r.u32("planned_send_us", 26),
                    actual_send_us: r.u32("actual_send_us", 30),
                    start_lateness_us: r.i32("start_lateness_us", 34),
                },
            );
            true
        }
        EVT_ELLA_RELAY_FRAME_RELAY if r.typed() || size >= 34 => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::FrameRelay {
                    instance_id: r.u32("instance_id", 0),
                    first_packet: r.u32("first_packet", 4),
                    packets: r.u32("packets", 8),
                    toggle: r.u8("toggle", 12) != 0,
                    boundary_index: r.u8("boundary_index", 13),
                    frame_len: r.u32("frame_len", 14),
                    wire_send_us: r.u32("wire_send_us", 18),
                    recv_us: r.u32("recv_us", 22),
                    fwd_us: r.u32("fwd_us", 26),
                    residency_us: r.u32("residency_us", 30),
                },
            );
            true
        }
        _ => false,
    }
}

/// Decode and ingest one `ella` (ELLA origin) event into `prof`. Its event
/// ids and layouts match the `fanout_node` events it took over, so each one
/// is decoded by [`ingest_ella_relay`] as if the joined `fanout_node`
/// channel session (or, for session 0, the origin's `fanout_node`
/// provider) had logged it, and old and new captures read the same.
#[allow(clippy::too_many_arguments)]
pub fn ingest_ella_origin(
    prof: &mut EllaProfile,
    ts: u64,
    cpu: u16,
    tid: i32,
    provider_id: u16,
    session_id: u64,
    event_id: u32,
    data: &[u8],
    off: usize,
    size: usize,
    schema: Option<&ProviderSchema>,
) -> bool {
    prof.ella_providers.insert(provider_id);
    let r = PayloadReader::new(schema, event_id, data, off, size);
    match event_id {
        EVT_ELLA_SESSION_CREATE if r.typed() || size >= 73 => {
            let link = EllaOriginSession {
                channel_name: r.cstr("channel_name", 0, 64),
                version: r.u8("version", 64),
                instance_id: r.u32("instance_id", 65),
                channel_id: r.u32("channel_id", 69),
                target: None,
            };
            prof.origin_sessions.insert((provider_id, session_id), link);
            true
        }
        EVT_ELLA_SESSION_DESTROY => true,
        EVT_ELLA_PROCESS_INFO => {
            push_event(
                prof,
                ts,
                cpu,
                tid,
                provider_id,
                session_id,
                event_id,
                EllaPayload::ProcessInfo {
                    version: r.cstr("version", 0, 64),
                },
            );
            true
        }
        _ if ella_origin_is_moved(event_id) => {
            let (target_provider, target_session) = origin_target(prof, provider_id, session_id);
            let ok = ingest_ella_relay(
                prof,
                ts,
                cpu,
                tid,
                target_provider,
                target_session,
                event_id,
                data,
                off,
                size,
                schema,
            );
            if target_provider == provider_id && session_id != ELLA_RELAY_GLOBAL_SESSION {
                name_unjoined_channel(prof, provider_id, session_id);
            }
            ok
        }
        _ => false,
    }
}

/// Where an `ella` event on `(provider_id, session_id)` belongs: the
/// `fanout_node` session whose CHANNEL_ID_ASSIGNED matches its
/// SESSION_CREATE, preferring an origin provider and the same channel
/// name. Unjoined sessions stay on the `ella` provider.
fn origin_target(prof: &mut EllaProfile, provider_id: u16, session_id: u64) -> (u16, u64) {
    if session_id == ELLA_RELAY_GLOBAL_SESSION {
        let joined = prof.origin_providers.get(&provider_id).copied();
        let provider = joined.or_else(|| {
            let mut origins = prof
                .roles
                .iter()
                .filter(|&(_, &role)| role == ELLA_ROLE_ORIGIN)
                .map(|(&p, _)| p);
            let first = origins.next();
            if origins.next().is_none() {
                first
            } else {
                None
            }
        });
        return (provider.unwrap_or(provider_id), session_id);
    }
    let Some(link) = prof.origin_sessions.get(&(provider_id, session_id)) else {
        return (provider_id, session_id);
    };
    if let Some(target) = link.target {
        return target;
    }
    let Some(candidates) = prof
        .channel_id_sessions
        .get(&(link.instance_id, link.channel_id))
    else {
        return (provider_id, session_id);
    };
    let score = |&(p, s): &(u16, u64)| {
        let origin = prof.roles.get(&p) == Some(&ELLA_ROLE_ORIGIN);
        let named = prof
            .channels
            .get(&(p, s))
            .is_some_and(|c| c.channel_name == link.channel_name);
        (origin, named)
    };
    let Some(target) = candidates.iter().copied().max_by_key(score) else {
        return (provider_id, session_id);
    };
    if let Some(link) = prof.origin_sessions.get_mut(&(provider_id, session_id)) {
        link.target = Some(target);
    }
    prof.origin_providers.insert(provider_id, target.0);
    target
}

fn name_unjoined_channel(prof: &mut EllaProfile, provider_id: u16, session_id: u64) {
    let Some(link) = prof.origin_sessions.get(&(provider_id, session_id)) else {
        return;
    };
    if let Some(c) = prof.channels.get_mut(&(provider_id, session_id)) {
        if c.channel_name.is_empty() {
            c.channel_name = link.channel_name.clone();
            c.version = link.version;
        }
    }
}

/// Post-load pass over a time-sorted profile: joins and derived samples
/// that need every event in order.
pub fn finish_ella_profile(prof: &mut EllaProfile) {
    resolve_subscriber_clients(prof);
    fold_traffic_samples(prof);
    difference_channel_totals(prof);
    apply_channel_sample_peaks(prof);
}

/// `(provider, session, instance)`.
type ChannelKey = (u16, u64, u32);
/// `(ts, key, seed)`: seed the key from zero, or forget its baseline.
type TotalsMark = (u64, ChannelKey, bool);

fn apply_marks<const N: usize>(
    marks: &[TotalsMark],
    next: &mut usize,
    ts: u64,
    diff: &mut CounterDiff<ChannelKey, N>,
) {
    while let Some(&(t, key, seed)) = marks.get(*next) {
        if t > ts {
            break;
        }
        if seed {
            diff.seed(key);
        } else {
            diff.forget(&key);
        }
        *next += 1;
    }
}

/// Turn CHANNEL_TOTALS / FRAME_TOTALS into the per-interval
/// CHANNEL_SAMPLE / FRAME_SAMPLE the plots read, differencing per
/// (provider, session, instance). An instance's CREATED starts it from
/// zero and its CHANNEL_DESTROYED drops the baseline. A CHANNEL_TOTALS
/// baseline still carries its levels; a FRAME_TOTALS baseline is dropped.
fn difference_channel_totals(prof: &mut EllaProfile) {
    if prof.channel_totals.is_empty() && prof.frame_totals.is_empty() {
        return;
    }
    let mut marks: Vec<TotalsMark> = Vec::new();
    for e in &prof.events {
        let key = |inst: u32| (e.provider_id, e.session_id, inst);
        match e.payload {
            // A state rundown replays live channels as CREATED with
            // reason UNSPECIFIED; their totals began before this file.
            EllaPayload::ChannelState {
                state: ELLA_LIFECYCLE_CREATED,
                reason,
                instance_id,
                ..
            } if reason != ELLA_LIFECYCLE_REASON_UNSPECIFIED => {
                marks.push((e.ts, key(instance_id), true))
            }
            EllaPayload::ChannelDestroyed { instance_id, .. } => {
                marks.push((e.ts, key(instance_id), false));
            }
            _ => {}
        }
    }
    marks.sort_by_key(|m| m.0);
    prof.channel_totals.sort_by_key(|s| s.ts);
    prof.frame_totals.sort_by_key(|s| s.ts);

    let mut diff: CounterDiff<ChannelKey, 5> = CounterDiff::default();
    let mut m = 0;
    let mut samples = Vec::with_capacity(prof.channel_totals.len());
    for s in &prof.channel_totals {
        apply_marks(&marks, &mut m, s.ts, &mut diff);
        let key = (s.provider_id, s.session_id, s.instance_id);
        let d = diff
            .next(
                key,
                [
                    s.objects_completed,
                    s.object_bytes,
                    s.packets,
                    s.publish_no_ring,
                    s.drain_skipped_pending,
                ],
            )
            .unwrap_or_default();
        samples.push(EllaChannelSample {
            ts: s.ts,
            provider_id: s.provider_id,
            session_id: s.session_id,
            instance_id: s.instance_id,
            subscribers: s.subscribers,
            subscribers_pending: s.subscribers_pending,
            subscribers_leaving: s.subscribers_leaving,
            objects_completed: sat_u32(d[0]),
            object_bytes: sat_u32(d[1]),
            packets: sat_u32(d[2]),
            inproc_attached: s.inproc_attached,
            publish_no_ring: sat_u32(d[3]),
            drain_skipped_pending: sat_u32(d[4]),
        });
    }
    for s in &samples {
        apply_channel_sample(prof, s);
    }
    prof.channel_samples.extend(samples);
    prof.channel_samples.sort_by_key(|s| s.ts);

    let mut diff: CounterDiff<ChannelKey, 7> = CounterDiff::default();
    let mut m = 0;
    for s in &prof.frame_totals {
        apply_marks(&marks, &mut m, s.ts, &mut diff);
        let key = (s.provider_id, s.session_id, s.instance_id);
        let Some(d) = diff.next(
            key,
            [
                s.frames,
                s.frames_stretched,
                s.sum_frame_len,
                s.sum_planned_us,
                s.sum_actual_us,
                s.sum_fwd_us,
                s.sum_packets,
            ],
        ) else {
            continue;
        };
        prof.frame_samples.push(EllaFrameSample {
            ts: s.ts,
            provider_id: s.provider_id,
            session_id: s.session_id,
            instance_id: s.instance_id,
            frames: sat_u32(d[0]),
            frames_stretched: sat_u32(d[1]),
            sum_frame_len: sat_u32(d[2]),
            sum_planned_us: sat_u32(d[3]),
            sum_actual_us: sat_u32(d[4]),
            sum_fwd_us: sat_u32(d[5]),
            max_overshoot_us: s.max_overshoot_us,
            sum_packets: sat_u32(d[6]),
        });
    }
    prof.frame_samples.sort_by_key(|s| s.ts);
}

/// Per-key differences of cumulative counters. A key's first sample is
/// its baseline; a counter going down means the producer restarted, so
/// that sample's totals are the difference.
#[derive(Debug)]
pub struct CounterDiff<K, const N: usize> {
    last: FxHashMap<K, [u64; N]>,
}

impl<K, const N: usize> Default for CounterDiff<K, N> {
    fn default() -> Self {
        Self {
            last: FxHashMap::default(),
        }
    }
}

impl<K: std::hash::Hash + Eq, const N: usize> CounterDiff<K, N> {
    /// Start `key` from zero, for counters known to begin in the capture.
    pub fn seed(&mut self, key: K) {
        self.last.insert(key, [0; N]);
    }

    pub fn forget(&mut self, key: &K) {
        self.last.remove(key);
    }

    pub fn next(&mut self, key: K, totals: [u64; N]) -> Option<[u64; N]> {
        let prev = self.last.insert(key, totals)?;
        if totals.iter().zip(&prev).any(|(t, p)| t < p) {
            return Some(totals);
        }
        Some(std::array::from_fn(|i| totals[i] - prev[i]))
    }
}

fn sat_u32(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Fold each TRAFFIC_STATS / DELIVERED_STATS into the latest
/// CHANNEL_STATS row of its provider at or before it. Cumulative
/// counters are differenced per (provider, side); levels apply as is.
fn fold_traffic_samples(prof: &mut EllaProfile) {
    if prof.traffic_samples.is_empty() {
        return;
    }
    prof.traffic_samples.sort_by_key(|s| s.ts);
    let mut rows: FxHashMap<u16, Vec<usize>> = FxHashMap::default();
    for (i, t) in prof.counts_total.iter().enumerate() {
        rows.entry(t.provider_id).or_default().push(i);
    }
    let mut diff: CounterDiff<(u16, Option<u8>), 10> = CounterDiff::default();
    for s in &prof.traffic_samples {
        let raw = [
            s.packets,
            s.bytes,
            s.joins,
            s.switches,
            s.leaves,
            s.expiries,
            s.rejects,
            s.new_clients,
            s.copies,
            s.copy_bytes,
        ];
        let d = if s.cumulative {
            diff.next((s.provider_id, s.side), raw)
        } else {
            Some(raw)
        };
        let Some(idx) = rows.get(&s.provider_id).and_then(|v| {
            let n = v.partition_point(|&i| prof.counts_total[i].ts <= s.ts);
            n.checked_sub(1).map(|k| v[k])
        }) else {
            continue;
        };
        let t = &mut prof.counts_total[idx];
        match s.side {
            Some(ELLA_SIDE_UPSTREAM) => t.clients_up = s.level,
            Some(_) => t.clients_dn = s.level,
            None => t.subscribers_dlvr = s.level,
        }
        let Some(
            [packets, bytes, joins, switches, leaves, expiries, rejects, new_clients, copies, copy_bytes],
        ) = d
        else {
            continue;
        };
        let add = |f: &mut u32, v: u64| *f = f.saturating_add(sat_u32(v));
        match s.side {
            Some(side) => {
                let up = side == ELLA_SIDE_UPSTREAM;
                let (p, b, j, sw, l, e, rj, c, cb) = if up {
                    (
                        &mut t.packets_up,
                        &mut t.bytes_up,
                        &mut t.joins_up,
                        &mut t.switches_up,
                        &mut t.leaves_up,
                        &mut t.expiries_up,
                        &mut t.rejects_up,
                        &mut t.copies_up,
                        &mut t.copy_bytes_up,
                    )
                } else {
                    (
                        &mut t.packets_dn,
                        &mut t.bytes_dn,
                        &mut t.joins_dn,
                        &mut t.switches_dn,
                        &mut t.leaves_dn,
                        &mut t.expiries_dn,
                        &mut t.rejects_dn,
                        &mut t.copies_dn,
                        &mut t.copy_bytes_dn,
                    )
                };
                add(p, packets);
                *b = b.saturating_add(bytes);
                add(j, joins);
                add(sw, switches);
                add(l, leaves);
                add(e, expiries);
                add(rj, rejects);
                add(c, copies);
                *cb = cb.saturating_add(copy_bytes);
                add(&mut t.new_clients, new_clients);
            }
            None => {
                add(&mut t.packets_dlvr, packets);
                t.bytes_dlvr = t.bytes_dlvr.saturating_add(bytes);
                add(&mut t.joins_dlvr, joins);
                add(&mut t.switches_dlvr, switches);
            }
        }
    }
}

/// Fill each `SubscriberJoin`'s address, port and PBCID from the
/// `SubscriberClient` with the same `(provider, instance_id, client_id)`:
/// the latest one at or before the join, else the last one in the log.
fn resolve_subscriber_clients(prof: &mut EllaProfile) {
    type Client = (String, u16, String);
    let mut clients: FxHashMap<(u16, u32, u32), Client> = FxHashMap::default();
    let mut unresolved = Vec::new();
    for (i, e) in prof.events.iter_mut().enumerate() {
        match &mut e.payload {
            EllaPayload::SubscriberClient(payload_data) => {
                let SubscriberClientData {
                    instance_id,
                    client_id,
                    subscriber_address,
                    subscriber_port,
                    pbcid,
                } = &**payload_data;
                clients.insert(
                    (e.provider_id, *instance_id, *client_id),
                    (subscriber_address.clone(), *subscriber_port, pbcid.clone()),
                );
            }
            EllaPayload::SubscriberJoin(payload_data) => {
                let SubscriberJoinData {
                    instance_id,
                    client_id,
                    subscriber_address,
                    subscriber_port,
                    pbcid,
                    ..
                } = &mut **payload_data;
                match clients.get(&(e.provider_id, *instance_id, *client_id)) {
                    Some((a, p, id)) => {
                        *subscriber_address = a.clone();
                        *subscriber_port = *p;
                        *pbcid = id.clone();
                    }
                    None => unresolved.push(i),
                }
            }
            _ => {}
        }
    }
    for i in unresolved {
        let e = &mut prof.events[i];
        if let EllaPayload::SubscriberJoin(join) = &mut e.payload {
            let SubscriberJoinData {
                instance_id,
                client_id,
                subscriber_address,
                subscriber_port,
                pbcid,
                ..
            } = &mut **join;
            if let Some((a, p, id)) = clients.get(&(e.provider_id, *instance_id, *client_id)) {
                *subscriber_address = a.clone();
                *subscriber_port = *p;
                *pbcid = id.clone();
            }
        }
    }
}

/// After samples are time-sorted, peak occupancy is the max sum of
/// live `subscribers` across an envelope session's instances.
pub fn apply_channel_sample_peaks(prof: &mut EllaProfile) {
    if prof.channel_samples.is_empty() {
        return;
    }
    let mut last: FxHashMap<(u16, u64, u32), u32> = FxHashMap::default();
    let mut sess_sum: FxHashMap<(u16, u64), u32> = FxHashMap::default();
    let mut peak: FxHashMap<(u16, u64), u32> = FxHashMap::default();
    for s in &prof.channel_samples {
        if s.session_id == ELLA_RELAY_GLOBAL_SESSION {
            continue;
        }
        let key = (s.provider_id, s.session_id, s.instance_id);
        let old = last.insert(key, s.subscribers).unwrap_or(0);
        let sum = sess_sum.entry((s.provider_id, s.session_id)).or_insert(0);
        *sum = sum.saturating_sub(old).saturating_add(s.subscribers);
        let p = peak.entry((s.provider_id, s.session_id)).or_insert(0);
        if *sum > *p {
            *p = *sum;
        }
    }
    for ((pid, sid), n) in peak {
        if let Some(ch) = prof.channels.get_mut(&(pid, sid)) {
            ch.peak_subscribers = n;
            ch.last_subscribers = sess_sum.get(&(pid, sid)).copied().unwrap_or(0);
        }
    }
}

/// A `CHANNEL_SAMPLE` is the producer's own occupancy reading for one
/// instance; trust it over the SUBSCRIBED-minus-UNSUBSCRIBED delta.
/// Identity still comes from SESSION_CREATE / lifecycle: a sample on a
/// session the capture never opened is leftover ring data, not a title.
fn apply_channel_sample(prof: &mut EllaProfile, s: &EllaChannelSample) {
    if s.session_id == ELLA_RELAY_GLOBAL_SESSION {
        return;
    }
    let Some(entry) = prof.channels.get_mut(&(s.provider_id, s.session_id)) else {
        return;
    };
    entry.event_count += 1;
    if s.ts < entry.first_ts {
        entry.first_ts = s.ts;
    }
    if s.ts > entry.last_ts {
        entry.last_ts = s.ts;
    }
    entry.occ_by_inst.insert(s.instance_id, s.subscribers);
    let total: u32 = entry.occ_by_inst.values().copied().sum();
    if total > entry.peak_subscribers {
        entry.peak_subscribers = total;
    }
}

/// Canonical `subscriber_state` value for the raw one on the wire.
/// Newer ELLA inserts `UNSUBSCRIBING` at 2 and moves the terminal
/// `UNSUBSCRIBED` to 3, so the blob's enum table decides which a value
/// is; a capture that carries no table for the field predates the
/// insert, where 2 was terminal.
fn subscriber_state(r: &PayloadReader, raw: u8) -> u8 {
    match r.enum_name("state", raw as u32) {
        Some("SUBSCRIBING") => ELLA_SUBSCRIBER_SUBSCRIBING,
        Some("SUBSCRIBED") => ELLA_SUBSCRIBER_SUBSCRIBED,
        Some("UNSUBSCRIBING") => ELLA_SUBSCRIBER_UNSUBSCRIBING,
        Some("UNSUBSCRIBED") => ELLA_SUBSCRIBER_UNSUBSCRIBED,
        Some(_) => raw,
        None if raw == 2 => ELLA_SUBSCRIBER_UNSUBSCRIBED,
        None => raw,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_event(
    prof: &mut EllaProfile,
    ts: u64,
    cpu: u16,
    tid: i32,
    provider_id: u16,
    session_id: u64,
    event_id: u32,
    payload: EllaPayload,
) {
    apply_to_channel(prof, provider_id, session_id, ts, &payload);
    prof.events.push(EllaEvent {
        ts,
        cpu,
        tid,
        provider_id,
        session_id,
        event_id,
        payload,
    });
}

fn apply_to_channel(
    prof: &mut EllaProfile,
    provider_id: u16,
    session_id: u64,
    ts: u64,
    payload: &EllaPayload,
) {
    if session_id == ELLA_RELAY_GLOBAL_SESSION {
        return;
    }
    let entry = prof
        .channels
        .entry((provider_id, session_id))
        .or_insert_with(|| EllaChannelInfo {
            provider_id,
            session_id,
            channel_name: String::new(),
            version: 0,
            first_ts: ts,
            last_ts: ts,
            event_count: 0,
            channel_ids: FxHashMap::default(),
            last_subscribers: 0,
            peak_subscribers: 0,
            occ_by_inst: FxHashMap::default(),
            last_state: None,
            destroy_reason: None,
        });
    entry.event_count += 1;
    if ts < entry.first_ts {
        entry.first_ts = ts;
    }
    if ts > entry.last_ts {
        entry.last_ts = ts;
    }
    match payload {
        EllaPayload::SessionCreate {
            channel_name,
            version,
            ..
        } => {
            if entry.channel_name.is_empty() && !channel_name.is_empty() {
                entry.channel_name = channel_name.clone();
            }
            entry.version = *version;
        }
        EllaPayload::ChannelState {
            state, subscribers, ..
        } => {
            entry.last_state = Some(*state);
            entry.last_subscribers = *subscribers;
        }
        EllaPayload::ChannelDestroyed {
            reason,
            instance_id,
            subscribers,
            ..
        } => {
            entry.destroy_reason = Some(*reason);
            entry.last_subscribers = *subscribers;
            entry.occ_by_inst.insert(*instance_id, 0);
            prof.live_subs
                .retain(|k| !(k.0 == provider_id && k.1 == session_id && k.2 == *instance_id));
        }
        EllaPayload::ChannelIdAssigned {
            instance_id,
            channel_id,
        } => {
            entry.channel_ids.insert(*instance_id, *channel_id);
        }
        EllaPayload::ChannelSubscriber {
            state,
            instance_id,
            subscribers,
            ..
        } => {
            entry.last_subscribers = *subscribers;
            let n = entry.occ_by_inst.entry(*instance_id).or_insert(0);
            match *state {
                ELLA_SUBSCRIBER_SUBSCRIBED => *n = n.saturating_add(1),
                ELLA_SUBSCRIBER_UNSUBSCRIBED => *n = n.saturating_sub(1),
                _ => {}
            }
            let total: u32 = entry.occ_by_inst.values().copied().sum();
            if total > entry.peak_subscribers {
                entry.peak_subscribers = total;
            }
        }
        // A replay for a key already live is a no-op; one for an unseen
        // key predates the capture and counts from here.
        EllaPayload::SubscriberJoin(payload_data) => {
            let SubscriberJoinData {
                instance_id,
                sub_id,
                ..
            } = &**payload_data;
            let key = (provider_id, session_id, *instance_id, *sub_id);
            if !prof.live_subs.insert(key) {
                return;
            }
            let n = entry.occ_by_inst.entry(*instance_id).or_insert(0);
            *n = n.saturating_add(1);
            let total: u32 = entry.occ_by_inst.values().copied().sum();
            entry.last_subscribers = total;
            if total > entry.peak_subscribers {
                entry.peak_subscribers = total;
            }
        }
        EllaPayload::SubscriberLeave {
            instance_id,
            sub_id,
            ..
        } => {
            prof.live_subs
                .remove(&(provider_id, session_id, *instance_id, *sub_id));
            let n = entry.occ_by_inst.entry(*instance_id).or_insert(0);
            *n = n.saturating_sub(1);
            entry.last_subscribers = entry.occ_by_inst.values().copied().sum();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad_align(buf: &mut Vec<u8>, align: usize) {
        while !buf.len().is_multiple_of(align) {
            buf.push(0);
        }
    }

    fn put_u32(buf: &mut Vec<u8>, v: u32) {
        pad_align(buf, 4);
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fn put_u16(buf: &mut Vec<u8>, v: u16) {
        pad_align(buf, 2);
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fn put_u8(buf: &mut Vec<u8>, v: u8) {
        buf.push(v);
    }

    fn put_cstr(buf: &mut Vec<u8>, s: &str, width: usize) {
        let mut v = vec![0u8; width];
        let n = s.len().min(width);
        v[..n].copy_from_slice(&s.as_bytes()[..n]);
        buf.extend_from_slice(&v);
    }

    fn ingest(prof: &mut EllaProfile, session_id: u64, event_id: u32, payload: &[u8]) -> bool {
        ingest_ella_relay(
            prof,
            1,
            0,
            0,
            6,
            session_id,
            event_id,
            payload,
            0,
            payload.len(),
            None,
        )
    }

    #[test]
    fn node_info_version() {
        let mut b = Vec::new();
        put_u8(&mut b, ELLA_ROLE_RELAY);
        put_cstr(&mut b, "build_1", 64);
        assert_eq!(b.len(), 65);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_NODE_INFO, &b));
        assert_eq!(prof.roles.get(&6), Some(&ELLA_ROLE_RELAY));
        match &prof.events[0].payload {
            EllaPayload::NodeInfo { role, version } => {
                assert_eq!(*role, ELLA_ROLE_RELAY);
                assert_eq!(version, "build_1");
            }
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn node_info_legacy_role_only() {
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            0,
            EVT_ELLA_RELAY_NODE_INFO,
            &[ELLA_ROLE_ORIGIN]
        ));
        match &prof.events[0].payload {
            EllaPayload::NodeInfo { role, version } => {
                assert_eq!(*role, ELLA_ROLE_ORIGIN);
                assert!(version.is_empty());
            }
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn origin_process_info() {
        let mut b = Vec::new();
        put_cstr(&mut b, "build_2", 64);
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_origin(
            &mut prof,
            1,
            0,
            0,
            7,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_PROCESS_INFO,
            &b,
            0,
            b.len(),
            None,
        ));
        assert!(prof.instances.is_empty());
        let e = &prof.events[0];
        assert_eq!(e.provider_id, 7);
        assert_eq!(ella_event_name(e), "PROCESS_INFO");
        match &e.payload {
            EllaPayload::ProcessInfo { version } => assert_eq!(version, "build_2"),
            p => panic!("{p:?}"),
        }
    }

    #[test]
    fn session_create_offsets() {
        let mut b = Vec::new();
        put_cstr(&mut b, "live/1", 64);
        put_u8(&mut b, 2);
        put_u32(&mut b, 1);
        assert_eq!(b.len(), 72);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_SESSION_CREATE, &b));
        match &prof.events[0].payload {
            EllaPayload::SessionCreate {
                channel_name,
                version,
                instance_id,
            } => {
                assert_eq!(channel_name, "live/1");
                assert_eq!(*version, 2);
                assert_eq!(*instance_id, 1);
            }
            other => panic!("unexpected {other:?}"),
        }
        let ch = &prof.channels[&(6, 7)];
        assert_eq!(ch.channel_name, "live/1");
        assert_eq!(ch.version, 2);
    }

    fn session_create(name: &str) -> Vec<u8> {
        let mut b = Vec::new();
        put_cstr(&mut b, name, 64);
        put_u8(&mut b, 2);
        put_u32(&mut b, 1);
        b
    }

    /// A restarted node numbers its sessions from 1 again, so a wire id
    /// can name a second channel without a SESSION_DESTROY in between.
    #[test]
    fn reused_session_id_starts_a_new_channel() {
        let mut prof = EllaProfile::default();
        ingest_at(
            &mut prof,
            10,
            4,
            EVT_ELLA_RELAY_SESSION_CREATE,
            &session_create("live/a"),
        );
        ingest_at(
            &mut prof,
            20,
            4,
            EVT_ELLA_RELAY_SESSION_CREATE,
            &session_create("live/b"),
        );
        ingest_at(&mut prof, 30, 4, EVT_ELLA_RELAY_SESSION_DESTROY, &[]);
        let reused = ella_session_key(4, 1);
        assert_eq!(prof.channels[&(6, 4)].channel_name, "live/a");
        assert_eq!(prof.channels[&(6, 4)].last_ts, 10);
        assert_eq!(prof.channels[&(6, reused)].channel_name, "live/b");
        assert_eq!(prof.channels[&(6, reused)].last_ts, 30);
        assert_eq!(prof.events[2].session_id, reused);
        assert_eq!(ella_wire_session(reused), 4);

        // A repeated create for the same channel stays on it.
        ingest_at(
            &mut prof,
            40,
            4,
            EVT_ELLA_RELAY_SESSION_CREATE,
            &session_create("live/b"),
        );
        assert_eq!(prof.channels.len(), 2);
    }

    #[test]
    fn channel_subscriber_offsets() {
        let mut b = vec![1, 0];
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        b.extend_from_slice(&5000u16.to_le_bytes());
        b.push(4);
        assert_eq!(b.len(), 13);
        b.extend_from_slice(&[10, 0, 0, 1]);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_SUBSCRIBER, &b));
        match &prof.events[0].payload {
            EllaPayload::ChannelSubscriber {
                state,
                instance_id,
                subscriber_address,
                subscriber_port,
                subscribers,
                ..
            } => {
                assert_eq!(*state, 1);
                assert_eq!(*instance_id, 2);
                assert_eq!(subscriber_address, "10.0.0.1");
                assert_eq!(*subscriber_port, 5000);
                assert_eq!(*subscribers, 4);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(prof.channels[&(6, 7)].last_subscribers, 4);
    }

    #[test]
    fn object_state_offsets() {
        let mut b = Vec::new();
        put_u8(&mut b, 1);
        put_u32(&mut b, 2);
        put_u8(&mut b, 3);
        put_u32(&mut b, 10);
        put_u32(&mut b, 8);
        put_u32(&mut b, 1000);
        assert_eq!(b.len(), 24);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_OBJECT_STATE, &b));
        match &prof.events[0].payload {
            EllaPayload::ObjectState {
                state,
                instance_id,
                boundary_index,
                first_packet,
                packets,
                bytes,
            } => {
                assert_eq!(*state, 1);
                assert_eq!(*instance_id, 2);
                assert_eq!(*boundary_index, 3);
                assert_eq!(*first_packet, 10);
                assert_eq!(*packets, 8);
                assert_eq!(*bytes, 1000);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(prof.channels[&(6, 7)].event_count, 1);
    }

    #[test]
    fn packed_channel_error_requested() {
        let mut prof = EllaProfile::default();
        let mut error = vec![9];
        error.extend_from_slice(&3u32.to_le_bytes());
        error.extend_from_slice(&5u32.to_le_bytes());
        error.extend_from_slice(&8u32.to_le_bytes());
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_ERROR, &error));
        assert!(matches!(
            prof.events[0].payload,
            EllaPayload::ChannelError {
                code: 9,
                instance_id: 3,
                detail: 5,
                requested: 8,
            }
        ));
    }

    #[test]
    fn packed_ring_and_control_offsets() {
        let mut prof = EllaProfile::default();
        let mut b: Vec<u8> = (1..=7u32).flat_map(|v| v.to_le_bytes()).collect();
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_REGISTRY, &b));
        assert!(matches!(
            prof.events[0].payload,
            EllaPayload::RingRegistry {
                max_rings: 1,
                buffer_ms: 6,
                workers: 7,
                ..
            }
        ));

        b = vec![2, 3];
        for v in 1..=11u32 {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&1000u64.to_le_bytes());
        for v in [64u32, 128, 5] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(b.len(), 66);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_STATE, &b));
        b.extend_from_slice(&[1, 0, 2]);
        b.extend_from_slice(&9u32.to_le_bytes());
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_STATE, &b));
        for (i, zoned) in [(1, false), (2, true)] {
            match &prof.events[i].payload {
                EllaPayload::RingState(payload_data) => {
                    let RingStateData {
                        phase,
                        reason,
                        instance_id,
                        channel_id,
                        ring_id,
                        old_ring_id,
                        new_slots,
                        consumers,
                        position,
                        rings,
                        zone,
                        fill,
                        ring_index,
                        ..
                    } = &**payload_data;
                    assert_eq!((*phase, *reason), (2, 3));
                    assert_eq!((*instance_id, *channel_id, *ring_id), (1, 2, 3));
                    assert_eq!((*old_ring_id, *new_slots, *consumers), (4, 6, 11));
                    assert_eq!((*position, *rings), (1000, 5));
                    let z = if zoned { (1, 2, 9) } else { (0, 0, 0) };
                    assert_eq!((*zone, *fill, *ring_index), z);
                }
                other => panic!("unexpected {other:?}"),
            }
        }

        b = vec![2];
        for v in [1u32, 7, 3, 4] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&[1, 2]);
        for v in [10u32, 11] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_REPOINT, &b));
        assert!(matches!(
            prof.events[3].payload,
            EllaPayload::RingRepoint {
                action: 2,
                channel_id: 7,
                old_ring_id: 3,
                ring_id: 4,
                old_fill: 1,
                fill: 2,
                old_ring_index: 10,
                ring_index: 11,
                ..
            }
        ));

        b = 5u32.to_le_bytes().to_vec();
        b.push(0x12);
        for v in [64u32, 64] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&40u64.to_le_bytes());
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_CONTROL_DROP, &b));
        assert!(matches!(
            prof.events[4].payload,
            EllaPayload::ControlDrop {
                instance_id: 5,
                msg_type: 0x12,
                depth: 64,
                capacity: 64,
                dropped: 40,
            }
        ));

        b = (1..=4u32).flat_map(|v| v.to_le_bytes()).collect();
        b.extend((5..=15u64).flat_map(|v| v.to_le_bytes()));
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_STATS, &b));
        b.extend((16..=20u32).flat_map(|v| v.to_le_bytes()));
        b.extend((21..=23u64).flat_map(|v| v.to_le_bytes()));
        assert_eq!(b.len(), 148);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_RING_STATS, &b));
        let (old, new) = (&prof.ring_stats[0], &prof.ring_stats[1]);
        assert_eq!((old.rings, old.creates, old.hops), (1, 5, 11));
        assert_eq!((old.attach_waits, old.wired_kb, old.repoints), (15, 0, 0));
        assert_eq!((new.wired_kb, new.rings_lazy), (16, 20));
        assert_eq!((new.reuse_early, new.quiesce_failed), (21, 23));

        b = (1..=4u32).flat_map(|v| v.to_le_bytes()).collect();
        b.extend((5..=13u64).flat_map(|v| v.to_le_bytes()));
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_CONTROL_STATS, &b));
        let c = &prof.control_stats[0];
        assert_eq!(
            (c.instance_id, c.capacity, c.depth, c.depth_max),
            (1, 2, 3, 4)
        );
        assert_eq!((c.enqueued, c.dropped), (5, 6));
        assert_eq!(c.drops, [7, 8, 9, 10, 11, 12, 13]);

        b = [1u32, 4096].iter().flat_map(|v| v.to_le_bytes()).collect();
        b.extend((3..=7u64).flat_map(|v| v.to_le_bytes()));
        b.extend_from_slice(&8u32.to_le_bytes());
        b.extend_from_slice(&9u64.to_le_bytes());
        b.extend_from_slice(&10u32.to_le_bytes());
        assert_eq!(b.len(), 64);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_CLIENT_RX_STATS, &b));
        let x = &prof.client_rx_stats[0];
        assert_eq!(
            (x.instance_id, x.slots, x.delivered, x.lost),
            (1, 4096, 3, 4)
        );
        assert_eq!((x.stale_cookie, x.op_errors, x.add_errors), (5, 6, 7));
        assert_eq!((x.clients, x.wakeups, x.depth_max), (8, 9, 10));

        b = (1..=15u64).flat_map(|v| v.to_le_bytes()).collect();
        b.extend((16..=21u32).flat_map(|v| v.to_le_bytes()));
        assert_eq!(b.len(), 144);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_PACER_STATS, &b));
        let p = &prof.pacer_stats[0];
        assert_eq!(
            (p.packets_scheduled, p.packets_sent, p.packets_late),
            (1, 2, 3)
        );
        assert_eq!((p.wakeups, p.overflows, p.catchup_drained), (7, 13, 15));
        assert_eq!((p.active_queues, p.max_lateness_us), (16, 17));
        assert_eq!((p.max_slot_processing_us, p.max_packets_per_slot), (20, 21));
    }

    #[test]
    fn packed_history_offsets() {
        let mut prof = EllaProfile::default();
        let mut b = Vec::new();
        b.push(0);
        for v in [1u32, 2, 3] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.push(8);
        for v in [100u32, 92, 99, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&0u16.to_le_bytes());
        b.push(4);
        b.extend_from_slice(b"/1/2");
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_HISTORY_PREFETCH, &b));
        match &prof.events[0].payload {
            EllaPayload::HistoryPrefetch(payload_data) => {
                let HistoryPrefetchData {
                    phase,
                    instance_id,
                    stream_id,
                    encode_group_id,
                    history_count,
                    live_edge,
                    segment_lo,
                    segment_hi,
                    stream_name,
                    ..
                } = &**payload_data;
                assert_eq!(*phase, 0);
                assert_eq!((*instance_id, *stream_id, *encode_group_id), (1, 2, 3));
                assert_eq!(*history_count, 8);
                assert_eq!((*live_edge, *segment_lo, *segment_hi), (100, 92, 99));
                assert_eq!(stream_name, "/1/2");
            }
            other => panic!("unexpected {other:?}"),
        }

        let mut b = Vec::new();
        for v in [1u32, 2, 3, 100] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.push(8);
        b.push(1);
        for v in [0xf0u32, 0x1, 95, 95, 98, 98] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(b.len(), 42);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_HISTORY_SEND, &b));
        assert!(matches!(
            &prof.events[1].payload,
            EllaPayload::HistorySend(d) if matches!(**d, HistorySendData {
                object_id: 100,
                history_count: 8,
                late_prefetch: true,
                sent_mask: 0xf0,
                miss_mask: 0x1,
                oldest_object_id: 95,
                newest_segment: 98,
                ..
            })
        ));

        let mut b = vec![2u8];
        for v in [1u32, 12, 923] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [504u16, 28, 3] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&(-5i32).to_le_bytes());
        b.extend_from_slice(&622i32.to_le_bytes());
        for v in [900u32, 1500, 2502] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&(-7i32).to_le_bytes());
        assert_eq!(b.len(), 43);
        assert!(ingest(&mut prof, 0, EVT_ELLA_RELAY_SEGMENT_FETCH, &b));
        assert!(matches!(
            &prof.events[2].payload,
            EllaPayload::SegmentFetch(d) if matches!(**d, SegmentFetchData {
                action: 2,
                stream_id: 12,
                segment: 923,
                http_code: 504,
                curl_error: 28,
                fetch_errors: 3,
                request_ast_us: -5,
                start_lag_us: 622,
                ttfb_us: 900,
                total_us: 1500,
                bytes: 2502,
                margin_us: -7,
                ..
            })
        ));
    }

    #[test]
    fn packed_payload_offsets() {
        let mut prof = EllaProfile::default();

        let mut session = vec![0; 64];
        session[..6].copy_from_slice(b"live/1");
        session.push(2);
        session.extend_from_slice(&3u32.to_le_bytes());
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SESSION_CREATE,
            &session
        ));

        let mut state = vec![ELLA_LIFECYCLE_CREATED, 0];
        state.extend_from_slice(&3u32.to_le_bytes());
        state.extend_from_slice(&11u32.to_le_bytes());
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_STATE, &state));

        let mut error = vec![4];
        error.extend_from_slice(&3u32.to_le_bytes());
        error.extend_from_slice(&99u32.to_le_bytes());
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_ERROR, &error));

        let mut object = vec![ELLA_OBJECT_COMPLETED];
        object.extend_from_slice(&3u32.to_le_bytes());
        object.push(2);
        object.extend_from_slice(&10u32.to_le_bytes());
        object.extend_from_slice(&8u32.to_le_bytes());
        object.extend_from_slice(&1000u32.to_le_bytes());
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_OBJECT_STATE, &object));

        let mut destroyed = vec![1];
        destroyed.extend_from_slice(&3u32.to_le_bytes());
        destroyed.extend_from_slice(&11u32.to_le_bytes());
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_CHANNEL_DESTROYED,
            &destroyed
        ));

        assert!(matches!(
            prof.events[1].payload,
            EllaPayload::ChannelState {
                instance_id: 3,
                subscribers: 11,
                ..
            }
        ));
        assert!(matches!(
            prof.events[2].payload,
            EllaPayload::ChannelError {
                instance_id: 3,
                detail: 99,
                ..
            }
        ));
        assert!(matches!(
            prof.events[3].payload,
            EllaPayload::ObjectState {
                instance_id: 3,
                boundary_index: 2,
                first_packet: 10,
                packets: 8,
                bytes: 1000,
                ..
            }
        ));
        assert!(matches!(
            prof.events[4].payload,
            EllaPayload::ChannelDestroyed {
                instance_id: 3,
                subscribers: 11,
                ..
            }
        ));
    }

    #[test]
    fn channel_count_and_global_session_skip_channel_table() {
        let mut b = Vec::new();
        for v in [1u32, 3, 0, 1, 8, 2] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 24);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT,
            &b
        ));
        assert!(prof.channels.is_empty());
        assert_eq!(prof.counts.len(), 1);
        let s = &prof.counts[0];
        assert_eq!(s.instance_id, 1);
        assert_eq!(s.channels, 3);
        assert_eq!(s.subscribers, 8);
        assert_eq!(s.sessions, 2);
    }

    #[test]
    fn channel_count_five_u32s() {
        let mut b = Vec::new();
        for v in [1u32, 3, 0, 1, 8] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 20);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT,
            &b
        ));
        let s = &prof.counts[0];
        assert_eq!(s.instance_id, 1);
        assert_eq!(s.channels, 3);
        assert_eq!(s.subscribers, 8);
        assert_eq!(s.sessions, 0);
    }

    #[test]
    fn channel_sample_offsets() {
        let mut b = Vec::new();
        for v in [2u32, 5, 1, 3, 7, 1200] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 24);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_SAMPLE, &b));
        assert_eq!(prof.channel_samples.len(), 1);
        let s = &prof.channel_samples[0];
        assert_eq!(s.session_id, 7);
        assert_eq!(s.instance_id, 2);
        assert_eq!(s.subscribers, 5);
        assert_eq!(s.subscribers_pending, 1);
        assert_eq!(s.subscribers_leaving, 3);
        assert_eq!(s.objects_completed, 7);
        assert_eq!(s.object_bytes, 1200);
        assert_eq!(s.packets, 0);
        assert!(prof.channels.is_empty());
    }

    #[test]
    fn channel_sample_with_packets() {
        let mut b = Vec::new();
        for v in [2u32, 5, 1, 3, 7, 1200, 4] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 28);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_SAMPLE, &b));
        assert_eq!(prof.channel_samples[0].packets, 4);
    }

    #[test]
    fn channel_stats_cdn_counters() {
        let mut b = Vec::new();
        for v in [
            1u32, 2, 0, 0, 0, 0, 3, 4, 5, 6, 10, 20, 1000, 2000, 1, 2, 0, 0, 30, 3000, 4, 0, 7,
        ] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 92);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &b
        ));
        let s = &prof.counts_total[0];
        assert_eq!(s.objects_up, 5);
        assert_eq!(s.objects_dn, 6);
        assert_eq!(s.packets_up, 10);
        assert_eq!(s.packets_dn, 20);
        assert_eq!(s.bytes_up, 1000);
        assert_eq!(s.bytes_dn, 2000);
        assert_eq!(s.joins_up, 1);
        assert_eq!(s.joins_dn, 2);
        assert_eq!(s.packets_dlvr, 30);
        assert_eq!(s.bytes_dlvr, 3000);
        assert_eq!(s.joins_dlvr, 4);
        assert_eq!(s.new_clients, 7);
    }

    #[test]
    fn channel_stats_cdn_counters_64bit_bytes() {
        let mut b = Vec::new();
        for v in [1u32, 2, 0, 0, 0, 0, 3, 4, 5, 6, 10, 20] {
            put_u32(&mut b, v);
        }
        b.extend_from_slice(&5_000_000_000u64.to_le_bytes());
        b.extend_from_slice(&6_000_000_000u64.to_le_bytes());
        for v in [1u32, 2, 0, 0, 30] {
            put_u32(&mut b, v);
        }
        b.extend_from_slice(&7_000_000_000u64.to_le_bytes());
        for v in [4u32, 0, 7] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 104);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &b
        ));
        assert_eq!(prof.counts_total[0].bytes_dlvr, 7_000_000_000);
        assert_eq!(prof.counts_total[0].clients_dn, 0);
        for v in [64u32, 190_000, 400_000] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 116);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &b
        ));
        let s = &prof.counts_total[0];
        assert_eq!(s.packets_dn, 20);
        assert_eq!(s.bytes_up, 5_000_000_000);
        assert_eq!(s.bytes_dn, 6_000_000_000);
        assert_eq!(s.joins_dn, 2);
        assert_eq!(s.packets_dlvr, 30);
        assert_eq!(s.bytes_dlvr, 7_000_000_000);
        assert_eq!(s.joins_dlvr, 4);
        assert_eq!(s.new_clients, 7);
        assert_eq!(s.clients_up, 64);
        assert_eq!(s.clients_dn, 190_000);
        assert_eq!(s.subscribers_dlvr, 400_000);
    }

    #[test]
    fn object_timing_offsets() {
        let mut b = Vec::new();
        for v in [1u32, 42, 8, 10, 2] {
            put_u32(&mut b, v);
        }
        put_u32(&mut b, (-1500i32) as u32);
        for v in [100u32, 200, 50] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 36);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 9, EVT_ELLA_RELAY_OBJECT_TIMING, &b));
        assert_eq!(prof.events.len(), 1);
        match &prof.events[0].payload {
            EllaPayload::ObjectTiming(payload_data) => {
                let ObjectTimingData {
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
                } = &**payload_data;
                assert_eq!(*instance_id, 1);
                assert_eq!(*object_id, 42);
                assert_eq!(*first_packet, 0);
                assert_eq!(*packets_sent, 8);
                assert_eq!(*packets_total, 10);
                assert_eq!(*packets_unsent, 2);
                assert_eq!(*start_lateness_us, -1500);
                assert_eq!(*signature_duration_us, 100);
                assert_eq!(*encode_duration_us, 200);
                assert_eq!(*enqueue_duration_us, 50);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn object_timing_first_packet() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let mut b = Vec::new();
        for v in [1u32, 42, 7000, 8, 10, 2] {
            put_u32(&mut b, v);
        }
        put_u32(&mut b, (-1500i32) as u32);
        for v in [100u32, 200, 50] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 40);
        let names = [
            "instance_id",
            "object_id",
            "first_packet",
            "packets_sent",
            "packets_total",
            "packets_unsent",
            "start_lateness_us",
            "signature_duration_us",
            "encode_duration_us",
            "enqueue_duration_us",
        ];
        let fields = names
            .iter()
            .enumerate()
            .map(|(i, n)| FieldSpec::scalar(n, DECODE_TYPE_U32, 4 * i as u16))
            .collect();
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "OBJECT_TIMING",
            fields,
            EVT_ELLA_RELAY_OBJECT_TIMING,
            "OBJECT_TIMING",
            "",
        ))
        .unwrap();
        for s in [None, Some(&schema)] {
            let mut prof = EllaProfile::default();
            assert!(ingest_ella_relay(
                &mut prof,
                1,
                0,
                0,
                6,
                9,
                EVT_ELLA_RELAY_OBJECT_TIMING,
                &b,
                0,
                b.len(),
                s,
            ));
            assert!(matches!(
                &prof.events[0].payload,
                EllaPayload::ObjectTiming(d) if matches!(**d, ObjectTimingData {
                    object_id: 42,
                    first_packet: 7000,
                    packets_sent: 8,
                    packets_total: 10,
                    packets_unsent: 2,
                    start_lateness_us: -1500,
                    enqueue_duration_us: 50,
                    ..
                })
            ));
        }
    }

    #[test]
    fn legacy_delta_traffic_and_delivered_stats_fold_into_channel_stats() {
        let mut stats = Vec::new();
        for v in [1u32, 2, 0, 0, 0, 0, 3, 4, 5, 6] {
            put_u32(&mut stats, v);
        }
        assert_eq!(stats.len(), 40);
        let traffic = |side: u8, base: u32| {
            let mut b = vec![side];
            b.extend_from_slice(&base.to_le_bytes());
            b.extend_from_slice(&(u64::from(base) * 1_000_000).to_le_bytes());
            for k in 1..=7u32 {
                b.extend_from_slice(&(base + k).to_le_bytes());
            }
            assert_eq!(b.len(), 41);
            b
        };
        let mut delivered = Vec::new();
        delivered.extend_from_slice(&30u32.to_le_bytes());
        delivered.extend_from_slice(&7_000_000_000u64.to_le_bytes());
        for v in [4u32, 1, 400] {
            delivered.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(delivered.len(), 24);

        let g = ELLA_RELAY_GLOBAL_SESSION;
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &stats
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &stats
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_TRAFFIC_STATS,
            &traffic(ELLA_SIDE_UPSTREAM, 10)
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_TRAFFIC_STATS,
            &traffic(ELLA_SIDE_DOWNSTREAM, 20)
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_DELIVERED_STATS,
            &delivered
        ));
        finish_ella_profile(&mut prof);
        assert!(prof.events.is_empty());
        assert_eq!(prof.counts_total.len(), 2);
        assert_eq!(prof.counts_total[0].packets_up, 0);
        let s = &prof.counts_total[1];
        assert_eq!((s.objects_up, s.objects_dn), (5, 6));
        assert_eq!((s.packets_up, s.bytes_up), (10, 10_000_000));
        assert_eq!((s.joins_up, s.switches_up, s.leaves_up), (11, 12, 13));
        assert_eq!((s.expiries_up, s.rejects_up, s.clients_up), (14, 15, 17));
        assert_eq!((s.packets_dn, s.bytes_dn), (20, 20_000_000));
        assert_eq!((s.joins_dn, s.switches_dn, s.leaves_dn), (21, 22, 23));
        assert_eq!((s.expiries_dn, s.rejects_dn, s.clients_dn), (24, 25, 27));
        assert_eq!(s.new_clients, 16 + 26);
        assert_eq!((s.packets_dlvr, s.bytes_dlvr), (30, 7_000_000_000));
        assert_eq!((s.joins_dlvr, s.switches_dlvr), (4, 1));
        assert_eq!(s.subscribers_dlvr, 400);
        assert!(prof.has_cdn_counters());
    }

    #[test]
    fn counter_diff_baseline_delta_and_reset() {
        let mut d: CounterDiff<u8, 2> = CounterDiff::default();
        assert_eq!(d.next(1, [100, 10]), None);
        assert_eq!(d.next(1, [150, 10]), Some([50, 0]));
        assert_eq!(d.next(2, [7, 7]), None);
        // A counter going down is a restart: the new totals are the delta.
        assert_eq!(d.next(1, [20, 30]), Some([20, 30]));
        assert_eq!(d.next(1, [25, 31]), Some([5, 1]));
        d.forget(&1);
        assert_eq!(d.next(1, [40, 40]), None);
        d.seed(3);
        assert_eq!(d.next(3, [4, 5]), Some([4, 5]));
    }

    fn traffic_totals(side: u8, base: u64) -> Vec<u8> {
        let mut b = vec![side];
        for k in 0..8u64 {
            b.extend_from_slice(&(base * (k + 1)).to_le_bytes());
        }
        b.extend_from_slice(&(base as u32 + 100).to_le_bytes());
        assert_eq!(b.len(), 69);
        b
    }

    fn traffic_totals_with_copies(side: u8, base: u64) -> Vec<u8> {
        let mut b = traffic_totals(side, base);
        b.extend_from_slice(&(base * 3).to_le_bytes());
        b.extend_from_slice(&(base * 3000).to_le_bytes());
        assert_eq!(b.len(), 85);
        b
    }

    fn delivered_totals(base: u64) -> Vec<u8> {
        let mut b = Vec::new();
        for k in 0..4u64 {
            b.extend_from_slice(&(base * (k + 1)).to_le_bytes());
        }
        b.extend_from_slice(&(base as u32 + 200).to_le_bytes());
        assert_eq!(b.len(), 36);
        b
    }

    /// Current ELLA TRAFFIC_STATS / DELIVERED_STATS are totals since process
    /// start: each CHANNEL_STATS row gets the difference from the previous
    /// sample of that side, the first is a baseline, and a decrease is a
    /// restart. Levels apply on every row.
    #[test]
    fn cumulative_traffic_and_delivered_stats_fold_as_differences() {
        let mut stats = Vec::new();
        for v in [1u32, 2, 0, 0, 0, 0, 3, 4, 5, 6] {
            put_u32(&mut stats, v);
        }
        let g = ELLA_RELAY_GLOBAL_SESSION;
        let mut prof = EllaProfile::default();
        let at = |prof: &mut EllaProfile, ts: u64, id: u32, b: &[u8]| {
            assert!(ingest_ella_relay(
                prof,
                ts,
                0,
                0,
                6,
                g,
                id,
                b,
                0,
                b.len(),
                None
            ));
        };
        for (ts, up, dn, dl) in [(1, 10, 1000, 30), (2, 15, 1600, 50), (3, 4, 1700, 55)] {
            at(
                &mut prof,
                ts * 1_000_000,
                EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
                &stats,
            );
            let ts = ts * 1_000_000 + 1;
            // Out of order on purpose: the fold sorts.
            at(
                &mut prof,
                ts,
                EVT_ELLA_RELAY_DELIVERED_STATS,
                &delivered_totals(dl),
            );
            at(
                &mut prof,
                ts,
                EVT_ELLA_RELAY_TRAFFIC_STATS,
                &traffic_totals(ELLA_SIDE_DOWNSTREAM, dn),
            );
            at(
                &mut prof,
                ts,
                EVT_ELLA_RELAY_TRAFFIC_STATS,
                &traffic_totals(ELLA_SIDE_UPSTREAM, up),
            );
        }
        assert!(prof.traffic_samples.iter().all(|s| s.cumulative));
        finish_ella_profile(&mut prof);
        let t = &prof.counts_total;
        assert_eq!(t.len(), 3);
        assert_eq!(
            (t[0].packets_up, t[0].bytes_dn, t[0].packets_dlvr),
            (0, 0, 0)
        );
        assert_eq!((t[0].clients_up, t[0].clients_dn), (110, 1100));
        assert_eq!(t[0].subscribers_dlvr, 230);
        // Downstream: 1000 -> 1600, counter k is base * (k + 1).
        assert_eq!(
            (t[1].packets_dn, t[1].bytes_dn, t[1].joins_dn),
            (600, 1200, 1800)
        );
        assert_eq!((t[1].rejects_dn, t[1].clients_dn), (4200, 1700));
        assert_eq!((t[1].packets_up, t[1].bytes_up), (5, 10));
        assert_eq!(t[1].new_clients, 40 + 4800);
        assert_eq!((t[1].packets_dlvr, t[1].bytes_dlvr), (20, 40));
        assert_eq!((t[1].joins_dlvr, t[1].switches_dlvr), (60, 80));
        // Upstream restarted (15 -> 4): the new totals are the delta.
        assert_eq!((t[2].packets_up, t[2].bytes_up, t[2].leaves_up), (4, 8, 20));
        assert_eq!((t[2].packets_dn, t[2].expiries_dn), (100, 600));
        assert_eq!(t[2].packets_dlvr, 5);
        assert!(t.iter().all(|r| r.copies_dn | r.copies_up == 0));
        assert!(t.iter().all(|r| r.copy_bytes_dn | r.copy_bytes_up == 0));
        assert!(prof.has_cdn_counters());
    }

    /// The 85-byte TRAFFIC_STATS appends `copies` / `copy_bytes` totals,
    /// differenced per side like the other counters.
    #[test]
    fn traffic_stats_copies_fold_as_differences() {
        let mut stats = Vec::new();
        for v in [1u32, 2, 0, 0, 0, 0, 3, 4, 5, 6] {
            put_u32(&mut stats, v);
        }
        let g = ELLA_RELAY_GLOBAL_SESSION;
        let mut prof = EllaProfile::default();
        let at = |prof: &mut EllaProfile, ts: u64, id: u32, b: &[u8]| {
            assert!(ingest_ella_relay(
                prof,
                ts,
                0,
                0,
                6,
                g,
                id,
                b,
                0,
                b.len(),
                None
            ));
        };
        for (ts, up, dn) in [(1, 10, 1000), (2, 15, 1600)] {
            at(
                &mut prof,
                ts * 1_000_000,
                EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
                &stats,
            );
            let ts = ts * 1_000_000 + 1;
            at(
                &mut prof,
                ts,
                EVT_ELLA_RELAY_TRAFFIC_STATS,
                &traffic_totals_with_copies(ELLA_SIDE_DOWNSTREAM, dn),
            );
            at(
                &mut prof,
                ts,
                EVT_ELLA_RELAY_TRAFFIC_STATS,
                &traffic_totals_with_copies(ELLA_SIDE_UPSTREAM, up),
            );
        }
        finish_ella_profile(&mut prof);
        let t = &prof.counts_total;
        assert_eq!((t[0].copies_dn, t[0].copy_bytes_dn), (0, 0));
        assert_eq!((t[1].copies_dn, t[1].copy_bytes_dn), (1800, 1_800_000));
        assert_eq!((t[1].copies_up, t[1].copy_bytes_up), (15, 15_000));
        assert_eq!((t[1].packets_dn, t[1].clients_dn), (600, 1700));
    }

    fn typed_traffic_schema(copies: bool) -> ProviderSchema {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let mut fields = vec![FieldSpec::scalar("side", DECODE_TYPE_U8, 0)];
        for (i, n) in [
            "packets",
            "bytes",
            "joins",
            "switches",
            "leaves",
            "expiries",
            "rejects",
            "new_clients",
        ]
        .iter()
        .enumerate()
        {
            fields.push(FieldSpec::scalar(n, DECODE_TYPE_U64, 1 + 8 * i as u16));
        }
        fields.push(FieldSpec::scalar("clients", DECODE_TYPE_U32, 65));
        if copies {
            fields.push(FieldSpec::scalar("copies", DECODE_TYPE_U64, 69));
            fields.push(FieldSpec::scalar("copy_bytes", DECODE_TYPE_U64, 77));
        }
        ProviderSchema::parse(&build_blob(
            "fanout_node",
            "TRAFFIC_STATS",
            fields,
            EVT_ELLA_RELAY_TRAFFIC_STATS,
            "TRAFFIC_STATS",
            "",
        ))
        .unwrap()
    }

    #[test]
    fn traffic_stats_typed_u64_is_cumulative() {
        let schema = typed_traffic_schema(false);
        let b = traffic_totals(ELLA_SIDE_DOWNSTREAM, 5_000_000_000);
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_TRAFFIC_STATS,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        let s = &prof.traffic_samples[0];
        assert!(s.cumulative);
        assert_eq!(s.side, Some(ELLA_SIDE_DOWNSTREAM));
        assert_eq!((s.packets, s.new_clients), (5_000_000_000, 40_000_000_000));
        assert_eq!((s.copies, s.copy_bytes), (0, 0));
    }

    #[test]
    fn traffic_stats_typed_reads_copies() {
        let schema = typed_traffic_schema(true);
        let b = traffic_totals_with_copies(ELLA_SIDE_DOWNSTREAM, 7);
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_TRAFFIC_STATS,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        let s = &prof.traffic_samples[0];
        assert!(s.cumulative);
        assert_eq!((s.packets, s.level), (7, 107));
        assert_eq!((s.copies, s.copy_bytes), (21, 21_000));
    }

    fn channel_totals_payload(inst: u32, subs: u32, objects: u64, bytes: u64) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [inst, subs, 1, 2] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for v in [objects, bytes, bytes / 1000] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        assert_eq!(b.len(), 40);
        b
    }

    fn frame_totals_payload(inst: u32, frames: u64, len: u64, actual_us: u64) -> Vec<u8> {
        let mut b = inst.to_le_bytes().to_vec();
        for v in [
            frames,
            frames / 2,
            len,
            actual_us * 2,
            actual_us,
            0,
            frames * 10,
        ] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&77u32.to_le_bytes());
        assert_eq!(b.len(), 64);
        b
    }

    fn ingest_at(prof: &mut EllaProfile, ts: u64, session_id: u64, event_id: u32, b: &[u8]) {
        assert!(ingest_ella_relay(
            prof,
            ts,
            0,
            0,
            6,
            session_id,
            event_id,
            b,
            0,
            b.len(),
            None
        ));
    }

    /// CHANNEL_TOTALS counters are totals since the channel was created:
    /// the plots get per-instance differences, levels pass through, and a
    /// decrease is a re-created channel.
    #[test]
    fn channel_totals_become_per_interval_samples() {
        let mut prof = EllaProfile::default();
        let t = EVT_ELLA_RELAY_CHANNEL_TOTALS;
        // Instance 2 predates the capture; its first sample is a baseline.
        ingest_at(
            &mut prof,
            3_000_000,
            7,
            t,
            &channel_totals_payload(2, 4, 50, 9_000_000),
        );
        ingest_at(
            &mut prof,
            1_000_000,
            7,
            t,
            &channel_totals_payload(2, 5, 40, 5_000_000),
        );
        ingest_at(
            &mut prof,
            2_000_000,
            7,
            t,
            &channel_totals_payload(3, 1, 7, 6_000_000_000),
        );
        ingest_at(
            &mut prof,
            4_000_000,
            7,
            t,
            &channel_totals_payload(2, 3, 2, 100_000),
        );
        assert!(prof.channel_samples.is_empty());
        finish_ella_profile(&mut prof);
        let got: Vec<(u64, u32, u32, u32, u32, u32)> = prof
            .channel_samples
            .iter()
            .map(|s| {
                (
                    s.ts / 1_000_000,
                    s.instance_id,
                    s.subscribers,
                    s.objects_completed,
                    s.object_bytes,
                    s.packets,
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (1, 2, 5, 0, 0, 0),
                (2, 3, 1, 0, 0, 0),
                (3, 2, 4, 10, 4_000_000, 4_000),
                (4, 2, 3, 2, 100_000, 100),
            ]
        );
        assert_eq!(prof.channel_samples[0].subscribers_pending, 1);
        assert_eq!(prof.channel_samples[0].subscribers_leaving, 2);
    }

    /// CREATED on an instance starts its totals from zero, so the first
    /// sample after it is all traffic; CHANNEL_DESTROYED drops the
    /// baseline so a re-created channel starts over.
    #[test]
    fn channel_totals_start_from_created_and_stop_at_destroyed() {
        let mut prof = EllaProfile::default();
        let t = EVT_ELLA_RELAY_CHANNEL_TOTALS;
        let mut created = vec![ELLA_LIFECYCLE_CREATED, 1];
        created.extend_from_slice(&2u32.to_le_bytes());
        created.extend_from_slice(&1u32.to_le_bytes());
        let mut destroyed = vec![1];
        destroyed.extend_from_slice(&2u32.to_le_bytes());
        destroyed.extend_from_slice(&0u32.to_le_bytes());
        ingest_at(
            &mut prof,
            500_000,
            7,
            EVT_ELLA_RELAY_CHANNEL_STATE,
            &created,
        );
        ingest_at(
            &mut prof,
            1_000_000,
            7,
            t,
            &channel_totals_payload(2, 1, 3, 3_000),
        );
        ingest_at(
            &mut prof,
            2_000_000,
            7,
            EVT_ELLA_RELAY_CHANNEL_DESTROYED,
            &destroyed,
        );
        ingest_at(
            &mut prof,
            3_000_000,
            7,
            t,
            &channel_totals_payload(2, 1, 9, 9_000),
        );
        ingest_at(
            &mut prof,
            4_000_000,
            7,
            t,
            &channel_totals_payload(2, 1, 10, 10_000),
        );
        finish_ella_profile(&mut prof);
        let bytes: Vec<u32> = prof
            .channel_samples
            .iter()
            .map(|s| s.object_bytes)
            .collect();
        assert_eq!(bytes, vec![3_000, 0, 1_000]);
    }

    /// A file that starts with a state rundown replays live channels as
    /// CREATED (reason UNSPECIFIED); their first CHANNEL_TOTALS is a
    /// baseline, not traffic since creation.
    #[test]
    fn channel_totals_rundown_created_keeps_baseline() {
        let mut prof = EllaProfile::default();
        let t = EVT_ELLA_RELAY_CHANNEL_TOTALS;
        let mut rundown = vec![ELLA_LIFECYCLE_CREATED, ELLA_LIFECYCLE_REASON_UNSPECIFIED];
        rundown.extend_from_slice(&2u32.to_le_bytes());
        rundown.extend_from_slice(&1u32.to_le_bytes());
        ingest_at(
            &mut prof,
            500_000,
            7,
            EVT_ELLA_RELAY_CHANNEL_STATE,
            &rundown,
        );
        ingest_at(
            &mut prof,
            1_000_000,
            7,
            t,
            &channel_totals_payload(2, 1, 466, 1_000_000_000),
        );
        ingest_at(
            &mut prof,
            2_000_000,
            7,
            t,
            &channel_totals_payload(2, 1, 467, 1_000_001_000),
        );
        finish_ella_profile(&mut prof);
        let objects: Vec<u32> = prof
            .channel_samples
            .iter()
            .map(|s| s.objects_completed)
            .collect();
        assert_eq!(objects, vec![0, 1]);
    }

    /// FRAME_TOTALS differences become FRAME_SAMPLEs, so rate is
    /// Δsum_frame_len / Δduration; a baseline with no prior total is
    /// dropped and max_overshoot_us passes through.
    #[test]
    fn frame_totals_become_per_interval_samples() {
        let mut prof = EllaProfile::default();
        let f = EVT_ELLA_RELAY_FRAME_TOTALS;
        ingest_at(
            &mut prof,
            2_000_000,
            7,
            f,
            &frame_totals_payload(1, 30, 900_000, 9_000),
        );
        ingest_at(
            &mut prof,
            1_000_000,
            7,
            f,
            &frame_totals_payload(1, 10, 100_000, 1_000),
        );
        ingest_at(
            &mut prof,
            3_000_000,
            7,
            f,
            &frame_totals_payload(1, 4, 40_000, 400),
        );
        finish_ella_profile(&mut prof);
        assert_eq!(prof.frame_samples.len(), 2);
        let s = &prof.frame_samples[0];
        assert_eq!(s.ts, 2_000_000);
        assert_eq!((s.frames, s.frames_stretched, s.sum_packets), (20, 10, 200));
        assert_eq!((s.sum_frame_len, s.sum_actual_us), (800_000, 8_000));
        assert_eq!((s.sum_planned_us, s.sum_fwd_us), (16_000, 0));
        assert_eq!(s.max_overshoot_us, 77);
        // Restart: the new totals are the interval.
        let s = &prof.frame_samples[1];
        assert_eq!(
            (s.frames, s.sum_frame_len, s.sum_actual_us),
            (4, 40_000, 400)
        );
    }

    /// The longer CHANNEL_TOTALS: `inproc_attached` is a level and the two
    /// appended u64 totals are differenced with the rest.
    #[test]
    fn extended_channel_totals_difference_appended_counters() {
        let mut prof = EllaProfile::default();
        for (ts, inproc, no_ring, skipped) in [(1, 3u32, 100u64, 10u64), (2, 2, 160, 11)] {
            let mut b = channel_totals_payload(2, 5, ts, ts * 1000);
            b.extend_from_slice(&inproc.to_le_bytes());
            b.extend_from_slice(&no_ring.to_le_bytes());
            b.extend_from_slice(&skipped.to_le_bytes());
            assert_eq!(b.len(), 60);
            ingest_at(
                &mut prof,
                ts * 1_000_000,
                7,
                EVT_ELLA_RELAY_CHANNEL_TOTALS,
                &b,
            );
        }
        finish_ella_profile(&mut prof);
        let got: Vec<(u32, u32, u32, u32)> = prof
            .channel_samples
            .iter()
            .map(|s| {
                (
                    s.object_bytes,
                    s.inproc_attached,
                    s.publish_no_ring,
                    s.drain_skipped_pending,
                )
            })
            .collect();
        assert_eq!(got, vec![(0, 3, 0, 0), (1000, 2, 60, 1)]);
    }

    #[test]
    fn offload_stats_reads_rxring_truncated() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let names = [
            "send_seq_ok",
            "send_seq_stale",
            "rxring_routed",
            "rxring_else_gate",
            "rxring_else_unreg",
            "rxring_else_malformed",
            "rxring_truncated",
            "rxring_dropped_unreg",
            "rxring_result",
            "rxring_port",
            "rxring_errno",
            "rxring_region_bytes",
            "rxring_else_nocls",
            "catch_overrun",
            "rings_wired",
            "rings_catch_all",
            "ring_past_final",
        ];
        let fields = names
            .iter()
            .enumerate()
            .map(|(i, n)| FieldSpec::scalar(n, DECODE_TYPE_U32, 4 * i as u16))
            .collect();
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "OFFLOAD_STATS",
            fields,
            EVT_ELLA_RELAY_OFFLOAD_STATS,
            "OFFLOAD_STATS",
            "",
        ))
        .unwrap();
        let mut b = Vec::new();
        for v in 1..=17u32 {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_OFFLOAD_STATS,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        let s = &prof.offload_samples[0];
        assert_eq!((s.rxring_truncated, s.rxring_overwrites), (7, 0));
        assert_eq!((s.rxring_dropped_unreg, s.rxring_else_nocls), (8, 13));
        assert_eq!(s.catch_overrun, 14);
        assert_eq!(s.rings_wired, 15);
        assert_eq!(s.rings_catch_all, 16);
        assert_eq!(s.ring_past_final, 17);
    }

    #[test]
    fn totals_schema_offsets() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "CHANNEL_TOTALS",
            vec![
                FieldSpec::scalar("instance_id", DECODE_TYPE_U32, 0),
                FieldSpec::scalar("subscribers", DECODE_TYPE_U32, 4),
                FieldSpec::scalar("subscribers_pending", DECODE_TYPE_U32, 8),
                FieldSpec::scalar("subscribers_leaving", DECODE_TYPE_U32, 12),
                FieldSpec::scalar("objects_completed", DECODE_TYPE_U64, 16),
                FieldSpec::scalar("object_bytes", DECODE_TYPE_U64, 24),
                FieldSpec::scalar("packets", DECODE_TYPE_U64, 32),
            ],
            EVT_ELLA_RELAY_CHANNEL_TOTALS,
            "CHANNEL_TOTALS",
            "",
        ))
        .unwrap();
        let b = channel_totals_payload(2, 5, 7, 6_000_000_000);
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            7,
            EVT_ELLA_RELAY_CHANNEL_TOTALS,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        let s = &prof.channel_totals[0];
        assert_eq!((s.instance_id, s.subscribers), (2, 5));
        assert_eq!((s.object_bytes, s.packets), (6_000_000_000, 6_000_000));
    }

    #[test]
    fn subscriber_client_v4_mapped_and_pbcid() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "SUBSCRIBER_CLIENT",
            vec![
                FieldSpec::scalar("instance_id", DECODE_TYPE_U32, 0),
                FieldSpec::scalar("client_id", DECODE_TYPE_U32, 4),
                FieldSpec::scalar("subscriber_port", DECODE_TYPE_U16, 8),
                FieldSpec::scalar("subscriber_address", DECODE_TYPE_IN6_ADDR, 10),
                FieldSpec::scalar("pbcid_len", DECODE_TYPE_U8, 26),
                FieldSpec::varlen("pbcid", DECODE_TYPE_U8, 27, 5, 128),
            ],
            EVT_ELLA_RELAY_SUBSCRIBER_CLIENT,
            "SUBSCRIBER_CLIENT",
            "",
        ))
        .unwrap();
        let b = client_payload(2, 77, b"pbc-42");
        for s in [None, Some(&schema)] {
            let mut prof = EllaProfile::default();
            assert!(ingest_ella_relay(
                &mut prof,
                1,
                0,
                0,
                6,
                ELLA_RELAY_GLOBAL_SESSION,
                EVT_ELLA_RELAY_SUBSCRIBER_CLIENT,
                &b,
                0,
                b.len(),
                s,
            ));
            match &prof.events[0].payload {
                EllaPayload::SubscriberClient(payload_data) => {
                    let SubscriberClientData {
                        instance_id,
                        client_id,
                        subscriber_address,
                        subscriber_port,
                        pbcid,
                    } = &**payload_data;
                    assert_eq!((*instance_id, *client_id), (2, 77));
                    assert_eq!(subscriber_address, "192.0.2.7");
                    assert_eq!(*subscriber_port, 5000);
                    assert_eq!(pbcid, "pbc-42");
                }
                other => panic!("unexpected {other:?}"),
            }
            assert!(prof.channels.is_empty());
        }
    }

    #[test]
    fn channel_sample_updates_existing_session() {
        let mut create = Vec::new();
        put_cstr(&mut create, "live/1", 64);
        put_u8(&mut create, 2);
        put_u32(&mut create, 1);
        let mut b = Vec::new();
        for v in [2u32, 5, 1, 3, 7, 1200] {
            put_u32(&mut b, v);
        }
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_SESSION_CREATE, &create));
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_CHANNEL_SAMPLE, &b));
        let ch = &prof.channels[&(6, 7)];
        assert_eq!(ch.channel_name, "live/1");
        assert_eq!(ch.occ_by_inst[&2], 5);
        assert_eq!(ch.peak_subscribers, 5);
        apply_channel_sample_peaks(&mut prof);
        assert_eq!(prof.channels[&(6, 7)].peak_subscribers, 5);
    }

    #[test]
    fn frame_sample_offsets() {
        let mut b = Vec::new();
        for v in [2u32, 10, 3, 250_000, 1_000_000, 500_000, 0, 40] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 32);
        let mut prof = EllaProfile::default();
        assert!(ingest(&mut prof, 7, EVT_ELLA_RELAY_FRAME_SAMPLE, &b));
        assert_eq!(prof.frame_samples.len(), 1);
        let s = &prof.frame_samples[0];
        assert_eq!(s.session_id, 7);
        assert_eq!(s.instance_id, 2);
        assert_eq!(s.frames, 10);
        assert_eq!(s.frames_stretched, 3);
        assert_eq!(s.sum_frame_len, 250_000);
        assert_eq!(s.sum_planned_us, 1_000_000);
        assert_eq!(s.sum_actual_us, 500_000);
        assert_eq!(s.sum_fwd_us, 0);
        assert_eq!(s.max_overshoot_us, 40);
    }

    #[test]
    fn channel_sample_on_global_session_skips_channel_table() {
        let mut b = Vec::new();
        for v in [2u32, 5, 1, 3, 7, 1200] {
            put_u32(&mut b, v);
        }
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_SAMPLE,
            &b
        ));
        assert_eq!(prof.channel_samples.len(), 1);
        assert!(prof.channels.is_empty());
    }

    #[test]
    fn channel_count_total_offsets() {
        let mut b = Vec::new();
        for v in [2u32, 10, 1, 5, 3, 7, 4, 40] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 32);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &b
        ));
        assert!(prof.counts.is_empty());
        let t = &prof.counts_total[0];
        assert_eq!(t.channels_up, 2);
        assert_eq!(t.channels_dn, 10);
        assert_eq!(t.channels_pending_leave_up, 1);
        assert_eq!(t.channels_pending_leave_dn, 5);
        assert_eq!(t.channels_pending_retire_up, 3);
        assert_eq!(t.channels_pending_retire_dn, 7);
        assert_eq!(t.subscribers_up, 4);
        assert_eq!(t.subscribers_dn, 40);
    }

    #[test]
    fn channel_count_total_summed_offsets() {
        let mut b = Vec::new();
        for v in [2u32, 10, 1, 3, 4, 40] {
            put_u32(&mut b, v);
        }
        assert_eq!(b.len(), 24);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_CHANNEL_COUNT_TOTAL,
            &b
        ));
        let t = &prof.counts_total[0];
        assert_eq!(t.channels_up, 2);
        assert_eq!(t.channels_dn, 10);
        assert_eq!(t.channels_pending_leave_up, 0);
        assert_eq!(t.channels_pending_leave_dn, 1);
        assert_eq!(t.channels_pending_retire_up, 0);
        assert_eq!(t.channels_pending_retire_dn, 3);
        assert_eq!(t.subscribers_up, 4);
        assert_eq!(t.subscribers_dn, 40);
    }

    #[test]
    fn relay_error_offsets() {
        let mut b = Vec::new();
        put_u8(&mut b, 1);
        put_u32(&mut b, 3);
        put_u32(&mut b, 9);
        put_u8(&mut b, 1);
        put_u32(&mut b, 42);
        assert_eq!(b.len(), 20);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_RELAY_ERROR,
            &b
        ));
        match &prof.events[0].payload {
            EllaPayload::RelayError(payload_data) => {
                let RelayErrorData {
                    code,
                    instance_id,
                    channel_id,
                    channel_id_known,
                    detail,
                    message_type,
                    subscriber_address,
                    subscriber_port,
                } = &**payload_data;
                assert_eq!(*code, 1);
                assert_eq!(*instance_id, 3);
                assert_eq!(*channel_id, 9);
                assert!(*channel_id_known);
                assert_eq!(*detail, 42);
                assert_eq!(*message_type, 0);
                assert!(subscriber_address.is_empty());
                assert_eq!(*subscriber_port, 0);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(prof.channels.is_empty());
    }

    #[test]
    fn relay_error_extended_offsets() {
        let mut b = vec![42];
        b.extend_from_slice(&7u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&4242u16.to_le_bytes());
        b.push(0);
        b.push(0x12);
        b.push(16);
        assert_eq!(b.len(), 18);
        b.extend_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_RELAY_ERROR,
            &b
        ));
        match &prof.events[0].payload {
            EllaPayload::RelayError(payload_data) => {
                let RelayErrorData {
                    code,
                    instance_id,
                    detail,
                    message_type,
                    subscriber_address,
                    subscriber_port,
                    ..
                } = &**payload_data;
                assert_eq!(*code, 42);
                assert_eq!(*instance_id, 7);
                assert_eq!(*detail, 0);
                assert_eq!(*message_type, 0x12);
                assert_eq!(subscriber_address, "2001:db8::1");
                assert_eq!(*subscriber_port, 4242);
                assert_eq!(ella_fanout_message_type_name(0xc6), "DATA_2");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn schema_packed_channel_state() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "CHANNEL_STATE",
            vec![
                FieldSpec::scalar("state", DECODE_TYPE_U8, 0),
                FieldSpec::scalar("reason", DECODE_TYPE_U8, 1),
                FieldSpec::scalar("instance_id", DECODE_TYPE_U32, 2),
                FieldSpec::scalar("subscribers", DECODE_TYPE_U32, 6),
            ],
            EVT_ELLA_RELAY_CHANNEL_STATE,
            "CHANNEL_STATE",
            "",
        ))
        .unwrap();
        let mut b = vec![3, 1];
        b.extend_from_slice(&9u32.to_le_bytes());
        b.extend_from_slice(&4u32.to_le_bytes());
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            7,
            EVT_ELLA_RELAY_CHANNEL_STATE,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        match &prof.events[0].payload {
            EllaPayload::ChannelState {
                state,
                reason,
                instance_id,
                subscribers,
            } => {
                assert_eq!((*state, *reason, *instance_id, *subscribers), (3, 1, 9, 4));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn subscriber_payload(state: u8) -> Vec<u8> {
        let mut b = vec![state, 0];
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&5000u16.to_le_bytes());
        b.push(4);
        b.extend_from_slice(&[10, 0, 0, 1]);
        b
    }

    fn subscriber_schema(values: Vec<(u32, &'static str)>) -> ProviderSchema {
        use crate::elog_parser::schema::test_support::{
            build_blob_enums, EnumSpec, EventSpec, FieldSpec, StructSpec,
        };
        ProviderSchema::parse(&build_blob_enums(
            "fanout_node",
            &[EnumSpec {
                name: "subscriber_state",
                values,
            }],
            &[StructSpec {
                name: "SUBSCRIBER_STATE",
                fields: vec![
                    FieldSpec::enumerated("state", DECODE_TYPE_U8, 0, 1),
                    FieldSpec::scalar("reason", DECODE_TYPE_U8, 1),
                    FieldSpec::scalar("instance_id", DECODE_TYPE_U32, 2),
                    FieldSpec::scalar("subscribers", DECODE_TYPE_U32, 6),
                    FieldSpec::scalar("subscriber_port", DECODE_TYPE_U16, 10),
                    FieldSpec::scalar("subscriber_address_len", DECODE_TYPE_U8, 12),
                    FieldSpec::scalar("subscriber_address", DECODE_TYPE_U8, 13),
                ],
            }],
            &[EventSpec {
                id: EVT_ELLA_RELAY_CHANNEL_SUBSCRIBER,
                name: "SUBSCRIBER_STATE",
                struct_index: 1,
                format: "",
            }],
        ))
        .unwrap()
    }

    fn ingest_subscriber(prof: &mut EllaProfile, schema: Option<&ProviderSchema>, state: u8) {
        let b = subscriber_payload(state);
        assert!(ingest_ella_relay(
            prof,
            1,
            0,
            0,
            6,
            7,
            EVT_ELLA_RELAY_CHANNEL_SUBSCRIBER,
            &b,
            0,
            b.len(),
            schema,
        ));
    }

    /// Newer ELLA moves the terminal state to 3; the blob's enum table is
    /// what says so, and occupancy has to drop on it.
    #[test]
    fn subscriber_leave_is_the_enum_table_terminal_state() {
        let schema = subscriber_schema(vec![
            (0, "SUBSCRIBING"),
            (1, "SUBSCRIBED"),
            (2, "UNSUBSCRIBING"),
            (3, "UNSUBSCRIBED"),
        ]);
        let mut prof = EllaProfile::default();
        ingest_subscriber(&mut prof, Some(&schema), 1);
        ingest_subscriber(&mut prof, Some(&schema), 3);
        let states: Vec<u8> = prof
            .events
            .iter()
            .filter_map(|e| match e.payload {
                EllaPayload::ChannelSubscriber { state, .. } => Some(state),
                _ => None,
            })
            .collect();
        assert_eq!(
            states,
            vec![ELLA_SUBSCRIBER_SUBSCRIBED, ELLA_SUBSCRIBER_UNSUBSCRIBED]
        );
        assert_eq!(prof.channels[&(6, 7)].occ_by_inst[&2], 0);
        assert_eq!(prof.channels[&(6, 7)].peak_subscribers, 1);
    }

    /// An upstream subscription's `UNSUBSCRIBING` is a transition, not a
    /// leave — the terminal `UNSUBSCRIBED` still follows it.
    #[test]
    fn subscriber_unsubscribing_holds_occupancy() {
        let schema = subscriber_schema(vec![
            (0, "SUBSCRIBING"),
            (1, "SUBSCRIBED"),
            (2, "UNSUBSCRIBING"),
            (3, "UNSUBSCRIBED"),
        ]);
        let mut prof = EllaProfile::default();
        ingest_subscriber(&mut prof, Some(&schema), 1);
        ingest_subscriber(&mut prof, Some(&schema), 2);
        assert_eq!(prof.channels[&(6, 7)].occ_by_inst[&2], 1);
    }

    /// Pre-#460 captures numbered the terminal state 2, whether or not
    /// they carry a blob that names it.
    #[test]
    fn legacy_subscriber_leave_is_state_2() {
        let schema = subscriber_schema(vec![
            (0, "SUBSCRIBING"),
            (1, "SUBSCRIBED"),
            (2, "UNSUBSCRIBED"),
        ]);
        for s in [Some(&schema), None] {
            let mut prof = EllaProfile::default();
            ingest_subscriber(&mut prof, s, 1);
            ingest_subscriber(&mut prof, s, 2);
            match prof.events[1].payload {
                EllaPayload::ChannelSubscriber { state, .. } => {
                    assert_eq!(state, ELLA_SUBSCRIBER_UNSUBSCRIBED);
                }
                ref other => panic!("unexpected {other:?}"),
            }
            assert_eq!(prof.channels[&(6, 7)].occ_by_inst[&2], 0);
        }
    }

    fn client_payload(instance_id: u32, client_id: u32, pbcid: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&instance_id.to_le_bytes());
        b.extend_from_slice(&client_id.to_le_bytes());
        b.extend_from_slice(&5000u16.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 192, 0, 2, 7]);
        b.push(pbcid.len() as u8);
        assert_eq!(b.len(), 27);
        b.extend_from_slice(pbcid);
        b
    }

    fn join_payload(sub_id: u32, replay: u8) -> Vec<u8> {
        let mut b = Vec::new();
        for v in [2u32, sub_id, 77, 1234] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&40u16.to_le_bytes());
        b.push(replay);
        assert_eq!(b.len(), 19);
        b
    }

    fn leave_payload(sub_id: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&2u32.to_le_bytes());
        b.extend_from_slice(&sub_id.to_le_bytes());
        b.push(2);
        b.extend_from_slice(&1500u32.to_le_bytes());
        b.extend_from_slice(&300u32.to_le_bytes());
        b.extend_from_slice(&7_000_000_000u64.to_le_bytes());
        b.extend_from_slice(&12u32.to_le_bytes());
        assert_eq!(b.len(), 29);
        b
    }

    #[test]
    fn subscriber_join_leave_offsets() {
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &join_payload(5, 1)
        ));
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_LEAVE,
            &leave_payload(5)
        ));
        match &prof.events[0].payload {
            EllaPayload::SubscriberJoin(payload_data) => {
                let SubscriberJoinData {
                    instance_id,
                    sub_id,
                    client_id,
                    request_id,
                    pending_ms,
                    replay,
                    ..
                } = &**payload_data;
                assert_eq!((*instance_id, *sub_id), (2, 5));
                assert_eq!((*client_id, *request_id, *pending_ms), (77, 1234, 40));
                assert!(*replay);
            }
            other => panic!("unexpected {other:?}"),
        }
        match &prof.events[1].payload {
            EllaPayload::SubscriberLeave {
                instance_id,
                sub_id,
                reason,
                duration_ms,
                packets,
                bytes,
                objects,
            } => {
                assert_eq!((*instance_id, *sub_id, *reason), (2, 5, 2));
                assert_eq!((*duration_ms, *packets), (1500, 300));
                assert_eq!((*bytes, *objects), (7_000_000_000, 12));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn subscriber_joined_schema_offsets() {
        use crate::elog_parser::schema::test_support::{build_blob, FieldSpec};
        let schema = ProviderSchema::parse(&build_blob(
            "fanout_node",
            "SUBSCRIBER_JOINED",
            vec![
                FieldSpec::scalar("instance_id", DECODE_TYPE_U32, 0),
                FieldSpec::scalar("sub_id", DECODE_TYPE_U32, 4),
                FieldSpec::scalar("client_id", DECODE_TYPE_U32, 8),
                FieldSpec::scalar("request_id", DECODE_TYPE_U32, 12),
                FieldSpec::scalar("pending_ms", DECODE_TYPE_U16, 16),
                FieldSpec::scalar("replay", DECODE_TYPE_U8, 18),
            ],
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            "SUBSCRIBER_JOINED",
            "",
        ))
        .unwrap();
        let b = join_payload(5, 0);
        let mut prof = EllaProfile::default();
        assert!(ingest_ella_relay(
            &mut prof,
            1,
            0,
            0,
            6,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &b,
            0,
            b.len(),
            Some(&schema),
        ));
        assert!(matches!(
            &prof.events[0].payload,
            EllaPayload::SubscriberJoin(d) if matches!(**d, SubscriberJoinData {
                sub_id: 5,
                client_id: 77,
                request_id: 1234,
                pending_ms: 40,
                replay: false,
                ..
            })
        ));
        assert_eq!(prof.channels[&(6, 7)].occ_by_inst[&2], 1);
    }

    /// JOINED carries only a client id; the address and PBCID come from
    /// SUBSCRIBER_CLIENT on the same instance, even one logged after it.
    #[test]
    fn subscriber_joined_takes_its_client_identity() {
        let mut prof = EllaProfile::default();
        let g = ELLA_RELAY_GLOBAL_SESSION;
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_SUBSCRIBER_CLIENT,
            &client_payload(2, 77, b"pbc-42")
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_SUBSCRIBER_CLIENT,
            &client_payload(3, 77, b"other")
        ));
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &join_payload(5, 0)
        ));
        let mut late = join_payload(6, 0);
        late[8..12].copy_from_slice(&78u32.to_le_bytes());
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &late
        ));
        assert!(ingest(
            &mut prof,
            g,
            EVT_ELLA_RELAY_SUBSCRIBER_CLIENT,
            &client_payload(2, 78, b"")
        ));
        finish_ella_profile(&mut prof);
        let joins: Vec<(u32, String, u16, String)> = prof
            .events
            .iter()
            .filter_map(|e| match &e.payload {
                EllaPayload::SubscriberJoin(payload_data) => {
                    let SubscriberJoinData {
                        sub_id,
                        subscriber_address,
                        subscriber_port,
                        pbcid,
                        ..
                    } = &**payload_data;
                    Some((
                        *sub_id,
                        subscriber_address.clone(),
                        *subscriber_port,
                        pbcid.clone(),
                    ))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            joins,
            vec![
                (5, "192.0.2.7".into(), 5000, "pbc-42".into()),
                (6, "192.0.2.7".into(), 5000, String::new()),
            ]
        );
    }

    /// A replay for a live key holds occupancy; one for an unseen key
    /// (joined before the capture) counts. A LEAVE for a key never seen
    /// still decrements, as UNSUBSCRIBED does here.
    #[test]
    fn subscriber_join_replay_and_leave_occupancy() {
        let mut prof = EllaProfile::default();
        let occ = |prof: &EllaProfile| prof.channels[&(6, 7)].occ_by_inst[&2];
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &join_payload(1, 0)
        ));
        assert_eq!(occ(&prof), 1);
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &join_payload(1, 1)
        ));
        assert_eq!(occ(&prof), 1);
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_JOINED,
            &join_payload(2, 1)
        ));
        assert_eq!(occ(&prof), 2);
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_LEAVE,
            &leave_payload(1)
        ));
        assert_eq!(occ(&prof), 1);
        assert!(ingest(
            &mut prof,
            7,
            EVT_ELLA_RELAY_SUBSCRIBER_LEAVE,
            &leave_payload(9)
        ));
        assert_eq!(occ(&prof), 0);
        assert_eq!(prof.channels[&(6, 7)].peak_subscribers, 2);
        assert!(prof.live_subs.contains(&(6, 7, 2, 2)));
    }

    #[test]
    fn node_identity_relay_id() {
        let mut prof = EllaProfile::default();
        assert!(ingest(
            &mut prof,
            ELLA_RELAY_GLOBAL_SESSION,
            EVT_ELLA_RELAY_NODE_IDENTITY,
            &4242u32.to_le_bytes()
        ));
        assert!(matches!(
            prof.events[0].payload,
            EllaPayload::NodeIdentity { relay_id: 4242 }
        ));
        assert_eq!(
            ella_relay_event_name(EVT_ELLA_RELAY_SUBSCRIBER_JOINED),
            "SUBSCRIBER_JOINED"
        );
        assert_eq!(
            ella_relay_event_name(EVT_ELLA_RELAY_SUBSCRIBER_CLIENT),
            "SUBSCRIBER_CLIENT"
        );
        assert_eq!(ella_subscriber_reason_name(9), "SOURCE_ENDED");
        assert_eq!(
            ella_relay_event_name(EVT_ELLA_RELAY_SUBSCRIBER_LEAVE),
            "SUBSCRIBER_LEAVE"
        );
    }
}
