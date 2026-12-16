use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rsa::pkcs1v15::{Pkcs1v15Encrypt, SigningKey};
use rsa::pkcs8::{DecodePrivateKey, DecodePublicKey};
use rsa::signature::{SignatureEncoding, Signer};
use rsa::{RsaPrivateKey, RsaPublicKey};
use serde_json::json;
use sha2::Sha256;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::packet::xor_crypt;
use crate::tls::build_local_tls_context;
use crate::v4_0::wire;
use crate::ProtocolError;

/// Configuration for the local HTTP dispatch and login server.
#[derive(Debug, Clone)]
pub struct HttpDispatchConfig {
    pub bind_addr: SocketAddr,
    pub game_server_ip: String,
    pub game_server_port: u16,
    pub player_name: String,
    pub uid: u64,
    /// Optional local directory containing `dispatchKey.bin`, `dispatchSeed.bin`, `SigningKey.der`, `game_keys/`.
    pub keys_dir: Option<PathBuf>,
}

impl Default for HttpDispatchConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::from(([127, 0, 0, 1], 44300)),
            game_server_ip: "127.0.0.1".to_string(),
            game_server_port: 22102,
            player_name: "Traveler".to_string(),
            uid: 100_000_001,
            keys_dir: crate::crypto::resolve_or_init_keys_dir(),
        }
    }
}

fn encrypt_and_sign_region(
    region_bytes: &[u8],
    key_id: &str,
    keys_dir: &PathBuf,
) -> Option<String> {
    let pub_der = fs::read(keys_dir.join("game_keys").join(format!("{key_id}_Pub.der"))).ok()?;
    let sign_der = fs::read(keys_dir.join("SigningKey.der")).ok()?;

    let pub_key = RsaPublicKey::from_public_key_der(&pub_der).ok()?;
    let priv_key = RsaPrivateKey::from_pkcs8_der(&sign_der).ok()?;

    let mut rng = rand_08::thread_rng();
    let chunk_size = 256 - 11;
    let mut encrypted = Vec::new();
    for chunk in region_bytes.chunks(chunk_size) {
        let enc = pub_key.encrypt(&mut rng, Pkcs1v15Encrypt, chunk).ok()?;
        encrypted.extend_from_slice(&enc);
    }

    let signing_key = SigningKey::<Sha256>::new(priv_key);
    let signature = signing_key.sign(region_bytes);

    Some(
        json!({
            "content": BASE64.encode(encrypted),
            "sign": BASE64.encode(signature.to_bytes()),
        })
        .to_string(),
    )
}

fn extract_query_param<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    let query = path.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v);
            }
        }
    }
    None
}

