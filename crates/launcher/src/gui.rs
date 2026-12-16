use eframe::egui;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use teyvat_core::CampaignStore;
use teyvat_protocol::http::{serve_http_dispatch, serve_http_dispatch_with_tls, HttpDispatchConfig};
use teyvat_protocol::kcp::serve_kcp_udp;
use teyvat_protocol::tls::build_local_tls_context;

use crate::app::LauncherAppState;
use crate::config::LauncherConfig;
use crate::proxy::serve_local_proxy;
use crate::redirect::{
    cached_v72_astrolabe_path, detect_local_lan_ip, ensure_user_resource_dirs, find_steam_proton,
    has_patch_dll, launch_client_process, open_folder_in_os, stage_astrolabe_dll,
    ClientLaunchConfig,
};
use crate::updater::{platform_asset_name, resolve_release_api_url, CURRENT_VERSION};

struct ChronicleGuiApp {
    state: LauncherAppState,
    config: LauncherConfig,
    config_path: PathBuf,
    db_path: PathBuf,
    new_player_name: String,
    join_lan_ip_input: String,
    confirm_delete: bool,
    update_repo_input: String,
    status_line: String,
    skip_intro: bool,
    server_running: bool,
    ca_cert_pem: Option<String>,
    rt_handle: tokio::runtime::Handle,
}

impl ChronicleGuiApp {
    fn new(rt_handle: tokio::runtime::Handle) -> Self {
        let _ = ensure_user_resource_dirs();
        let db_path = PathBuf::from("campaigns.db");
        let config_path = PathBuf::from("launcher_config.json");
        let state = LauncherAppState::open(&db_path).expect("open campaigns.db");
        let config = LauncherConfig::load_or_default(&config_path).unwrap_or_default();
        let update_repo_input = config
            .update_repo
            .clone()
            .unwrap_or_else(|| "teyvat-chronicle/teyvat-chronicle".to_string());
        let join_lan_ip_input = config.join_lan_ip.clone().unwrap_or_default();

        Self {
            state,
            config,
            config_path,
            db_path,
            new_player_name: "fegrifo".to_string(),
            join_lan_ip_input,
            confirm_delete: false,
            update_repo_input,
            status_line: format!("Pronto (Launcher v{CURRENT_VERSION})"),
            skip_intro: std::env::var("TEYVAT_SKIP_INTRO").ok().as_deref() == Some("1"),
            server_running: false,
            ca_cert_pem: None,
            rt_handle,
        }
    }

    fn start_local_server(&mut self) {
        if self.server_running {
            return;
        }
        // If joining a remote LAN host, run only the local HTTP proxy pointing to `<join_lan_ip>:44300`.
        if !self.config.lan_mode {
            if let Some(remote_ip_str) = self
                .config
                .join_lan_ip
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let Ok(remote_ip) = remote_ip_str.parse::<std::net::IpAddr>() else {
                    self.status_line = format!("IP LAN inválido: {remote_ip_str}");
                    return;
                };
                let remote_dispatch = SocketAddr::new(remote_ip, 44300);
                let proxy_addr = SocketAddr::from(([127, 0, 0, 1], 8888));
                self.rt_handle
                    .spawn(serve_local_proxy(proxy_addr, remote_dispatch));
                self.server_running = true;
                self.status_line =
                    format!("Conectando ao Host LAN {remote_ip_str} (Proxy {proxy_addr})");
                return;
            }
        }

        let Ok(store) = CampaignStore::open(&self.db_path) else {
            self.status_line = "Erro ao abrir campaigns.db".to_string();
            return;
        };
        let profile = match self.state.active_campaign_id {
            Some(id) => store.get_campaign(id).ok().flatten(),
            None => None,
        }
        .or_else(|| store.list_campaigns().ok().and_then(|v| v.into_iter().next()));

        let Some(profile) = profile else {
            self.status_line = "Crie ou selecione um perfil antes de jogar.".to_string();
            return;
        };

        let bind_ip = if self.config.lan_mode {
            [0, 0, 0, 0]
        } else {
            [127, 0, 0, 1]
        };
        let advertised_ip = if self.config.lan_mode {
            detect_local_lan_ip()
        } else {
            "127.0.0.1".to_string()
        };
        let http_cfg = HttpDispatchConfig {
            bind_addr: SocketAddr::from((bind_ip, 44300)),
            game_server_ip: advertised_ip.clone(),
            game_server_port: 22102,
            player_name: profile.player_name.clone(),
            uid: profile.uid,
            ..Default::default()
        };
        let http_addr = http_cfg.bind_addr;
        let http_plain_cfg = HttpDispatchConfig {
            bind_addr: SocketAddr::from((bind_ip, 8088)),
            ..http_cfg.clone()
        };
        let proxy_addr = SocketAddr::from((bind_ip, 8888));
        let udp_addr = SocketAddr::from((bind_ip, 22102));
        let store_arc = Arc::new(Mutex::new(store));

