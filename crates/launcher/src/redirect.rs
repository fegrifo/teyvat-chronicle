use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

/// Check if an executable name exists on `PATH`.
pub fn command_exists(bin: &str) -> bool {
    if Path::new(bin).is_file() {
        return true;
    }
    env::var_os("PATH")
        .map(|paths| {
            env::split_paths(&paths).any(|dir| {
                let full = dir.join(bin);
                full.is_file()
            })
        })
        .unwrap_or(false)
}

/// Detect the primary outbound LAN IPv4 address of this machine (falling back to `127.0.0.1`),
/// ensuring `RegionInfo.gateserver_ip` never advertises an unroutable `0.0.0.0` to LAN clients.
pub fn detect_local_lan_ip() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Locate an installed Steam Proton binary (`proton`) on Linux without requiring `umu-run`.
pub fn find_steam_proton() -> Option<(PathBuf, PathBuf)> {
    let home = env::var_os("HOME").map(PathBuf::from)?;
    let steam_roots = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
    ];

    let preferred_dirs = [
        "Proton - Experimental",
        "Proton 11.0",
        "Proton 10.0",
        "Proton 9.0",
        "Proton 8.0",
    ];

    for steam_root in &steam_roots {
        let common = steam_root.join("steamapps/common");
        for dir_name in &preferred_dirs {
            let proton = common.join(dir_name).join("proton");
            if proton.is_file() {
                return Some((proton, steam_root.clone()));
            }
        }
        if let Ok(entries) = fs::read_dir(&common) {
            for entry in entries.flatten() {
                let proton = entry.path().join("proton");
                if proton.is_file() {
                    return Some((proton, steam_root.clone()));
                }
            }
        }
    }
    None
}

/// Launch configuration for starting a compatible client via standard OS proxy & runner variables.
#[derive(Debug, Clone)]
pub struct ClientLaunchConfig {
    pub client_dir: PathBuf,
    pub proxy_addr: SocketAddr,
    pub server_ip: String,
    pub server_port: u16,
    /// Optional Linux compatibility runner override (e.g. `"umu-run"`, `"wine"`, or path to `proton`).
    pub linux_runner: Option<String>,
    /// Optional `WINEPREFIX` / `STEAM_COMPAT_DATA_PATH` directory on Linux.
    pub wine_prefix: Option<PathBuf>,
    /// Wrap the Linux launch command with `gamemoderun` when enabled.
    pub use_gamemode: bool,
    /// Optional local CA PEM written to the launcher prefix for local development TLS trust.
    pub ca_cert_pem: Option<String>,
}

/// Validate a user-supplied client directory in read-only mode.
pub fn validate_client_dir(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!("client directory does not exist: {}", dir.display()));
    }
    let exe = dir.join("GenshinImpact.exe");
    if !exe.is_file() {
        return Err(format!(
            "GenshinImpact.exe not found inside {}",
            dir.display()
        ));
    }
    Ok(exe)
}

/// Build the `Command` that launches the client with standard proxy environment variables,
/// supporting native Windows and Linux (Proton / `umu-run` + `gamemoderun`) without touching files on disk.
pub fn build_client_command(cfg: &ClientLaunchConfig) -> Result<Command, String> {
    let exe = validate_client_dir(&cfg.client_dir)?;
    let proxy_url = format!("http://{}", cfg.proxy_addr);

    let mut cmd = if cfg!(target_os = "windows") {
        Command::new(&exe)
    } else {
        let use_gm = cfg.use_gamemode && command_exists("gamemoderun");
        let default_compat = cfg.wine_prefix.clone().or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".local/share/teyvat-chronicle/proton-pfx"))
        });

        let mut c = if let Some(custom) = &cfg.linux_runner {
            let mut inner = if use_gm {
                let mut gm = Command::new("gamemoderun");
                gm.arg(custom);
                gm
            } else {
                Command::new(custom)
            };
            if custom.ends_with("proton") {
                inner.arg("run");
            }
            inner.arg(&exe);
            inner
        } else if command_exists("umu-run") {
            let mut inner = if use_gm {
                let mut gm = Command::new("gamemoderun");
                gm.arg("umu-run");
                gm
            } else {
                Command::new("umu-run")
            };
            inner.arg(&exe);
            inner
        } else if let Some((proton_bin, steam_root)) = find_steam_proton() {
            let mut inner = if use_gm {
                let mut gm = Command::new("gamemoderun");
                gm.arg(&proton_bin);
                gm
            } else {
                Command::new(&proton_bin)
            };
            inner.arg("run").arg(&exe);
            inner.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_root);
            inner
        } else {
            let mut inner = if use_gm {
                let mut gm = Command::new("gamemoderun");
                gm.arg("wine");
                gm
            } else {
                Command::new("wine")
            };
            inner.arg(&exe);
            inner
        };

        if let Some(prefix) = &default_compat {
            let _ = fs::create_dir_all(prefix);
            c.env("WINEPREFIX", prefix);
            c.env("STEAM_COMPAT_DATA_PATH", prefix);
            if let Some(pem) = &cfg.ca_cert_pem {
                let ca_path = prefix.join("teyvat-ca.crt");
                if fs::write(&ca_path, pem).is_ok() {
                    c.env("SSL_CERT_FILE", &ca_path);
                }
            }
        }
        c.env("PROTON_USE_WINED3D", "0");
        c.env("PROTON_NO_ESYNC", "0");
        c.env("PROTON_NO_FSYNC", "0");
        c.env("WINEDLLOVERRIDES", "mhypbase=n,b;Astrolabe=n,b");
        c
    };

    cmd.current_dir(&cfg.client_dir);
    cmd.env("HTTP_PROXY", &proxy_url);
    cmd.env("HTTPS_PROXY", &proxy_url);
    cmd.env("NO_PROXY", "127.0.0.1,localhost");
    Ok(cmd)
}

