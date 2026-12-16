use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

use crate::crypto::{derive_session_xor_key, load_dispatch_xor_key, resolve_or_init_keys_dir};
use crate::packet::{cmd_v4_0, cmd_v7_2, xor_crypt, PacketFrame};
use crate::v4_0::SessionV40;
use crate::v7_2::V72Session;
use crate::ProtocolError;
use teyvat_core::{CampaignProfile, CampaignStore, CoopSession, SceneGroupSpawns};

/// KCP handshake control codes used by the game UDP transport.
pub const KCP_HANDSHAKE_CONNECT: u32 = 0x0000_00FF;
pub const KCP_HANDSHAKE_ACCEPT: u32 = 0x0000_0145;
pub const KCP_HANDSHAKE_DISCONNECT: u32 = 0x0000_0194;

/// Standard KCP v1 command types.
pub const IKCP_CMD_PUSH: u8 = 81;
pub const IKCP_CMD_ACK: u8 = 82;
pub const IKCP_CMD_WASK: u8 = 83;
pub const IKCP_CMD_WINS: u8 = 84;
pub const IKCP_OVERHEAD: usize = 24;
pub const IKCP_MTU_PAYLOAD: usize = 1200;

/// Parsed UDP/KCP handshake control packet (20 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KcpHandshake {
    pub magic_head: u32,
    pub conv: u32,
    pub token: u32,
    pub data: u32,
    pub magic_tail: u32,
}

impl KcpHandshake {
    /// Decode a 20-byte big-endian handshake datagram.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 20 {
            return None;
        }
        Some(Self {
            magic_head: u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            conv: u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            token: u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
            data: u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]),
            magic_tail: u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        })
    }

    /// Encode this handshake packet into 20 big-endian bytes.
    pub fn encode(&self) -> [u8; 20] {
        let mut out = [0u8; 20];
        out[0..4].copy_from_slice(&self.magic_head.to_be_bytes());
        out[4..8].copy_from_slice(&self.conv.to_be_bytes());
        out[8..12].copy_from_slice(&self.token.to_be_bytes());
        out[12..16].copy_from_slice(&self.data.to_be_bytes());
        out[16..20].copy_from_slice(&self.magic_tail.to_be_bytes());
        out
    }

    /// Build a server accept response (`0x145`) for an incoming client connect (`0xFF`).
    pub fn accept(conv: u32, token: u32, enet: u32) -> Self {
        Self {
            magic_head: KCP_HANDSHAKE_ACCEPT,
            conv,
            token,
            data: enet,
            magic_tail: 0x1451_4545,
        }
    }
}

/// Single KCP v1 segment (24-byte header + payload).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KcpSegment {
    pub conv: u32,
    pub cmd: u8,
    pub frg: u8,
    pub wnd: u16,
    pub ts: u32,
    pub sn: u32,
    pub una: u32,
    pub data: Vec<u8>,
}

