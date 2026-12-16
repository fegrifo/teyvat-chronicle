mod app;
mod config;
mod gui;
mod proxy;
mod redirect;
mod updater;

use app::LauncherAppState;
use config::LauncherConfig;
use gui::run_gui;
use proxy::serve_local_proxy;
use redirect::{
    cached_native_bridge_dll_path, detect_local_lan_ip, launch_client_process,
    prepare_client_runtime, stage_native_bridge_astrolabe_dll, validate_client_dir,
    ClientLaunchConfig,
};
use updater::{platform_asset_name, resolve_release_api_url, CURRENT_VERSION};
use std::env;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use teyvat_core::{
    export_campaign_dat, import_campaign_dat, skip_active_quest, CampaignStore, ResourceIndex,
};
use teyvat_protocol::http::{
    serve_http_dispatch, serve_http_dispatch_with_tls, HttpDispatchConfig,
};
use teyvat_protocol::tls::build_local_tls_context;
use teyvat_protocol::kcp::serve_kcp_udp;
use teyvat_protocol::{AdapterV40, ProtocolAdapter};

fn print_usage() {
    println!(
        "Teyvat Chronicle Launcher\n\n\
         Usage:\n\
           teyvat-launcher gui\n\
           teyvat-launcher create <player_name>\n\
           teyvat-launcher list\n\
           teyvat-launcher export <campaign_id> <out.dat>\n\
           teyvat-launcher import <in.dat>\n\
           teyvat-launcher index-resources <resources_dir> [index.db]\n\
           teyvat-launcher validate-client <client_dir>\n\
           teyvat-launcher set-client-dir <client_dir>\n\
           teyvat-launcher prepare-runtime <source_client_dir>\n\
           teyvat-launcher skip <campaign_id>\n\
           teyvat-launcher launch [client_dir] [--lan]\n\
           teyvat-launcher check-update\n\
           teyvat-launcher serve [--lan]"
    );
}