/// Spawn the client process in read-only mode using standard OS environment variables.
pub fn launch_client_process(cfg: &ClientLaunchConfig) -> Result<Child, String> {
    let mut cmd = build_client_command(cfg)?;
    cmd.spawn()
        .map_err(|e| format!("failed to launch client: {e}"))
}

fn create_symlink(src: &Path, dst: &Path) {
    if dst.symlink_metadata().is_ok() {
        return;
    }
    #[cfg(unix)]
    {
        let _ = std::os::unix::fs::symlink(src, dst);
    }
    #[cfg(windows)]
    {
        if src.is_dir() {
            let _ = std::os::windows::fs::symlink_dir(src, dst);
        } else {
            let _ = std::os::windows::fs::symlink_file(src, dst);
        }
    }
}

fn prepare_plugins_dir(src_plugins: &Path, dst_plugins: &Path) -> Result<(), String> {
    if dst_plugins
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_file(dst_plugins);
    }
    fs::create_dir_all(dst_plugins)
        .map_err(|e| format!("failed to create {}: {e}", dst_plugins.display()))?;

    if let Ok(entries) = fs::read_dir(src_plugins) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().eq_ignore_ascii_case("Astrolabe.dll") {
                continue;
            }
            create_symlink(&entry.path(), &dst_plugins.join(&name));
        }
    }
    Ok(())
}

fn prepare_data_dir(src_data: &Path, dst_data: &Path) -> Result<(), String> {
    if dst_data
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_file(dst_data);
    }
    fs::create_dir_all(dst_data)
        .map_err(|e| format!("failed to create {}: {e}", dst_data.display()))?;

    if let Ok(entries) = fs::read_dir(src_data) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let src = entry.path();
            let dst = dst_data.join(&name);
            if name.to_string_lossy() == "Plugins" && src.is_dir() {
                prepare_plugins_dir(&src, &dst)?;
            } else {
                create_symlink(&src, &dst);
            }
        }
    }
    Ok(())
}