impl KcpSegment {
    /// Encode this segment in little-endian KCP v1 wire order (optionally using Genshin's 32-byte header with token).
    pub fn encode_with_token(&self, token: Option<u32>) -> Vec<u8> {
        let overhead = IKCP_OVERHEAD + if token.is_some() { 8 } else { 0 };
        let mut out = Vec::with_capacity(overhead + self.data.len());
        out.extend_from_slice(&self.conv.to_le_bytes());
        if let Some(tok) = token {
            out.extend_from_slice(&tok.to_le_bytes());
        }
        out.push(self.cmd);
        out.push(self.frg);
        out.extend_from_slice(&self.wnd.to_le_bytes());
        out.extend_from_slice(&self.ts.to_le_bytes());
        out.extend_from_slice(&self.sn.to_le_bytes());
        out.extend_from_slice(&self.una.to_le_bytes());
        out.extend_from_slice(&(self.data.len() as u32).to_le_bytes());
        if token.is_some() {
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        out.extend_from_slice(&self.data);
        out
    }

    /// Encode this segment in standard 24-byte KCP v1 wire order.
    pub fn encode(&self) -> Vec<u8> {
        self.encode_with_token(None)
    }

    /// Parse all KCP segments packed inside a single UDP datagram.
    pub fn decode_datagram(bytes: &[u8]) -> Result<Vec<Self>, ProtocolError> {
        Self::decode_datagram_with_token(bytes, false)
    }

    /// Parse all KCP segments packed inside a single UDP datagram (24-byte or 32-byte with token).
    pub fn decode_datagram_with_token(
        mut bytes: &[u8],
        has_token: bool,
    ) -> Result<Vec<Self>, ProtocolError> {
        let overhead = IKCP_OVERHEAD + if has_token { 8 } else { 0 };
        let off = if has_token { 4 } else { 0 };
        let mut segments = Vec::new();
        while !bytes.is_empty() {
            if bytes.len() < overhead {
                return Err(ProtocolError::InvalidFrame("truncated KCP segment header"));
            }
            let conv = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            let cmd = bytes[4 + off];
            let frg = bytes[5 + off];
            let wnd = u16::from_le_bytes([bytes[6 + off], bytes[7 + off]]);
            let ts = u32::from_le_bytes([
                bytes[8 + off],
                bytes[9 + off],
                bytes[10 + off],
                bytes[11 + off],
            ]);
            let sn = u32::from_le_bytes([
                bytes[12 + off],
                bytes[13 + off],
                bytes[14 + off],
                bytes[15 + off],
            ]);
            let una = u32::from_le_bytes([
                bytes[16 + off],
                bytes[17 + off],
                bytes[18 + off],
                bytes[19 + off],
            ]);
            let len = u32::from_le_bytes([
                bytes[20 + off],
                bytes[21 + off],
                bytes[22 + off],
                bytes[23 + off],
            ]) as usize;

            if bytes.len() < overhead + len {
                return Err(ProtocolError::InvalidFrame("truncated KCP segment payload"));
            }
            let data = bytes[overhead..overhead + len].to_vec();
            segments.push(Self {
                conv,
                cmd,
                frg,
                wnd,
                ts,
                sn,
                una,
                data,
            });
            bytes = &bytes[overhead + len..];
        }
        Ok(segments)
    }
}

#[derive(Debug, Clone)]
struct InFlightSegment {
    segment: KcpSegment,
    last_sent_ms: u32,
    rto_ms: u32,
}

/// Clean-room KCP v1 peer state handling ordering, fragmentation reassembly, ACKs, and RTO retransmission.
#[derive(Debug)]
pub struct KcpEndpoint {
    pub conv: u32,
    pub token: Option<u32>,
    pub rcv_nxt: u32,
    pub snd_nxt: u32,
    rcv_buf: BTreeMap<u32, KcpSegment>,
    snd_buf: BTreeMap<u32, InFlightSegment>,
    epoch: Instant,
}

impl KcpEndpoint {
    /// Create a new KCP endpoint for a negotiated conversation ID.
    pub fn new(conv: u32) -> Self {
        Self {
            conv,
            token: None,
            rcv_nxt: 0,
            snd_nxt: 0,
            rcv_buf: BTreeMap::new(),
            snd_buf: BTreeMap::new(),
            epoch: Instant::now(),
        }
    }

    fn now_ms(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }

    /// Ingest a raw UDP datagram, returning `(reassembled_messages, ack_datagrams_to_send)`.
    pub fn input(&mut self, datagram: &[u8]) -> Result<(Vec<Vec<u8>>, Vec<Vec<u8>>), ProtocolError> {
        let segments = KcpSegment::decode_datagram_with_token(datagram, self.token.is_some())?;
        let mut acks = Vec::new();
        let now = self.now_ms();

        for seg in segments {
            if seg.conv != self.conv {
                continue;
            }
            // Purge all in-flight segments cumulatively acknowledged by `una`.
            self.snd_buf.retain(|&sn, _| sn >= seg.una);

            match seg.cmd {
                IKCP_CMD_PUSH => {
                    if seg.sn >= self.rcv_nxt {
                        self.rcv_buf.entry(seg.sn).or_insert_with(|| seg.clone());
                    }
                    let ack = KcpSegment {
                        conv: self.conv,
                        cmd: IKCP_CMD_ACK,
                        frg: 0,
                        wnd: 512,
                        ts: seg.ts,
                        sn: seg.sn,
                        una: self.rcv_nxt,
                        data: Vec::new(),
                    };
                    acks.push(ack.encode_with_token(self.token));
                }
                IKCP_CMD_ACK => {
                    self.snd_buf.remove(&seg.sn);
                }
                IKCP_CMD_WASK => {
                    let wins = KcpSegment {
                        conv: self.conv,
                        cmd: IKCP_CMD_WINS,
                        frg: 0,
                        wnd: 512,
                        ts: now,
                        sn: 0,
                        una: self.rcv_nxt,
                        data: Vec::new(),
                    };
                    acks.push(wins.encode_with_token(self.token));
                }
                IKCP_CMD_WINS => {}
                _ => {}
            }
        }

        let messages = self.drain_reassembled();
        Ok((messages, acks))
    }