        match build_local_tls_context() {
            Ok(tls_ctx) => {
                self.ca_cert_pem = Some(tls_ctx.ca_cert_pem);
                self.rt_handle
                    .spawn(serve_http_dispatch_with_tls(http_cfg, tls_ctx.acceptor));
            }
            Err(err) => {
                self.status_line = format!("Erro TLS: {err}");
                return;
            }
        }
        self.rt_handle.spawn(serve_http_dispatch(http_plain_cfg));
        self.rt_handle.spawn(serve_local_proxy(proxy_addr, http_addr));
        self.rt_handle.spawn(serve_kcp_udp(udp_addr, profile, store_arc));

        self.server_running = true;
        self.status_line = format!(
            "Servidor ativo em {advertised_ip} (HTTP {http_addr}, Proxy {proxy_addr}, UDP {udp_addr})"
        );
    }
}

impl eframe::App for ChronicleGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(egui::Key::F9)) {
            match self.state.trigger_skip_hotkey() {
                Ok(Some(qid)) => self.status_line = format!("Atalho F9: diálogo/quest {qid} pulado."),
                Ok(None) => self.status_line = "Nenhuma quest/diálogo pendente.".to_string(),
                Err(err) => self.status_line = format!("Erro ao pular: {err}"),
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Teyvat Chronicle");
            ui.label(format!(
                "Launcher v{CURRENT_VERSION} • Protocolo 4.0.0 / 7.2.0"
            ));
            ui.separator();

            // 0. Guia Visual de Preparação (1 clique para pasta, DLL e status)
            ui.group(|ui| {
                ui.strong("Guia Visual de Preparação");
                ui.horizontal(|ui| {
                    let client_ok = self.config.client_dir.is_some();
                    ui.label(if client_ok {
                        format!(
                            "1. Cliente: OK ({})",
                            self.config
                                .client_dir
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_default()
                        )
                    } else {
                        "1. Cliente: selecione a pasta de GenshinImpact.exe".to_string()
                    });
                    if ui.button("Selecionar Pasta...").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            match self.config.set_client_dir(&folder) {
                                Ok(_) => {
                                    let _ = self.config.save(&self.config_path);
                                    self.status_line =
                                        format!("Pasta validada: {}", folder.display());
                                }
                                Err(err) => self.status_line = format!("Pasta inválida: {err}"),
                            }
                        }
                    }
                });

                ui.horizontal(|ui| {
                    let patch_rel = self
                        .config
                        .client_dir
                        .as_deref()
                        .and_then(has_patch_dll);
                    match patch_rel {
                        Some(rel) => {
                            ui.label(format!("2. Patch DLL: OK ({rel})"));
                        }
                        None => {
                            ui.label("2. Patch DLL: pendente");
                            if let Some(client_dir) = self.config.client_dir.clone() {
                                if let Some(cached) = cached_v72_astrolabe_path() {
                                    if ui.button("Transferir Astrolabe.dll (v7.2)").clicked() {
                                        match stage_astrolabe_dll(&client_dir, &cached) {
                                            Ok(dest) => {
                                                self.status_line = format!(
                                                    "Astrolabe.dll transferida para {}",
                                                    dest.display()
                                                );
                                            }
                                            Err(err) => self.status_line = format!("Erro: {err}"),
                                        }
                                    }
                                }
                                if ui.button("Selecionar DLL...").clicked() {
                                    if let Some(dll) = rfd::FileDialog::new().pick_file() {
                                        match stage_astrolabe_dll(&client_dir, &dll) {
                                            Ok(dest) => {
                                                self.status_line = format!(
                                                    "DLL transferida para {}",
                                                    dest.display()
                                                );
                                            }
                                            Err(err) => self.status_line = format!("Erro: {err}"),
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

                let home = std::env::var_os("HOME").map(PathBuf::from);
                let data_root = home
                    .as_ref()
                    .map(|h| h.join(".local/share/teyvat-chronicle"));
                let keys_ok = data_root
                    .as_ref()
                    .map(|r| r.join("keys/SigningKey.der").is_file())
                    .unwrap_or(false);
                let res_ok = data_root
                    .as_ref()
                    .map(|r| {
                        r.join("resources/Scripts/Scene").is_dir()
                            || r.join("v7.2/resources/Scripts/Scene").is_dir()
                    })
                    .unwrap_or(false);
                let proton_ok = cfg!(target_os = "windows") || find_steam_proton().is_some();
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "3. Ambiente: Chaves [{}] • Recursos [{}] • Proton [{}]",
                        if keys_ok { "OK" } else { "Pendente" },
                        if res_ok { "OK" } else { "Pendente" },
                        if proton_ok { "OK" } else { "Não encontrado" },
                    ));
                    if let Some(root) = &data_root {
                        if ui.button("Abrir Pasta de Chaves").clicked() {
                            if let Err(err) = open_folder_in_os(&root.join("keys")) {
                                self.status_line = err;
                            }
                        }
                        if ui.button("Abrir Pasta de Recursos").clicked() {
                            if let Err(err) = open_folder_in_os(&root.join("resources")) {
                                self.status_line = err;
                            }
                        }
                    }
                });
            });

            ui.add_space(6.0);

            // 1. Perfil / Conta Local (Seletor rolável + Excluir)
            let campaigns = self.state.store.list_campaigns().unwrap_or_default();
            let active_label = campaigns
                .iter()
                .find(|c| Some(c.id) == self.state.active_campaign_id)
                .map(|c| format!("{} (UID {}) [{}]", c.player_name, c.uid, c.phase.label))
                .unwrap_or_else(|| "Nenhum perfil selecionado".to_string());

            ui.group(|ui| {
                ui.strong("Perfil Local");
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("profile_selector")
                        .width(280.0)
                        .selected_text(&active_label)
                        .show_ui(ui, |ui| {
                            for c in &campaigns {
                                let label = format!(
                                    "{} (UID {}) [{}]",
                                    c.player_name, c.uid, c.phase.label
                                );
                                if ui
                                    .selectable_label(
                                        self.state.active_campaign_id == Some(c.id),
                                        label,
                                    )
                                    .clicked()
                                {
                                    self.state.active_campaign_id = Some(c.id);
                                    self.confirm_delete = false;
                                }
                            }
                        });

                    if self.state.active_campaign_id.is_some() {
                        if self.confirm_delete {
                            if ui.button("Confirmar Exclusão").clicked() {
                                match self.state.delete_active_campaign() {
                                    Ok(true) => {
                                        self.status_line = "Perfil excluído.".to_string();
                                        self.confirm_delete = false;
                                    }
                                    Ok(false) => {}
                                    Err(err) => self.status_line = format!("Erro: {err}"),
                                }
                            }
                            if ui.button("Cancelar").clicked() {
                                self.confirm_delete = false;
                            }
                        } else if ui.button("Excluir Perfil").clicked() {
                            self.confirm_delete = true;
                        }
                    }
                });

                ui.add_space(6.0);
                let play_btn = egui::Button::new(
                    egui::RichText::new("  Iniciar Servidor + Jogar  ").size(16.0),
                );
                ui.checkbox(
                    &mut self.skip_intro,
                    "Pular Cutscene Inicial (Começar direto na praia — Lumine)",
                );
                if ui.add_sized([260.0, 36.0], play_btn).clicked() {
                    if self.skip_intro {
                        std::env::set_var("TEYVAT_SKIP_INTRO", "1");
                    } else {
                        std::env::remove_var("TEYVAT_SKIP_INTRO");
                    }
                    self.start_local_server();
                    if self.server_running {
                        if let Some(dir) = self.config.client_dir.clone() {
                            let target_ip = if self.config.lan_mode {
                                detect_local_lan_ip()
                            } else {
                                self.config
                                    .join_lan_ip
                                    .clone()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| "127.0.0.1".to_string())
                            };
                            let cfg = ClientLaunchConfig {
                                client_dir: dir,
                                proxy_addr: SocketAddr::from(([127, 0, 0, 1], 8888)),
                                server_ip: target_ip,
                                server_port: 22102,
                                linux_runner: self.config.linux_runner.clone(),
                                wine_prefix: self.config.wine_prefix.clone(),
                                use_gamemode: self.config.use_gamemode,
                                ca_cert_pem: self.ca_cert_pem.clone(),
                            };
                            match launch_client_process(&cfg) {
                                Ok(mut child) => {
                                    let pid = child.id();
                                    self.status_line = format!("Jogo iniciado (PID {pid}).");
                                    std::thread::spawn(move || {
                                        if let Ok(status) = child.wait() {
                                            eprintln!(
                                                "[teyvat-launcher] client exited with: {status}"
                                            );
                                        }
                                    });
                                }
                                Err(err) => self.status_line = format!("Erro ao iniciar: {err}"),
                            }
                        } else {
                            self.status_line =
                                "Selecione a pasta do jogo em Configurações.".to_string();
                        }
                    }
                }
            });

