pub mod crypto;
pub mod http;
pub mod kcp;
pub mod packet;
pub mod tls;
pub mod v4_0;
pub mod v7_2;
pub mod v7_2_combat;
pub mod v7_2_inventory;
pub mod v7_2_opcodes;
pub mod v7_2_world;

use thiserror::Error;

/// Queue of admin commands submitted via the local HTTP overlay console (`/chronicle/cmd`).
pub static PENDING_ADMIN_CMDS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Compact nearby world object entry published by the object-oriented runtime for `/chronicle/state`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct NearbyObjectSnapshot {
    pub id: String,
    pub kind: String,
    pub config_id: u32,
    pub group_id: u32,
    pub pos: [f32; 3],
    pub triggered: bool,
}

/// Live object-oriented world snapshot published for `/chronicle/state`.
#[derive(Clone, Debug, serde::Serialize)]
pub struct LiveWorldSnapshot {
    pub uid: u32,
    pub scene_id: u32,
    pub pos: [f32; 3],
    pub nearby: Vec<NearbyObjectSnapshot>,
    pub recent_rx: Vec<u16>,
    #[serde(default)]
    pub combat_telemetry: Vec<String>,
    pub active_quest: Option<String>,
    pub in_locked_dialogue: bool,
}

/// Live world state updated on `UnionCmdNotify` movement ticks and queried via `/chronicle/state`.
pub static LIVE_WORLD_STATE: std::sync::Mutex<Option<LiveWorldSnapshot>> =
    std::sync::Mutex::new(None);

/// Target client version supported by a protocol adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl ClientVersion {
    /// Initial target version: 4.0.0 / REL4.0.1 (Fontaine introduction).
    pub const TARGET_4_0: Self = Self {
        major: 4,
        minor: 0,
        patch: 0,
    };

    /// Modern target version: 7.2.0.
    pub const TARGET_7_2: Self = Self {
        major: 7,
        minor: 2,
        patch: 0,
    };
}