    fn drain_reassembled(&mut self) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        loop {
            let Some(first) = self.rcv_buf.get(&self.rcv_nxt) else {
                break;
            };
            let frag_count = usize::from(first.frg) + 1;
            let mut complete = true;
            for offset in 0..frag_count {
                if !self.rcv_buf.contains_key(&(self.rcv_nxt + offset as u32)) {
                    complete = false;
                    break;
                }
            }
            if !complete {
                break;
            }

            let mut msg = Vec::new();
            for _ in 0..frag_count {
                if let Some(seg) = self.rcv_buf.remove(&self.rcv_nxt) {
                    msg.extend_from_slice(&seg.data);
                    self.rcv_nxt += 1;
                }
            }
            out.push(msg);
        }
        out
    }

    /// Fragment an outgoing payload into one or more KCP `PUSH` datagrams and queue for ARQ retransmission.
    pub fn send_message(&mut self, payload: &[u8]) -> Vec<Vec<u8>> {
        let chunks: Vec<&[u8]> = if payload.is_empty() {
            vec![&[]]
        } else {
            payload.chunks(IKCP_MTU_PAYLOAD).collect()
        };
        let total = chunks.len();
        let mut datagrams = Vec::with_capacity(total);
        let now = self.now_ms();

        for (idx, chunk) in chunks.into_iter().enumerate() {
            let frg = (total - 1 - idx) as u8;
            let sn = self.snd_nxt;
            self.snd_nxt += 1;
            let seg = KcpSegment {
                conv: self.conv,
                cmd: IKCP_CMD_PUSH,
                frg,
                wnd: 512,
                ts: now,
                sn,
                una: self.rcv_nxt,
                data: chunk.to_vec(),
            };
            let encoded = seg.encode_with_token(self.token);
            self.snd_buf.insert(
                sn,
                InFlightSegment {
                    segment: seg,
                    last_sent_ms: now,
                    rto_ms: 120,
                },
            );
            datagrams.push(encoded);
        }
        datagrams
    }

    /// Collect unacknowledged segments whose RTO has expired so the UDP loop can retransmit them.
    pub fn collect_retransmissions(&mut self) -> Vec<Vec<u8>> {
        let now = self.now_ms();
        let una = self.rcv_nxt;
        let mut out = Vec::new();
        for entry in self.snd_buf.values_mut() {
            if now.wrapping_sub(entry.last_sent_ms) >= entry.rto_ms {
                entry.last_sent_ms = now;
                entry.rto_ms = (entry.rto_ms * 3 / 2).min(1500);
                entry.segment.ts = now;
                entry.segment.una = una;
                out.push(entry.segment.encode_with_token(self.token));
            }
        }
        out
    }
}

/// Decode an incoming encrypted wire frame using the active session key or dispatch key
/// (also checking a 4-byte offset for clients whose KCP transport prepends a 4-byte tag).
pub fn decode_encrypted_frame(
    raw: &[u8],
    use_session_key: bool,
    session_key: &[u8],
    dispatch_key: &[u8],
) -> Result<PacketFrame, ProtocolError> {
    let slices: [&[u8]; 2] = if raw.len() > 4 {
        [raw, &raw[4..]]
    } else {
        [raw, &[]]
    };

    for slice in slices {
        if slice.is_empty() {
            continue;
        }
        if use_session_key {
            let mut candidate = slice.to_vec();
            xor_crypt(&mut candidate, session_key);
            if let Ok(frame) = PacketFrame::decode(&candidate) {
                return Ok(frame);
            }
        }

        let mut dispatch_candidate = slice.to_vec();
        xor_crypt(&mut dispatch_candidate, dispatch_key);
        if let Ok(frame) = PacketFrame::decode(&dispatch_candidate) {
            return Ok(frame);
        }
    }

    // Plaintext fallback for synthetic tests.
    PacketFrame::decode(raw)
}

/// Encode and XOR-encrypt an outgoing frame using `dispatch_key` or `session_key`.
pub fn encode_encrypted_frame(
    frame: &PacketFrame,
    use_session_key: bool,
    session_key: &[u8],
    dispatch_key: &[u8],
) -> Result<Vec<u8>, ProtocolError> {
    let mut wire = frame.encode()?;
    if frame.uses_dispatch_xor() || !use_session_key {
        xor_crypt(&mut wire, dispatch_key);
    } else {
        xor_crypt(&mut wire, session_key);
    }
    Ok(wire)
}

/// Per-peer runtime state combining KCP transport, XOR key, and 4.0 / 7.2 session handlers.
struct PeerState {
    kcp: KcpEndpoint,
    session: SessionV40,
    session_v72: V72Session,
    use_v72: bool,
    session_key: [u8; 4096],
    use_session_key: bool,
}