#[tokio::main]
async fn main() {
    let adapter = AdapterV40;
    let ver = adapter.target_version();
    assert!(
        !adapter.miliastra_enabled(),
        "Miliastra must remain permanently disabled"
    );

    let args: Vec<String> = env::args().collect();
    let db_path = PathBuf::from("campaigns.db");

    if args.len() < 2 {
        println!(
            "Teyvat Chronicle Launcher — protocol {}.{}.{} (miliastra={})",
            ver.major,
            ver.minor,
            ver.patch,
            adapter.miliastra_enabled()
        );
        print_usage();
        return;
    }

    match args[1].as_str() {
        "gui" => {
            let handle = tokio::runtime::Handle::current();
            if let Err(err) = run_gui(handle) {
                eprintln!("GUI error: {err}");
                std::process::exit(1);
            }
        }
        "create" => {
            let name = args.get(2).map(String::as_str).unwrap_or("Traveler");
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            let created = store.create_campaign(name).expect("create campaign");
            println!(
                "Created campaign #{} (UID={}, player={}, era={})",
                created.id, created.uid, created.player_name, created.phase.label
            );
        }
        "list" => {
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            let list = store.list_campaigns().expect("list campaigns");
            if list.is_empty() {
                println!("No saved campaigns.");
            } else {
                for c in list {
                    println!(
                        "#{} | UID={} | {} | era={} | free_resin={} | weekly_reset={}",
                        c.id,
                        c.uid,
                        c.player_name,
                        c.phase.label,
                        c.rules.free_resin,
                        c.rules.weekly_reset
                    );
                }
            }
        }
        "export" => {
            let Some(id_str) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            let Some(out_path) = args.get(3) else {
                print_usage();
                std::process::exit(1);
            };
            let id: i64 = id_str.parse().expect("valid campaign id");
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            export_campaign_dat(&store, id, out_path).expect("export .dat");
            println!("Exported campaign #{id} to {out_path}");
        }
        "import" => {
            let Some(in_path) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            let id = import_campaign_dat(&store, in_path).expect("import .dat");
            println!("Imported campaign from {in_path} as #{id}");
        }
        "index-resources" => {
            let Some(res_dir) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            let index_path = args.get(3).map(String::as_str).unwrap_or("resource_index.db");
            let mut idx = ResourceIndex::open(index_path).expect("open resource index");
            let summary = idx.index_from_dir(res_dir).expect("index resources");
            println!(
                "Indexed {} tables ({} entries) into {}",
                summary.tables_indexed, summary.total_entries, index_path
            );
        }
        "validate-client" => {
            let Some(dir) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            match validate_client_dir(Path::new(dir)) {
                Ok(exe) => println!("Client verified (read-only): {}", exe.display()),
                Err(err) => {
                    eprintln!("Validation failed: {err}");
                    std::process::exit(1);
                }
            }
        }
        "set-client-dir" => {
            let Some(dir) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            let cfg_path = PathBuf::from("launcher_config.json");
            let mut cfg = LauncherConfig::load_or_default(&cfg_path).expect("load config");
            match cfg.set_client_dir(dir) {
                Ok(exe) => {
                    cfg.save(&cfg_path).expect("save config");
                    println!("Saved game directory (read-only verified): {}", exe.display());
                }
                Err(err) => {
                    eprintln!("Invalid game directory: {err}");
                    std::process::exit(1);
                }
            }
        }
        "prepare-runtime" => {
            let Some(src_dir) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            match prepare_client_runtime(Path::new(src_dir)) {
                Ok(runtime_dir) => {
                    let cfg_path = PathBuf::from("launcher_config.json");
                    let mut cfg = LauncherConfig::load_or_default(&cfg_path).expect("load config");
                    cfg.set_client_dir(&runtime_dir).expect("set runtime dir");
                    cfg.save(&cfg_path).expect("save config");
                    println!(
                        "Runtime folder ready (original untouched): {}",
                        runtime_dir.display()
                    );
                }
                Err(err) => {
                    eprintln!("Failed to prepare runtime folder: {err}");
                    std::process::exit(1);
                }
            }
        }
        "check-update" => {
            let cfg_path = PathBuf::from("launcher_config.json");
            let saved = LauncherConfig::load_or_default(&cfg_path).unwrap_or_default();
            let api_url = resolve_release_api_url(saved.update_repo.as_deref());
            println!(
                "Teyvat Chronicle Launcher v{CURRENT_VERSION}\n  asset: {}\n  feed:  {api_url}",
                platform_asset_name()
            );
        }
        "skip" => {
            let Some(id_str) = args.get(2) else {
                print_usage();
                std::process::exit(1);
            };
            let id: i64 = id_str.parse().expect("valid campaign id");
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            match skip_active_quest(&store, id).expect("skip quest") {
                Some(qid) => println!("Skipped active dialogue/quest {qid} in campaign #{id}"),
                None => println!("No pending dialogue/quest to skip (or hotkey disabled)."),
            }
        }
        "launch" => {
            let cfg_path = PathBuf::from("launcher_config.json");
            let saved = LauncherConfig::load_or_default(&cfg_path).unwrap_or_default();
            let dir = args
                .get(2)
                .filter(|a| !a.starts_with("--"))
                .map(PathBuf::from)
                .or(saved.client_dir)
                .unwrap_or_else(|| {
                    eprintln!("No game directory provided or saved. Run `set-client-dir <dir>` first.");
                    std::process::exit(1);
                });
            let lan = args.iter().any(|a| a == "--lan") || saved.lan_mode;
            let mut app = LauncherAppState::open(&db_path).expect("open launcher state");
            app.lan_mode = lan;
            let cfg = ClientLaunchConfig {
                client_dir: dir,
                proxy_addr: SocketAddr::from(([127, 0, 0, 1], 8888)),
                server_ip: if lan {
                    detect_local_lan_ip()
                } else {
                    "127.0.0.1".to_string()
                },
                server_port: 22102,
                linux_runner: env::var("TEYVAT_LINUX_RUNNER").ok().or(saved.linux_runner),
                wine_prefix: env::var("WINEPREFIX")
                    .ok()
                    .map(PathBuf::from)
                    .or(saved.wine_prefix),
                use_gamemode: saved.use_gamemode && !args.iter().any(|a| a == "--no-gamemode"),
                ca_cert_pem: build_local_tls_context().ok().map(|t| t.ca_cert_pem),
            };
            if let Some(bridge_dll) = cached_native_bridge_dll_path() {
                if let Ok(dest) = stage_native_bridge_astrolabe_dll(&cfg.client_dir, &bridge_dll) {
                    println!("Staged native bridge Astrolabe proxy DLL -> {}", dest.display());
                }
            }
            println!(
                "Launching client from {} -> {}:{} (LAN={})",
                cfg.client_dir.display(),
                cfg.server_ip,
                cfg.server_port,
                app.lan_mode
            );
            let mut child = launch_client_process(&cfg).expect("launch client");
            let _ = child.wait();
        }
        "serve" => {
            let lan = args.iter().any(|a| a == "--lan");
            let ip = if lan { [0, 0, 0, 0] } else { [127, 0, 0, 1] };
            let store = CampaignStore::open(&db_path).expect("open campaigns.db");
            let profile = match store.list_campaigns().expect("list campaigns").into_iter().next() {
                Some(p) => p,
                None => store.create_campaign("Traveler").expect("create default campaign"),
            };
            let store = Arc::new(Mutex::new(store));

            let advertised_ip = if lan {
                detect_local_lan_ip()
            } else {
                "127.0.0.1".to_string()
            };
            let http_cfg = HttpDispatchConfig {
                bind_addr: SocketAddr::from((ip, 44300)),
                game_server_ip: advertised_ip,
                game_server_port: 22102,
                player_name: profile.player_name.clone(),
                uid: profile.uid,
                ..Default::default()
            };
            let udp_addr = SocketAddr::from((ip, 22102));

            let http_addr = http_cfg.bind_addr;
            let http_plain_cfg = HttpDispatchConfig {
                bind_addr: SocketAddr::from((ip, 8088)),
                ..http_cfg.clone()
            };
            let proxy_addr = SocketAddr::from((ip, 8888));

            println!(
                "Starting Teyvat Chronicle server (protocol {}.{}.{}, LAN={}, campaign=#{} {})",
                ver.major, ver.minor, ver.patch, lan, profile.id, profile.player_name
            );
            println!("HTTPS dispatch: https://{http_addr}");
            println!("HTTP telemetry: http://{}", http_plain_cfg.bind_addr);
            println!("Local proxy:    http://{proxy_addr}");
            println!("UDP/KCP game server: udp://{udp_addr}");

            let tls_ctx = build_local_tls_context().expect("build local TLS context");
            let https_task = tokio::spawn(serve_http_dispatch_with_tls(http_cfg, tls_ctx.acceptor));
            let http_task = tokio::spawn(serve_http_dispatch(http_plain_cfg));
            let proxy_task = tokio::spawn(serve_local_proxy(proxy_addr, http_addr));
            let udp_task = tokio::spawn(serve_kcp_udp(udp_addr, profile, store));
            let _ = tokio::try_join!(https_task, http_task, proxy_task, udp_task);
        }
        _ => {
            print_usage();
            std::process::exit(1);
        }
    }
}