/// Prepare an isolated runtime folder (`~/.local/share/teyvat-chronicle/client-runtime`) with
/// symlinks to heavy assets from `source_dir` (leaving `source_dir` untouched), a local copy of
/// `GenshinImpact.exe`, `PublicKey.txt` matching the server's `SigningKey.der`, and isolated
/// `GenshinImpact_Data/Plugins/` so a patch DLL can be placed without modifying `source_dir`.
pub fn prepare_client_runtime(source_dir: &Path) -> Result<PathBuf, String> {
    let _ = validate_client_dir(source_dir)?;
    let runtime_dir = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".local/share/teyvat-chronicle/client-runtime"))
        .unwrap_or_else(|| env::temp_dir().join("teyvat-client-runtime"));
    fs::create_dir_all(&runtime_dir)
        .map_err(|e| format!("failed to create {}: {e}", runtime_dir.display()))?;

    let entries = fs::read_dir(source_dir)
        .map_err(|e| format!("failed to read {}: {e}", source_dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        // Skip installer archives and logs so the runtime folder stays clean.
        if name_str.contains(".zip")
            || matches!(
                name_str.as_ref(),
                "driverError.log" | "PublicKey.txt" | "LEIA-ME-PATCH-RSA.txt"
            )
        {
            continue;
        }
        let src = entry.path();
        let dst = runtime_dir.join(&name);

        if name_str == "GenshinImpact.exe" || name_str == "HoYoKProtect.sys" {
            let need_copy = match (fs::metadata(&src), fs::metadata(&dst)) {
                (Ok(sm), Ok(dm)) => sm.len() != dm.len() || dm.file_type().is_symlink(),
                _ => true,
            };
            if need_copy {
                let _ = fs::remove_file(&dst);
                fs::copy(&src, &dst)
                    .map_err(|e| format!("failed to copy {name_str}: {e}"))?;
            }
            continue;
        }

        if name_str == "GenshinImpact_Data" && src.is_dir() {
            prepare_data_dir(&src, &dst)?;
            continue;
        }

        create_symlink(&src, &dst);
    }

    if let Some(keys_dir) = teyvat_protocol::crypto::resolve_or_init_keys_dir() {
        if let Ok(der) = fs::read(keys_dir.join("SigningKey.der")) {
            use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
            use rsa::pkcs8::DecodePrivateKey;
            use rsa::traits::PublicKeyParts;
            if let Ok(priv_key) = rsa::RsaPrivateKey::from_pkcs8_der(&der) {
                let xml = format!(
                    "<RSAKeyValue><Modulus>{}</Modulus><Exponent>{}</Exponent></RSAKeyValue>",
                    BASE64.encode(priv_key.n().to_bytes_be()),
                    BASE64.encode(priv_key.e().to_bytes_be())
                );
                let _ = fs::write(runtime_dir.join("PublicKey.txt"), xml);
            }
        }
    }

    let readme = "=== Teyvat Chronicle — Pasta Pronta para o Patch RSA ===\n\n\
        1. Esta pasta aponta os arquivos pesados do jogo por symlink, mantendo sua pasta original intacta.\n\
        2. Coloque aqui (ao lado de GenshinImpact.exe) a DLL do seu Patch RSA para a versão 4.0\n\
           (normalmente chamada `version.dll`, ou substituindo `mhypbase.dll` somente nesta pasta).\n\
        3. O arquivo `PublicKey.txt` desta pasta já corresponde à chave local do servidor em:\n\
           ~/.local/share/teyvat-chronicle/keys/SigningKey.der\n\
        4. Depois é só abrir o Teyvat Chronicle Launcher e clicar em \"Iniciar Servidor + Jogar\".\n";
    let _ = fs::write(runtime_dir.join("LEIA-ME-PATCH-RSA.txt"), readme);

    Ok(runtime_dir)
}

/// Check if a patch DLL (`Astrolabe.dll` or `version.dll`) is already present in `client_dir`.
pub fn has_patch_dll(client_dir: &Path) -> Option<&'static str> {
    if client_dir
        .join("GenshinImpact_Data/Plugins/Astrolabe.dll")
        .is_file()
    {
        return Some("GenshinImpact_Data/Plugins/Astrolabe.dll");
    }
    if client_dir.join("Astrolabe.dll").is_file() {
        return Some("Astrolabe.dll");
    }
    if client_dir.join("version.dll").is_file() {
        return Some("version.dll");
    }
    None
}

/// Locate the cached v7.2 `astrolabe_v5.dll` prepared by `teyvat-v72-prep`, if present.
pub fn cached_v72_astrolabe_path() -> Option<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from)?;
    let p = home.join(".local/share/teyvat-chronicle/v7.2/.patch_cache/astrolabe_v5.dll");
    p.is_file().then_some(p)
}