impl PeerState {
    fn new(
        conv: u32,
        profile: CampaignProfile,
        store: Arc<Mutex<CampaignStore>>,
        spawns: Vec<SceneGroupSpawns>,
    ) -> Self {
        let session_v72 = V72Session::with_store(profile.clone(), Arc::clone(&store));
        let mut session = SessionV40::with_store(profile, store);
        session.group_spawns = spawns;
        let seed = session.secret_key_seed;
        let mut kcp = KcpEndpoint::new(conv);
        kcp.token = Some(0x1122_3344);
        Self {
            kcp,
            session,
            session_v72,
            use_v72: false,
            session_key: derive_session_xor_key(seed),
            use_session_key: false,
        }
    }
}

fn load_default_mondstadt_spawns() -> Vec<SceneGroupSpawns> {
    let mut candidates = vec![
        std::path::PathBuf::from("resources/Scripts/Scene/3"),
        std::path::PathBuf::from("Resources/Scripts/Scene/3"),
    ];
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        candidates.push(home.join(".local/share/teyvat-chronicle/resources/Scripts/Scene/3"));
        candidates.push(home.join(".local/share/teyvat-chronicle/v7.2/resources/Scripts/Scene/3"));
    }
    for dir in candidates {
        if dir.is_dir() {
            if let Ok(spawns) = teyvat_core::load_scene_groups_from_dir(&dir, &[], Some(24)) {
                return spawns;
            }
        }
    }
    Vec::new()
}