            ui.add_space(6.0);

            // 2. Criar Novo Perfil Local
            ui.collapsing("Criar Novo Perfil", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Nome:");
                    ui.text_edit_singleline(&mut self.new_player_name);
                });
                if ui.button("Criar Perfil").clicked() {
                    let name = self.new_player_name.trim();
                    if !name.is_empty() {
                        match self.state.new_campaign(name) {
                            Ok(p) => {
                                self.status_line =
                                    format!("Perfil '{}' criado (UID {}).", p.player_name, p.uid);
                            }
                            Err(err) => self.status_line = format!("Erro: {err}"),
                        }
                    }
                }
            });

            // 3. Configurações do Jogo & Rede
            ui.collapsing("Configurações do Jogo e Rede", |ui| {
                let dir_text = self
                    .config
                    .client_dir
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Nenhuma pasta selecionada".to_string());
                ui.label(format!("Pasta do jogo: {dir_text}"));
                ui.horizontal(|ui| {
                    if ui.button("Selecionar Pasta do Jogo...").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            match self.config.set_client_dir(&folder) {
                                Ok(_) => {
                                    let _ = self.config.save(&self.config_path);
                                    self.status_line =
                                        format!("Pasta validada: {}", folder.display());
                                }
                                Err(err) => self.status_line = format!("Pasta inválida: {err}"),
                            }
                        }
                    }
                    if !cfg!(target_os = "windows")
                        && ui
                            .checkbox(&mut self.config.use_gamemode, "GameMode + Proton")
                            .changed()
                    {
                        let _ = self.config.save(&self.config_path);
                    }
                });
                ui.horizontal(|ui| {
                    if ui
                        .checkbox(&mut self.config.lan_mode, "Permitir amigos na rede (Host)")
                        .changed()
                    {
                        let _ = self.config.save(&self.config_path);
                    }
                    ui.label("Entrar no IP (LAN):");
                    if ui
                        .text_edit_singleline(&mut self.join_lan_ip_input)
                        .changed()
                    {
                        let trimmed = self.join_lan_ip_input.trim();
                        self.config.join_lan_ip = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        };
                        let _ = self.config.save(&self.config_path);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Exportar Save (.dat)").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .set_file_name("campanha.dat")
                            .save_file()
                        {
                            match self.state.export_active_dat(&path) {
                                Ok(()) => self.status_line = format!("Exportado: {}", path.display()),
                                Err(err) => self.status_line = format!("Erro: {err}"),
                            }
                        }
                    }
                    if ui.button("Importar Save (.dat)").clicked() {
                        if let Some(path) = rfd::FileDialog::new().pick_file() {
                            match self.state.import_dat(&path) {
                                Ok(id) => self.status_line = format!("Importado como #{id}"),
                                Err(err) => self.status_line = format!("Erro: {err}"),
                            }
                        }
                    }
                });
            });

            // 4. Atualizador & Ferramentas Avançadas
            ui.collapsing("Atualizador e Opções Avançadas", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Repositório:");
                    ui.text_edit_singleline(&mut self.update_repo_input);
                    if ui.button("Verificar Atualização").clicked() {
                        self.config.update_repo = Some(self.update_repo_input.clone());
                        let _ = self.config.save(&self.config_path);
                        let feed = resolve_release_api_url(self.config.update_repo.as_deref());
                        self.status_line =
                            format!("Feed: {feed} (asset: {})", platform_asset_name());
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Pular Diálogo Ativo (F9)").clicked() {
                        match self.state.trigger_skip_hotkey() {
                            Ok(Some(q)) => self.status_line = format!("Quest {q} pulada."),
                            Ok(None) => self.status_line = "Nenhuma quest pendente.".to_string(),
                            Err(err) => self.status_line = format!("Erro: {err}"),
                        }
                    }
                    if ui.button("Avançar Era da Campanha").clicked() {
                        match self.state.advance_active_phase() {
                            Ok(Some(p)) => {
                                self.status_line = format!("Era avançada para {}", p.label);
                            }
                            Ok(None) => {
                                self.status_line = "Campanha já está na era 4.0.".to_string();
                            }
                            Err(err) => self.status_line = format!("Erro: {err}"),
                        }
                    }
                });
            });

            ui.separator();
            ui.label(&self.status_line);
        });
    }
}

/// Launch the desktop GUI window.
pub fn run_gui(rt_handle: tokio::runtime::Handle) -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "Teyvat Chronicle Launcher",
        options,
        Box::new(|_cc| Ok(Box::new(ChronicleGuiApp::new(rt_handle)))),
    )
}