/// Errors produced by network/protocol adapters.
#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("unsupported command id: {0}")]
    UnsupportedCmd(u16),
    #[error("invalid packet frame: {0}")]
    InvalidFrame(&'static str),
    #[error("packet frame too large: {0}")]
    FrameTooLarge(&'static str),
    #[error("tls error: {0}")]
    Tls(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

/// Version-isolated protocol adapter boundary.
pub trait ProtocolAdapter: Send + Sync {
    /// Exact client version handled by this adapter.
    fn target_version(&self) -> ClientVersion;

    /// Permanent project invariant: Miliastra packets are never supported.
    fn miliastra_enabled(&self) -> bool {
        false
    }
}

/// Protocol adapter for the 4.0.x client.
pub struct AdapterV40;

impl ProtocolAdapter for AdapterV40 {
    fn target_version(&self) -> ClientVersion {
        ClientVersion::TARGET_4_0
    }
}

/// Protocol adapter for the 7.2.x client (Miliastra permanently disabled).
pub struct AdapterV72;

impl ProtocolAdapter for AdapterV72 {
    fn target_version(&self) -> ClientVersion {
        ClientVersion::TARGET_7_2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{route_dispatch_request, HttpDispatchConfig};
    use crate::kcp::{KcpHandshake, KCP_HANDSHAKE_ACCEPT, KCP_HANDSHAKE_CONNECT};
    use crate::packet::{cmd_v4_0, xor_crypt, PacketFrame};

    #[test]
    fn v40_adapter_targets_4_0_and_disables_miliastra() {
        let adapter = AdapterV40;
        assert_eq!(adapter.target_version(), ClientVersion::TARGET_4_0);
        assert!(!adapter.miliastra_enabled());
    }

    #[test]
    fn v72_adapter_targets_7_2_and_disables_miliastra() {
        let adapter = AdapterV72;
        assert_eq!(adapter.target_version(), ClientVersion::TARGET_7_2);
        assert!(!adapter.miliastra_enabled());
    }

    #[test]
    fn packet_frame_roundtrip_and_xor() {
        let frame = PacketFrame {
            cmd_id: cmd_v4_0::GET_PLAYER_TOKEN_REQ,
            header: vec![1, 2, 3],
            body: vec![10, 20, 30, 40],
        };
        let mut wire = frame.encode().expect("encode frame");
        let key = [0xAA, 0x55, 0x13, 0x37];
        xor_crypt(&mut wire, &key);
        xor_crypt(&mut wire, &key);
        let decoded = PacketFrame::decode(&wire).expect("decode frame");
        assert_eq!(decoded, frame);
    }

    #[test]
    fn http_dispatch_routes_login_and_region() {
        let cfg = HttpDispatchConfig::default();
        let (status, region_list) = route_dispatch_request("/query_region_list?version=4.0", &cfg);
        assert_eq!(status, 200);
        assert!(!region_list.is_empty());

        let (status, cur_region) =
            route_dispatch_request("/query_cur_region/local_chronicle", &cfg);
        assert_eq!(status, 200);
        assert!(!cur_region.is_empty());

        let (status, login) =
            route_dispatch_request("/hk4e_global/mdk/shield/api/login", &cfg);
        assert_eq!(status, 200);
        assert!(login.contains("local-chronicle-token"));
    }

    #[test]
    fn kcp_handshake_roundtrip() {
        let req = KcpHandshake {
            magic_head: KCP_HANDSHAKE_CONNECT,
            conv: 0,
            token: 0,
            data: 12345,
            magic_tail: 0xFFFF_FFFF,
        };
        let encoded = req.encode();
        let decoded = KcpHandshake::decode(&encoded).expect("decode handshake");
        assert_eq!(decoded, req);

        let rsp = KcpHandshake::accept(1, 0x1122_3344, req.data);
        assert_eq!(rsp.magic_head, KCP_HANDSHAKE_ACCEPT);
        assert_eq!(rsp.conv, 1);
    }

    #[test]
    fn v40_session_completes_login_and_scene_sequence() {
        let profile = teyvat_core::CampaignProfile {
            id: 1,
            uid: 100_000_001,
            player_name: "Traveler".to_string(),
            phase: teyvat_core::TimelinePhase::launch_1_0(),
            rules: teyvat_core::GameRules::default(),
        };
        let mut session = v4_0::SessionV40::new(profile);

        let token_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::GET_PLAYER_TOKEN_REQ,
            header: vec![],
            body: vec![],
        });
        assert_eq!(token_rsp.len(), 1);
        assert_eq!(token_rsp[0].cmd_id, cmd_v4_0::GET_PLAYER_TOKEN_RSP);

        let login_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::PLAYER_LOGIN_REQ,
            header: vec![],
            body: vec![],
        });
        assert!(session.logged_in);
        assert_eq!(login_rsp.len(), 7);
        assert_eq!(login_rsp[0].cmd_id, cmd_v4_0::PLAYER_DATA_NOTIFY);
        assert_eq!(login_rsp[1].cmd_id, cmd_v4_0::OPEN_STATE_UPDATE_NOTIFY);
        assert_eq!(login_rsp[2].cmd_id, cmd_v4_0::STORE_WEIGHT_LIMIT_NOTIFY);
        assert_eq!(login_rsp[3].cmd_id, cmd_v4_0::PLAYER_STORE_NOTIFY);
        assert_eq!(login_rsp[4].cmd_id, cmd_v4_0::AVATAR_DATA_NOTIFY);
        assert_eq!(login_rsp[5].cmd_id, cmd_v4_0::PLAYER_ENTER_SCENE_NOTIFY);
        assert_eq!(login_rsp[6].cmd_id, cmd_v4_0::PLAYER_LOGIN_RSP);

        let gacha_info = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::GET_GACHA_INFO_REQ,
            header: vec![],
            body: vec![],
        });
        assert_eq!(gacha_info[0].cmd_id, cmd_v4_0::GET_GACHA_INFO_RSP);
        assert!(!gacha_info[0].body.is_empty());

        let ready_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::ENTER_SCENE_READY_REQ,
            header: vec![],
            body: vec![],
        });
        assert_eq!(ready_rsp.len(), 2);
        assert_eq!(ready_rsp[0].cmd_id, cmd_v4_0::ENTER_SCENE_PEER_NOTIFY);
        assert_eq!(ready_rsp[1].cmd_id, cmd_v4_0::ENTER_SCENE_READY_RSP);

        let init_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::SCENE_INIT_FINISH_REQ,
            header: vec![],
            body: vec![],
        });
        assert_eq!(init_rsp.len(), 8);
        assert_eq!(
            init_rsp.last().unwrap().cmd_id,
            cmd_v4_0::SCENE_INIT_FINISH_RSP
        );

        let done_empty = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::ENTER_SCENE_DONE_REQ,
            header: vec![],
            body: vec![],
        });
        assert_eq!(done_empty.len(), 2);
        assert_eq!(done_empty[0].cmd_id, cmd_v4_0::SCENE_ENTITY_APPEAR_NOTIFY);
        assert_eq!(done_empty[1].cmd_id, cmd_v4_0::ENTER_SCENE_DONE_RSP);

        // Also test spawning group monsters & gadgets into SceneEntityAppearNotify
        let empty_len = done_empty[0].body.len();
        session.group_spawns.push(teyvat_core::parse_group_lua(
            "local base_info = { group_id = 133001002 }\n\
             monsters = {\n\
               { config_id = 1, monster_id = 21010101, pos = { x = 2740.0, y = 194.0, z = -1710.0 }, level = 15 }\n\
             }\n\
             gadgets = {\n\
               { config_id = 2, gadget_id = 70211101, pos = { x = 2745.0, y = 194.0, z = -1715.0 }, level = 1 }\n\
             }\n",
        ));
        let done_with_spawns = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::ENTER_SCENE_DONE_REQ,
            header: vec![],
            body: vec![],
        });
        assert!(done_with_spawns[0].body.len() > empty_len);

        // PlayerSetPauseReq pauses solo session, but refuses pause when Co-op has >1 player
        let mut pause_req = Vec::new();
        v4_0::wire::push_varint_field(&mut pause_req, 11, 1);
        let pause_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::PLAYER_SET_PAUSE_REQ,
            header: vec![],
            body: pause_req.clone(),
        });
        assert_eq!(pause_rsp[0].cmd_id, cmd_v4_0::PLAYER_SET_PAUSE_RSP);
        assert!(session.is_paused);

        session
            .coop
            .join_guest(100_000_002, &teyvat_core::GameRules::default());
        session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::PLAYER_SET_PAUSE_REQ,
            header: vec![],
            body: pause_req,
        });
        assert!(!session.is_paused);
    }

    #[test]
    fn kcp_endpoint_fragments_and_reassembles_out_of_order() {
        let mut sender = kcp::KcpEndpoint::new(7);
        let mut receiver = kcp::KcpEndpoint::new(7);

        let payload = vec![0xAB; 2500];
        let datagrams = sender.send_message(&payload);
        assert_eq!(datagrams.len(), 3);

        // Deliver out of order: fragment 1, fragment 2, then fragment 0
        let (m1, ack1) = receiver.input(&datagrams[1]).expect("frag 1");
        assert!(m1.is_empty());
        assert_eq!(ack1.len(), 1);

        let (m2, ack2) = receiver.input(&datagrams[2]).expect("frag 2");
        assert!(m2.is_empty());
        assert_eq!(ack2.len(), 1);

        let (m0, ack0) = receiver.input(&datagrams[0]).expect("frag 0");
        assert_eq!(ack0.len(), 1);
        assert_eq!(m0.len(), 1);
        assert_eq!(m0[0], payload);
    }

    #[test]
    fn mt19937_derives_deterministic_4096_byte_xor_key() {
        let key_a = crypto::derive_session_xor_key(0x1234_5678_9ABC_DEF0);
        let key_b = crypto::derive_session_xor_key(0x1234_5678_9ABC_DEF0);
        let key_c = crypto::derive_session_xor_key(0x1234_5678_9ABC_DEF1);
        assert_eq!(key_a, key_b);
        assert_ne!(key_a, key_c);
        assert_ne!(key_a, [0u8; 4096]);
    }

    #[test]
    fn builds_local_tls_ca_and_acceptor() {
        let ctx = tls::build_local_tls_context().expect("build local tls");
        assert!(ctx.ca_cert_pem.contains("BEGIN CERTIFICATE"));
    }

    #[test]
    fn v40_session_gates_scene_teleport_handles_gadget_and_gacha() {
        let profile = teyvat_core::CampaignProfile {
            id: 1,
            uid: 100_000_001,
            player_name: "Traveler".to_string(),
            phase: teyvat_core::TimelinePhase::launch_1_0(),
            rules: teyvat_core::GameRules::default(),
        };
        let mut session = v4_0::SessionV40::new(profile);

        // Enkanomiya (scene_id = 5) is locked in 1.0
        let mut req_locked = Vec::new();
        v4_0::wire::push_varint_field(&mut req_locked, 4, 5);
        v4_0::wire::push_varint_field(&mut req_locked, 12, 10);
        let rsp_locked = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::SCENE_TRANS_TO_POINT_REQ,
            header: vec![],
            body: req_locked,
        });
        assert_eq!(rsp_locked[0].cmd_id, cmd_v4_0::SCENE_TRANS_TO_POINT_RSP);
        let fields_locked = v4_0::wire::read_varint_fields(&rsp_locked[0].body);
        assert_ne!(
            fields_locked.iter().find(|(f, _)| *f == 2).unwrap().1,
            0
        );

        // GadgetInteractReq -> GadgetInteractRsp retcode 0
        let mut gadget_req = Vec::new();
        v4_0::wire::push_varint_field(&mut gadget_req, 6, 70210101);
        v4_0::wire::push_varint_field(&mut gadget_req, 11, 5001);
        let gadget_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::GADGET_INTERACT_REQ,
            header: vec![],
            body: gadget_req,
        });
        assert_eq!(gadget_rsp[0].cmd_id, cmd_v4_0::GADGET_INTERACT_RSP);

        // DoGachaReq -> DoGachaRsp retcode 0
        let mut gacha_req = Vec::new();
        v4_0::wire::push_varint_field(&mut gacha_req, 3, 301);
        v4_0::wire::push_varint_field(&mut gacha_req, 5, 1001);
        v4_0::wire::push_varint_field(&mut gacha_req, 8, 10);
        let gacha_rsp = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::DO_GACHA_REQ,
            header: vec![],
            body: gacha_req,
        });
        assert_eq!(gacha_rsp[0].cmd_id, cmd_v4_0::DO_GACHA_RSP);
    }

    #[test]
    fn v40_session_persists_chest_and_gacha_to_sqlite_wal() {
        let tmp = std::env::temp_dir().join("teyvat_session_store_test.db");
        let _ = std::fs::remove_file(&tmp);

        let store = teyvat_core::CampaignStore::open(&tmp).expect("open store");
        let profile = store.create_campaign("Lumine").expect("create campaign");
        let store_arc = std::sync::Arc::new(std::sync::Mutex::new(store));

        let mut session = v4_0::SessionV40::with_store(profile.clone(), std::sync::Arc::clone(&store_arc));

        let mut gadget_req = Vec::new();
        v4_0::wire::push_varint_field(&mut gadget_req, 6, 70210101);
        v4_0::wire::push_varint_field(&mut gadget_req, 11, 5001);
        session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::GADGET_INTERACT_REQ,
            header: vec![],
            body: gadget_req,
        });

        let mut gacha_req = Vec::new();
        v4_0::wire::push_varint_field(&mut gacha_req, 3, 301);
        v4_0::wire::push_varint_field(&mut gacha_req, 5, 1001);
        v4_0::wire::push_varint_field(&mut gacha_req, 8, 10);
        session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::DO_GACHA_REQ,
            header: vec![],
            body: gacha_req,
        });

        let guard = store_arc.lock().expect("lock store");
        assert_eq!(guard.list_world_states(profile.id).unwrap().len(), 1);
        assert_eq!(guard.list_inventory_items(profile.id).unwrap().len(), 1);
        assert_eq!(guard.list_gacha_history(profile.id).unwrap().len(), 10);
        drop(guard);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn e2e_kcp_dispatch_xor_rsa_seed_ping_and_chat_commands() {
        use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
        use rsa::pkcs1v15::{Pkcs1v15Encrypt, VerifyingKey};
        use rsa::pkcs8::DecodePrivateKey;
        use rsa::signature::Verifier;
        use rsa::{RsaPrivateKey, RsaPublicKey};
        use sha2::Sha256;

        let tmp = std::env::temp_dir().join("teyvat_e2e_vertical_slice.db");
        let _ = std::fs::remove_file(&tmp);
        let store = teyvat_core::CampaignStore::open(&tmp).expect("open store");
        let profile = store.create_campaign("Aether").expect("create campaign");
        store
            .upsert_quest(
                profile.id,
                &teyvat_core::QuestRecord {
                    quest_id: 35102,
                    main_quest_id: 351,
                    state: 2,
                    progress_json: "{}".to_string(),
                },
            )
            .expect("insert active quest");
        let store_arc = std::sync::Arc::new(std::sync::Mutex::new(store));

        let keys_dir = crypto::resolve_or_init_keys_dir().expect("keys dir");
        let dispatch_key = crypto::load_dispatch_xor_key(Some(&keys_dir));

        let sign_der = std::fs::read(keys_dir.join("SigningKey.der")).expect("SigningKey.der");
        let srv_priv = RsaPrivateKey::from_pkcs8_der(&sign_der).expect("parse SigningKey.der");
        let srv_pub = RsaPublicKey::from(&srv_priv);

        // Build client_rand_key encrypted with server's public key
        let client_seed: u64 = 0xCAFE_BABE_1234_5678;
        let mut rng = rand_08::thread_rng();
        let enc_client_seed = srv_pub
            .encrypt(&mut rng, Pkcs1v15Encrypt, &client_seed.to_be_bytes())
            .expect("rsa encrypt client_seed");

        let mut token_req_body = Vec::new();
        v4_0::wire::push_varint_field(&mut token_req_body, 407, 5); // key_id = 5
        v4_0::wire::push_bytes_field(
            &mut token_req_body,
            355,
            BASE64.encode(enc_client_seed).as_bytes(),
        );

        let token_req_frame = PacketFrame::with_seq(cmd_v4_0::GET_PLAYER_TOKEN_REQ, 1, 1000, token_req_body);
        let encrypted_req =
            kcp::encode_encrypted_frame(&token_req_frame, false, &[0u8; 4096], &dispatch_key)
                .expect("encrypt token req with dispatch key");

        // Server decodes pre-session packet using dispatch_key
        let mut session = v4_0::SessionV40::with_store(profile.clone(), std::sync::Arc::clone(&store_arc));
        session.keys_dir = Some(keys_dir.clone());
        let session_key = crypto::derive_session_xor_key(session.secret_key_seed);

        let decoded_req =
            kcp::decode_encrypted_frame(&encrypted_req, false, &session_key, &dispatch_key)
                .expect("server decode token req");
        assert_eq!(decoded_req.cmd_id, cmd_v4_0::GET_PLAYER_TOKEN_REQ);
        assert_eq!(decoded_req.client_sequence_id(), 1);

        let token_rsps = session.handle_frame(&decoded_req);
        assert_eq!(token_rsps.len(), 1);
        assert!(token_rsps[0].uses_dispatch_xor());

        // Verify server_rand_key (517) & RSA signature (394) in GetPlayerTokenRsp
        let bfields = v4_0::wire::read_bytes_fields(&token_rsps[0].body);
        let srv_rand_b64 = bfields
            .iter()
            .find(|(f, _)| *f == 517)
            .expect("server_rand_key present");
        let sig_b64 = bfields
            .iter()
            .find(|(f, _)| *f == 394)
            .expect("sign present");
        let sig_bytes = BASE64
            .decode(std::str::from_utf8(&sig_b64.1).unwrap())
            .expect("sig b64");
        let signature = rsa::pkcs1v15::Signature::try_from(sig_bytes.as_slice()).expect("sig");
        let verifying_key = VerifyingKey::<Sha256>::new(srv_pub);
        let expected_xored = (session.secret_key_seed ^ client_seed).to_be_bytes();
        verifying_key
            .verify(&expected_xored, &signature)
            .expect("RSA signature valid");
        assert!(!srv_rand_b64.1.is_empty());

        // Verify PingReq -> PingRsp encrypted with session_key
        let mut ping_body = Vec::new();
        v4_0::wire::push_varint_field(&mut ping_body, 2, 123_456);
        v4_0::wire::push_varint_field(&mut ping_body, 10, 7);
        let ping_req = PacketFrame::with_seq(cmd_v4_0::PING_REQ, 9, 2000, ping_body);
        let enc_ping = kcp::encode_encrypted_frame(&ping_req, true, &session_key, &dispatch_key)
            .expect("enc ping");
        let dec_ping = kcp::decode_encrypted_frame(&enc_ping, true, &session_key, &dispatch_key)
            .expect("dec ping");
        let ping_rsp = session.handle_frame(&dec_ping);
        assert_eq!(ping_rsp[0].cmd_id, cmd_v4_0::PING_RSP);
        assert_eq!(ping_rsp[0].client_sequence_id(), 9);

        // Verify in-game chat commands `/skip` and `/era`
        let mut skip_chat = Vec::new();
        v4_0::wire::push_varint_field(&mut skip_chat, 5, 99);
        v4_0::wire::push_bytes_field(&mut skip_chat, 12, b"/skip");
        let chat_rsps = session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::PRIVATE_CHAT_REQ,
            header: vec![],
            body: skip_chat,
        });
        assert_eq!(chat_rsps.len(), 3);
        assert_eq!(chat_rsps[0].cmd_id, cmd_v4_0::PRIVATE_CHAT_RSP);
        assert_eq!(chat_rsps[2].cmd_id, cmd_v4_0::PRIVATE_CHAT_NOTIFY);

        let mut era_chat = Vec::new();
        v4_0::wire::push_varint_field(&mut era_chat, 5, 99);
        v4_0::wire::push_bytes_field(&mut era_chat, 12, b"/era");
        session.handle_frame(&PacketFrame {
            cmd_id: cmd_v4_0::PRIVATE_CHAT_REQ,
            header: vec![],
            body: era_chat,
        });
        assert_eq!(session.profile.phase.major, 1);
        assert_eq!(session.profile.phase.minor, 1);

        let _ = std::fs::remove_file(&tmp);
    }
}