/// Bind and run the UDP/KCP listener, managing peer handshakes, KCP ARQ, XOR cipher,
/// 4.0 sessions, and multi-socket LAN co-op broadcast.
pub async fn serve_kcp_udp(
    bind_addr: SocketAddr,
    profile: CampaignProfile,
    store: Arc<Mutex<CampaignStore>>,
) -> Result<(), ProtocolError> {
    let socket = UdpSocket::bind(bind_addr).await?;
    let keys_dir = resolve_or_init_keys_dir();
    let dispatch_key = load_dispatch_xor_key(keys_dir.as_deref());
    let default_spawns = load_default_mondstadt_spawns();

    let mut buf = [0u8; 16384];
    let mut next_conv: u32 = 1;
    let mut peers: HashMap<SocketAddr, PeerState> = HashMap::new();
    let mut coop_room = CoopSession::new(profile.uid);
    let mut tick = tokio::time::interval(Duration::from_millis(25));

    loop {
        tokio::select! {
            recv_res = socket.recv_from(&mut buf) => {
                let (len, peer) = recv_res?;
                let data = &buf[..len];

                if let Some(hs) = KcpHandshake::decode(data) {
                    if hs.magic_head == KCP_HANDSHAKE_CONNECT {
                        let conv = next_conv;
                        next_conv = next_conv.wrapping_add(1).max(1);

                        let mut peer_profile = profile.clone();
                        if !peers.is_empty() {
                            let guest_uid = profile.uid + u64::from(conv);
                            if coop_room.join_guest(guest_uid, &profile.rules) {
                                peer_profile.uid = guest_uid;
                            }
                        }

                        eprintln!("[kcp] CONNECT from {peer} -> conv={conv}, uid={}", peer_profile.uid);
                        peers.insert(
                            peer,
                            PeerState::new(conv, peer_profile, Arc::clone(&store), default_spawns.clone()),
                        );
                        let reply = KcpHandshake::accept(conv, 0x1122_3344, hs.data).encode();
                        let _ = socket.send_to(&reply, peer).await;
                    } else if hs.magic_head == KCP_HANDSHAKE_DISCONNECT {
                        eprintln!("[kcp] DISCONNECT from {peer}");
                        if let Some(removed) = peers.remove(&peer) {
                            coop_room.leave_guest(removed.session.profile.uid);
                        }
                    }
                    continue;
                }

                let mut broadcast_frames: Vec<(SocketAddr, PacketFrame)> = Vec::new();

                if let Some(state) = peers.get_mut(&peer) {
                    match state.kcp.input(data) {
                        Err(err) => {
                            eprintln!(
                                "[kcp] input error from {peer} ({} bytes): {err} | head={:02x?}",
                                data.len(),
                                &data[..data.len().min(32)]
                            );
                        }
                        Ok((messages, acks)) => {
                        for ack in acks {
                            let _ = socket.send_to(&ack, peer).await;
                        }
                        for msg in messages {
                            let Ok(req_frame) = decode_encrypted_frame(
                                &msg,
                                state.use_session_key,
                                &state.session_key,
                                &dispatch_key,
                            ) else {
                                eprintln!(
                                    "[kcp] Failed to decode frame ({} bytes) from {peer} | head={:02x?} | tail={:02x?}",
                                    msg.len(),
                                    &msg[..msg.len().min(16)],
                                    &msg[msg.len().saturating_sub(16)..]
                                );
                                continue;
                            };

                            if !matches!(req_frame.cmd_id, cmd_v4_0::PING_REQ | cmd_v7_2::PING_REQ) {
                                eprintln!("[kcp] RX cmd_id={} ({} bytes) from {peer}", req_frame.cmd_id, req_frame.body.len());
                            }

                            if matches!(
                                req_frame.cmd_id,
                                cmd_v4_0::COMBAT_INVOCATIONS_NOTIFY
                                    | cmd_v4_0::UNION_CMD_NOTIFY
                                    | cmd_v7_2::COMBAT_INVOCATIONS_NOTIFY
                                    | cmd_v7_2::UNION_CMD_NOTIFY
                            ) {
                                broadcast_frames.push((peer, req_frame.clone()));
                            }

                            if req_frame.cmd_id == cmd_v7_2::GET_PLAYER_TOKEN_REQ {
                                state.use_v72 = true;
                            }

                            let responses = if state.use_v72 {
                                let (rsps, new_seed) = state.session_v72.handle_frame(&req_frame);
                                if let Some(seed) = new_seed {
                                    state.session_key = derive_session_xor_key(seed);
                                    state.use_session_key = true;
                                }
                                rsps
                            } else {
                                let rsps = state.session.handle_frame(&req_frame);
                                if req_frame.cmd_id == cmd_v4_0::GET_PLAYER_TOKEN_REQ {
                                    state.use_session_key = true;
                                }
                                rsps
                            };

                            for rsp in responses {
                                if !matches!(rsp.cmd_id, cmd_v4_0::PING_RSP | cmd_v7_2::PING_RSP) {
                                    eprintln!("[kcp] TX cmd_id={} ({} bytes) to {peer}", rsp.cmd_id, rsp.body.len());
                                }
                                if let Ok(wire) = encode_encrypted_frame(
                                    &rsp,
                                    state.use_session_key,
                                    &state.session_key,
                                    &dispatch_key,
                                ) {
                                    for dgram in state.kcp.send_message(&wire) {
                                        let _ = socket.send_to(&dgram, peer).await;
                                    }
                                }
                            }
                        }
                        }
                    }
                }

                for (sender_addr, frame) in broadcast_frames {
                    for (other_addr, other_state) in peers.iter_mut() {
                        if *other_addr == sender_addr {
                            continue;
                        }
                        if let Ok(wire) = encode_encrypted_frame(
                            &frame,
                            other_state.use_session_key,
                            &other_state.session_key,
                            &dispatch_key,
                        ) {
                            for dgram in other_state.kcp.send_message(&wire) {
                                let _ = socket.send_to(&dgram, *other_addr).await;
                            }
                        }
                    }
                }
            }
            _ = tick.tick() => {
                let pending_cmds: Vec<String> = crate::PENDING_ADMIN_CMDS
                    .lock()
                    .map(|mut q| std::mem::take(&mut *q))
                    .unwrap_or_default();
                for (peer_addr, state) in peers.iter_mut() {
                    if state.use_v72 && !pending_cmds.is_empty() {
                        for cmd in &pending_cmds {
                            let mut body = Vec::with_capacity(cmd.len() + 12);
                            crate::v4_0::wire::push_varint_field(&mut body, 6, 99);
                            crate::v4_0::wire::push_bytes_field(&mut body, 5, cmd.as_bytes());
                            let req = PacketFrame::with_seq(
                                crate::packet::cmd_v7_2::PRIVATE_CHAT_REQ,
                                7,
                                0,
                                body,
                            );
                            let (rsps, _) = state.session_v72.handle_frame(&req);
                            for rsp in rsps {
                                if let Ok(wire) = encode_encrypted_frame(
                                    &rsp,
                                    state.use_session_key,
                                    &state.session_key,
                                    &dispatch_key,
                                ) {
                                    for dgram in state.kcp.send_message(&wire) {
                                        let _ = socket.send_to(&dgram, *peer_addr).await;
                                    }
                                }
                            }
                        }
                    }
                    for dgram in state.kcp.collect_retransmissions() {
                        let _ = socket.send_to(&dgram, *peer_addr).await;
                    }
                }
            }
        }
    }
}