/// Route a local HTTP dispatch/account request and return `(status_code, response_body)`.
pub fn route_dispatch_request(path: &str, cfg: &HttpDispatchConfig) -> (u16, String) {
    let clean_path = path.split('?').next().unwrap_or(path);

    match clean_path {
        "/query_security_file" => {
            let body = cfg
                .keys_dir
                .as_ref()
                .and_then(|d| std::fs::read_to_string(d.join("query_security_file.txt")).ok())
                .unwrap_or_default();
            (200, body)
        }
        "/query_region_list" => {
            // QueryRegionListHttpRsp { retcode=1, region_list=2, client_secret_key=5, client_custom_config_encrypted=6, enable_login_pc=7 }
            let mut region_simple = Vec::new();
            wire::push_bytes_field(&mut region_simple, 1, b"local_chronicle");
            wire::push_bytes_field(&mut region_simple, 2, b"Teyvat Chronicle");
            wire::push_bytes_field(&mut region_simple, 3, b"DEV_PUBLIC");
            let dispatch_url =
                "https://dispatchosglobal.yuanshen.com/query_cur_region/local_chronicle";
            wire::push_bytes_field(&mut region_simple, 4, dispatch_url.as_bytes());

            let mut rsp = Vec::new();
            wire::push_varint_field(&mut rsp, 1, 0); // retcode = 0
            wire::push_bytes_field(&mut rsp, 2, &region_simple);

            if let Some(keys_dir) = &cfg.keys_dir {
                if let (Ok(seed), Ok(key)) = (
                    fs::read(keys_dir.join("dispatchSeed.bin")),
                    fs::read(keys_dir.join("dispatchKey.bin")),
                ) {
                    wire::push_bytes_field(&mut rsp, 5, &seed);
                    let mut custom_cfg = json!({
                        "sdkenv": "2",
                        "checkdevice": "false",
                        "loadPatch": "false",
                        "showexception": "false",
                        "regionConfig": "pm|fk|add",
                        "downloadMode": "0",
                        "codeSwitch": [3628],
                        "coverSwitch": [40]
                    })
                    .to_string()
                    .into_bytes();
                    xor_crypt(&mut custom_cfg, &key);
                    wire::push_bytes_field(&mut rsp, 6, &custom_cfg);
                }
            }

            wire::push_varint_field(&mut rsp, 7, 1); // enable_login_pc = true
            (200, BASE64.encode(rsp))
        }
        p if p.starts_with("/query_cur_region/") => {
            // QueryCurrRegionHttpRsp { retcode=1, region_info=3, client_secret_key=11 }
            let mut region_info = Vec::new();
            wire::push_bytes_field(&mut region_info, 1, cfg.game_server_ip.as_bytes());
            wire::push_varint_field(&mut region_info, 2, u64::from(cfg.game_server_port));

            let mut rsp = Vec::new();
            wire::push_varint_field(&mut rsp, 1, 0); // retcode = 0
            wire::push_bytes_field(&mut rsp, 3, &region_info);

            if let Some(keys_dir) = &cfg.keys_dir {
                if let Ok(seed) = fs::read(keys_dir.join("dispatchSeed.bin")) {
                    wire::push_bytes_field(&mut rsp, 11, &seed);
                }
                if let (Some(key_id), true) = (
                    extract_query_param(path, "key_id"),
                    extract_query_param(path, "dispatchSeed").is_some(),
                ) {
                    if let Some(signed_json) = encrypt_and_sign_region(&rsp, key_id, keys_dir) {
                        eprintln!("[http] query_cur_region: encrypted & signed with key_id={key_id}");
                        return (200, signed_json);
                    }
                    eprintln!("[http] query_cur_region: WARNING encrypt_and_sign_region failed for key_id={key_id}!");
                }
            } else {
                eprintln!("[http] query_cur_region: WARNING keys_dir is None!");
            }

            (
                200,
                json!({
                    "content": BASE64.encode(rsp),
                    "sign": "dGV5dmF0LWNocm9uaWNsZS1kZXY="
                })
                .to_string(),
            )
        }
        "/hk4e_global/mdk/shield/api/login"
        | "/hk4e_global/mdk/shield/api/verify"
        | "/hk4e_cn/mdk/shield/api/login"
        | "/hk4e_cn/mdk/shield/api/verify" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "account": {
                        "uid": cfg.uid.to_string(),
                        "name": cfg.player_name,
                        "email": "",
                        "mobile": "",
                        "is_email_verify": "0",
                        "realname": "",
                        "identity_card": "",
                        "token": "local-chronicle-token",
                        "safe_mobile": "",
                        "facebook_name": "",
                        "twitter_name": "",
                        "game_center_name": "",
                        "google_name": "",
                        "apple_name": "",
                        "sony_name": "",
                        "tap_name": "",
                        "country": "US",
                        "reactivate_ticket": "",
                        "area_code": "**",
                        "device_grant_ticket": ""
                    },
                    "device_grant_required": false,
                    "realname_operation": "NONE",
                    "realperson_required": false,
                    "safe_mobile_required": false
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/combo/granter/login/v2/login"
        | "/hk4e_cn/combo/granter/login/v2/login" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "account_type": 1,
                    "heartbeat": false,
                    "combo_id": cfg.uid.to_string(),
                    "combo_token": "local-combo-token",
                    "open_id": cfg.uid.to_string(),
                    "data": "{\"guest\":false}",
                    "fatigue_remind": null
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/mdk/shield/api/loadConfig" | "/hk4e_cn/mdk/shield/api/loadConfig" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "id": 6,
                    "game_key": "hk4e_global",
                    "client": "PC",
                    "identity": "I_IDENTITY",
                    "guest": false,
                    "ignore_versions": "",
                    "scene": "S_NORMAL",
                    "name": "Teyvat Chronicle",
                    "disable_regist": false,
                    "enable_email_captcha": false,
                    "thirdparty": ["fb", "tw"],
                    "disable_mmt": false,
                    "server_guest": false,
                    "thirdparty_ignore": { "tw": "", "fb": "" },
                    "enable_ps_bind_account": false,
                    "thirdparty_login_configs": {
                        "tw": { "token_type": "TK_GAME_TOKEN", "game_token_expires_in": 604800 },
                        "fb": { "token_type": "TK_GAME_TOKEN", "game_token_expires_in": 604800 }
                    }
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/combo/granter/api/getConfig" | "/hk4e_cn/combo/granter/api/getConfig" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "protocol": true,
                    "qr_enabled": false,
                    "log_level": "INFO",
                    "announce_url": "https://webstatic-sea.hoyoverse.com/hk4e/announcement/index.html?sdk_presentation_style=fullscreen&sdk_screen_transparent=true&game_biz=hk4e_global&auth_appid=announcement&game=hk4e#/",
                    "push_alias_type": 2,
                    "disable_ysdk_guard": false,
                    "enable_announce_pic_popup": true
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/combo/granter/api/compareProtocolVersion"
        | "/hk4e_cn/combo/granter/api/compareProtocolVersion" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "modified": true,
                    "protocol": {
                        "id": 0,
                        "app_id": 4,
                        "language": "en",
                        "user_proto": "",
                        "priv_proto": "",
                        "major": 7,
                        "minimum": 0,
                        "create_time": "0",
                        "teenager_proto": "",
                        "third_proto": ""
                    }
                }
            });
            (200, body.to_string())
        }
        "/combo/box/api/config/sdk/combo" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "vals": {
                        "disable_email_bind_skip": "false",
                        "email_bind_remind_interval": "7",
                        "email_bind_remind": "false"
                    }
                }
            });
            (200, body.to_string())
        }
        "/data_abtest_api/config/experiment/list" => {
            let body = json!({
                "retcode": 0,
                "success": true,
                "message": "",
                "data": [{
                    "code": 1000,
                    "type": 2,
                    "config_id": "14",
                    "period_id": "6036_99",
                    "version": "1",
                    "configs": { "cardType": "old" }
                }]
            });
            (200, body.to_string())
        }
        "/account/risky/api/check" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": { "id": "none", "action": "ACTION_NONE", "geetest": null }
            });
            (200, body.to_string())
        }
        "/hk4e_global/account/ma-passport/api/getConfig"
        | "/hk4e_cn/account/ma-passport/api/getConfig" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "support_reactivate_account": false,
                    "enable_ps_bind_account": false,
                    "login_mode": "account_login",
                    "guest_mode": "close",
                    "realperson_mode": "none",
                    "safeguard_type": "none",
                    "apple_login_enabled": false,
                    "facebook_login_enabled": false,
                    "google_login_enabled": false,
                    "twitter_login_enabled": false
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/account/ma-passport/api/appLoginByPassword"
        | "/hk4e_cn/account/ma-passport/api/appLoginByPassword"
        | "/hk4e_global/account/ma-passport/api/appLoginByThirdParty"
        | "/hk4e_cn/account/ma-passport/api/appLoginByThirdParty"
        | "/account/ma-cn-passport/app/loginByPassword" => {
            let uid_str = cfg.uid.to_string();
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "token": {
                        "token_type": 1,
                        "token": "local-chronicle-token"
                    },
                    "user_info": {
                        "aid": uid_str,
                        "mid": uid_str,
                        "account_name": "",
                        "email": cfg.player_name,
                        "is_email_verify": 1,
                        "area_code": "**",
                        "mobile": "",
                        "safe_area_code": "",
                        "safe_mobile": "",
                        "realname": "",
                        "identity_code": "",
                        "rebind_area_code": "",
                        "rebind_mobile": "",
                        "rebind_mobile_time": "315532800",
                        "links": [],
                        "country": "US",
                        "password_time": "1762297200",
                        "is_adult": 1,
                        "unmasked_email": "",
                        "unmasked_email_type": 0
                    },
                    "ext_user_info": {
                        "guardian_email": "",
                        "birth": "0"
                    },
                    "reactivate_action_ticket": "",
                    "bind_email_action_ticket": ""
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/account/ma-passport/token/verifySToken"
        | "/hk4e_cn/account/ma-passport/token/verifySToken"
        | "/account/ma-cn-passport/token/verifySToken" => {
            let uid_str = cfg.uid.to_string();
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "tokens": [{
                        "token_type": 1,
                        "token": "local-chronicle-token"
                    }],
                    "user_info": {
                        "aid": uid_str,
                        "mid": uid_str,
                        "account_name": "",
                        "email": cfg.player_name,
                        "is_email_verify": 1,
                        "area_code": "**",
                        "mobile": "",
                        "safe_area_code": "",
                        "safe_mobile": "",
                        "realname": "",
                        "identity_code": "",
                        "rebind_area_code": "",
                        "rebind_mobile": "",
                        "rebind_mobile_time": "315532800",
                        "links": [],
                        "country": "US",
                        "password_time": "1762297200",
                        "is_adult": 1,
                        "unmasked_email": "",
                        "unmasked_email_type": 0
                    }
                }
            });
            (200, body.to_string())
        }
        "/device-fp/api/getExtList" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": { "ext_list": [], "pkg_list": [] }
            });
            (200, body.to_string())
        }
        "/hk4e_global/combo/granter/login/beforeVerify"
        | "/hk4e_cn/combo/granter/login/beforeVerify" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "is_guardian_required": false,
                    "is_heartbeat_required": false,
                    "is_realname_required": false
                }
            });
            (200, body.to_string())
        }
        "/dispatch/dispatch/getGateAddress" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {
                    "address_list": [
                        {
                            "ip": cfg.game_server_ip,
                            "port": cfg.game_server_port
                        }
                    ]
                }
            });
            (200, body.to_string())
        }
        "/hk4e_global/combo/red_dot/list" | "/hk4e_cn/combo/red_dot/list" => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": { "infos": [] }
            });
            (200, body.to_string())
        }
        "/chronicle/state" => {
            let snap = crate::LIVE_WORLD_STATE
                .lock()
                .ok()
                .and_then(|guard| guard.clone());
            let body = match snap {
                Some(s) => serde_json::to_string(&s)
                    .unwrap_or_else(|_| r#"{"active":false}"#.to_string()),
                None => r#"{"active":false}"#.to_string(),
            };
            (200, body)
        }
        "/chronicle/cmd" => {
            let cmd = url_decode_query(extract_query_param(path, "q").unwrap_or(""))
                .trim()
                .to_string();
            if cmd.is_empty() {
                (200, json!({ "ok": false, "message": "Comando vazio." }).to_string())
            } else {
                if let Ok(mut q) = crate::PENDING_ADMIN_CMDS.lock() {
                    q.push(cmd.clone());
                }
                (
                    200,
                    json!({ "ok": true, "message": format!("Executado: {cmd}") }).to_string(),
                )
            }
        }
        "/chronicle/mark" => {
            let quest = url_decode_query(extract_query_param(path, "quest").unwrap_or(""));
            let kind = url_decode_query(extract_query_param(path, "kind").unwrap_or(""));
            let note = url_decode_query(extract_query_param(path, "note").unwrap_or(""));
            let note = note.trim();
            if note.is_empty() {
                (
                    200,
                    json!({ "ok": false, "message": "Descrição vazia." }).to_string(),
                )
            } else {
                let quest_label = if quest.trim().is_empty() {
                    "Quest sem título"
                } else {
                    quest.trim()
                };
                let kind_label = if kind.trim().is_empty() {
                    "Gatilho"
                } else {
                    kind.trim()
                };
                let snap = crate::LIVE_WORLD_STATE
                    .lock()
                    .ok()
                    .and_then(|g| g.clone());
                let (scene_id, pos, nearby_desc, rx_desc) = match snap {
                    Some(s) => {
                        let nearby = if s.nearby.is_empty() {
                            "nenhum no SceneGrid (<=80m)".to_string()
                        } else {
                            s.nearby
                                .iter()
                                .take(5)
                                .map(|o| format!("group {} ({} #{})", o.group_id, o.kind, o.config_id))
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        let rx = if s.recent_rx.is_empty() {
                            "nenhum".to_string()
                        } else {
                            s.recent_rx
                                .iter()
                                .map(|id| id.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        (s.scene_id, s.pos, nearby, rx)
                    }
                    None => (
                        3,
                        [0.0, 0.0, 0.0],
                        "sem movimento capturado ainda".to_string(),
                        "nenhum".to_string(),
                    ),
                };

                let target_path = resolve_quest_marker_path(scene_id);
                let res = append_quest_marker(
                    &target_path,
                    scene_id,
                    pos,
                    quest_label,
                    kind_label,
                    note,
                    &nearby_desc,
                    &rx_desc,
                );
                match res {
                    Ok(()) => (
                        200,
                        json!({
                            "ok": true,
                            "file": target_path.display().to_string(),
                            "pos": pos,
                            "message": format!("Salvo ({:.1}, {:.1}, {:.1})", pos[0], pos[1], pos[2])
                        })
                        .to_string(),
                    ),
                    Err(e) => (
                        200,
                        json!({ "ok": false, "message": format!("Erro ao salvar: {e}") })
                            .to_string(),
                    ),
                }
            }
        }
        "/sdk/dataUpload"
        | "/log/sdk/upload"
        | "/sdk/upload"
        | "/perf/config/verify"
        | "/lunagc/damagelog"
        | "/log"
        | "/crash/dataUpload"
        | "/ys_custom/dataUpload" => (200, r#"{"code":0}"#.to_string()),
        p if p.starts_with("/admin/mi18n/") => (200, r#"{"version":73}"#.to_string()),
        p if p.contains("/api/") => {
            let body = json!({
                "retcode": 0,
                "message": "OK",
                "data": {}
            });
            (200, body.to_string())
        }
        _ => (
            404,
            json!({ "retcode": -1, "message": "not found" }).to_string(),
        ),
    }
}

async fn handle_http_stream<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    cfg: &HttpDispatchConfig,
) {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end = loop {
        let Ok(n) = stream.read(&mut tmp).await else {
            return;
        };
        if n == 0 {
            if buf.is_empty() {
                return;
            }
            break buf.len();
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 65536 {
            break buf.len();
        }
    };

    let (path, content_len) = {
        let head_text = String::from_utf8_lossy(&buf[..header_end]);
        let path = head_text
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let content_len: usize = head_text
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        (path, content_len)
    };

    let target_len = header_end + content_len.min(1024 * 1024);
    while buf.len() < target_len {
        let Ok(n) = stream.read(&mut tmp).await else {
            break;
        };
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }

    let (status, body) = route_dispatch_request(&path, cfg);
    eprintln!("[http] {path} -> {status}");
    let reason = if status == 200 { "OK" } else { "Not Found" };
    let content_type = if body.starts_with('{') {
        "application/json"
    } else {
        "text/plain"
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

/// Run the local HTTP + HTTPS (TLS) dispatch server until cancelled.
pub async fn serve_http_dispatch(cfg: HttpDispatchConfig) -> Result<(), ProtocolError> {
    let tls_ctx = build_local_tls_context()?;
    serve_http_dispatch_with_tls(cfg, tls_ctx.acceptor).await
}

/// Run the local HTTP + HTTPS (TLS) dispatch server with a caller-provided `TlsAcceptor`.
/// Automatically detects TLS ClientHello (`0x16`) vs plain HTTP on the same port.
pub async fn serve_http_dispatch_with_tls(
    cfg: HttpDispatchConfig,
    acceptor: tokio_rustls::TlsAcceptor,
) -> Result<(), ProtocolError> {
    let listener = TcpListener::bind(cfg.bind_addr).await?;
    loop {
        let (socket, _) = listener.accept().await?;
        let cfg = cfg.clone();
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let mut peek_buf = [0u8; 1];
            let Ok(n) = socket.peek(&mut peek_buf).await else {
                return;
            };
            if n == 0 {
                return;
            }
            if peek_buf[0] == 0x16 {
                match acceptor.accept(socket).await {
                    Ok(tls_stream) => handle_http_stream(tls_stream, &cfg).await,
                    Err(err) => eprintln!("[tls] handshake failed: {err}"),
                }
            } else {
                handle_http_stream(socket, &cfg).await;
            }
        });
    }
}

fn url_decode_query(raw: &str) -> String {
    let mut decoded = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            decoded.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(s) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(s, 16) {
                    decoded.push(v);
                    i += 3;
                    continue;
                }
            }
            decoded.push(bytes[i]);
            i += 1;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn resolve_quest_marker_path(scene_id: u32) -> std::path::PathBuf {
    let file_name = format!("quests_scene_{scene_id}.md");
    let repo_docs = std::path::PathBuf::from("docs/markers");
    if std::path::Path::new("docs").is_dir() {
        return repo_docs.join(file_name);
    }
    if let Ok(home) = std::env::var("HOME") {
        let scratch_docs = std::path::PathBuf::from(&home)
            .join(".gemini/antigravity/scratch/teyvat-chronicle/docs/markers");
        if scratch_docs
            .parent()
            .map(|p| p.is_dir())
            .unwrap_or(false)
        {
            return scratch_docs.join(file_name);
        }
        return std::path::PathBuf::from(home)
            .join(".local/share/teyvat-chronicle/markers")
            .join(file_name);
    }
    std::path::PathBuf::from(file_name)
}

#[allow(clippy::too_many_arguments)]
fn append_quest_marker(
    path: &std::path::Path,
    scene_id: u32,
    pos: [f32; 3],
    quest: &str,
    kind: &str,
    note: &str,
    nearby_desc: &str,
    rx_desc: &str,
) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let needs_header = !path.exists();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if needs_header {
        writeln!(file, "# Quest Markers — Scene {scene_id}\n")?;
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    writeln!(
        file,
        "## [{kind}] {quest}\n- **Timestamp:** `{ts}`\n- **Posição:** `scene={scene_id}` | `x={:.2}, y={:.2}, z={:.2}`\n- **Descrição:** {note}\n- **Grupos próximos (<=80m):** {nearby_desc}\n- **Pacotes recentes não tratados:** {rx_desc}\n",
        pos[0], pos[1], pos[2]
    )?;
    Ok(())
}