/// Copy a patch DLL into `<client_dir>/GenshinImpact_Data/Plugins/Astrolabe.dll`.
pub fn stage_astrolabe_dll(client_dir: &Path, src_dll: &Path) -> Result<PathBuf, String> {
    if !src_dll.is_file() {
        return Err(format!("DLL não encontrada: {}", src_dll.display()));
    }
    let plugins_dir = client_dir.join("GenshinImpact_Data/Plugins");
    fs::create_dir_all(&plugins_dir)
        .map_err(|e| format!("falha ao criar {}: {e}", plugins_dir.display()))?;
    let dest = plugins_dir.join("Astrolabe.dll");
    if dest
        .symlink_metadata()
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
    {
        let _ = fs::remove_file(&dest);
    }
    fs::copy(src_dll, &dest)
        .map_err(|e| format!("falha ao copiar para {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Locate the compiled `teyvat_native_bridge.dll` (`x86_64-pc-windows-gnu`) if present.
pub fn cached_native_bridge_dll_path() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from("target/x86_64-pc-windows-gnu/release/teyvat_native_bridge.dll"),
        PathBuf::from("target/x86_64-pc-windows-gnu/debug/teyvat_native_bridge.dll"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

/// Stage `teyvat_native_bridge.dll` as `<client_dir>/GenshinImpact_Data/Plugins/Astrolabe.dll`,
/// preserving the original/patched `Astrolabe.dll` as `Astrolabe_chain.dll` and removing any
/// root `version.dll` that triggers `mhypbase.dll` watchdog checks.
pub fn stage_native_bridge_astrolabe_dll(
    client_dir: &Path,
    src_dll: &Path,
) -> Result<PathBuf, String> {
    if !src_dll.is_file() {
        return Err(format!("DLL nativa não encontrada: {}", src_dll.display()));
    }
    let _ = fs::remove_file(client_dir.join("version.dll"));
    let plugins_dir = client_dir.join("GenshinImpact_Data/Plugins");
    fs::create_dir_all(&plugins_dir)
        .map_err(|e| format!("falha ao criar {}: {e}", plugins_dir.display()))?;
    let dest = plugins_dir.join("Astrolabe.dll");
    let chain = plugins_dir.join("Astrolabe_chain.dll");
    if !chain.exists() {
        if let Ok(meta) = fs::symlink_metadata(&dest) {
            // Preserve the existing patched Astrolabe.dll (< 10 MB) as Astrolabe_chain.dll
            if meta.len() < 10 * 1024 * 1024 {
                let _ = fs::copy(&dest, &chain);
            }
        }
    }
    fs::copy(src_dll, &dest)
        .map_err(|e| format!("falha ao copiar Astrolabe.dll para {}: {e}", dest.display()))?;
    Ok(dest)
}

/// Ensure the standard user-facing data folders exist under `base` (`keys/game_keys`,
/// `resources/ExcelBinOutput`, `resources/Scripts/Scene`) so the user can drop files directly.
pub fn ensure_user_resource_dirs_in(base: &Path) -> Result<(), String> {
    for rel in [
        "keys/game_keys",
        "resources/ExcelBinOutput",
        "resources/Scripts/Scene",
    ] {
        let p = base.join(rel);
        fs::create_dir_all(&p).map_err(|e| format!("falha ao criar {}: {e}", p.display()))?;
    }
    Ok(())
}

/// Ensure standard data directories exist under `~/.local/share/teyvat-chronicle`.
pub fn ensure_user_resource_dirs() -> Option<PathBuf> {
    let base = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|h| h.join(".local/share/teyvat-chronicle"))?;
    let _ = ensure_user_resource_dirs_in(&base);
    Some(base)
}

/// Open a local directory in the OS file manager.
pub fn open_folder_in_os(path: &Path) -> Result<(), String> {
    let _ = fs::create_dir_all(path);
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("explorer");
        c.arg(path);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(path);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("falha ao abrir pasta {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_readonly_client_command_with_proton_gamemode_and_proxy() {
        let tmp = env::temp_dir().join("teyvat_redirect_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create dir");
        fs::write(tmp.join("GenshinImpact.exe"), b"").expect("create dummy exe");

        let cfg = ClientLaunchConfig {
            client_dir: tmp.clone(),
            proxy_addr: SocketAddr::from(([127, 0, 0, 1], 8888)),
            server_ip: "127.0.0.1".to_string(),
            server_port: 22102,
            linux_runner: None,
            wine_prefix: Some(tmp.join("pfx")),
            use_gamemode: true,
            ca_cert_pem: None,
        };
        let cmd = build_client_command(&cfg).expect("build cmd");
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.iter().any(|(k, v)| *k == "HTTPS_PROXY" && v.is_some()));
        if !cfg!(target_os = "windows") {
            let prog = cmd.get_program().to_string_lossy().to_string();
            assert!(
                prog == "gamemoderun"
                    || prog == "umu-run"
                    || prog == "wine"
                    || prog.ends_with("proton")
            );
            assert!(envs
                .iter()
                .any(|(k, v)| *k == "STEAM_COMPAT_DATA_PATH" && v.is_some()));
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn stages_astrolabe_dll_into_plugins_dir() {
        let tmp = env::temp_dir().join("teyvat_stage_dll_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("create dir");
        let src = tmp.join("astrolabe_v5.dll");
        fs::write(&src, b"MZ").expect("write src");

        let client_dir = tmp.join("client");
        fs::create_dir_all(&client_dir).expect("create client dir");
        assert!(has_patch_dll(&client_dir).is_none());

        let dest = stage_astrolabe_dll(&client_dir, &src).expect("stage dll");
        assert!(dest.is_file());
        assert_eq!(
            has_patch_dll(&client_dir),
            Some("GenshinImpact_Data/Plugins/Astrolabe.dll")
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn creates_user_resource_and_key_directories() {
        let tmp = env::temp_dir().join("teyvat_user_dirs_test");
        let _ = fs::remove_dir_all(&tmp);
        ensure_user_resource_dirs_in(&tmp).expect("create user dirs");
        assert!(tmp.join("keys/game_keys").is_dir());
        assert!(tmp.join("resources/ExcelBinOutput").is_dir());
        assert!(tmp.join("resources/Scripts/Scene").is_dir());
        let _ = fs::remove_dir_all(&tmp);
    }
}
