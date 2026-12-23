//! Atualização automática via GitHub Releases, estilo Chrome:
//! verifica em segundo plano, baixa o `MuseBrowser.exe` da release
//! mais nova, confere o SHA-256 (quando a release traz o arquivo
//! `.sha256`) e só aplica quando o usuário pede "Reiniciar para
//! atualizar" — nunca fecha o navegador por conta própria.
//!
//! O repositório é configurável sem recompilar:
//! `%APPDATA%\MuseBrowser\atualizacao.json` com `{"repo":"owner/repo"}`.
//! Enquanto estiver o placeholder abaixo (e sem o arquivo), a
//! verificação fica desligada e só registra isso no log.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use muse_browser_core as core;
use tao::event_loop::EventLoopProxy;

use crate::{app_data_dir, log_line, resolve_redirect, UserEvent, VERSION};

/// Repositório oficial das releases (atualizacao.json pode sobrescrever).
const DEFAULT_REPO: &str = "joseleandro200500-png/Musebrowser";
const MAX_EXE_BYTES: u64 = 50 * 1024 * 1024;
const CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);
/// Only these hosts may serve the release metadata/assets, on every
/// redirect hop (a compromised/mistyped URL must not fetch elsewhere).
const ALLOWED_HOSTS: &[&str] = &[
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

static CHECK_BUSY: AtomicBool = AtomicBool::new(false);

/// Background loop for the main window: first check shortly after
/// opening (not competing with startup), then every ~6 hours.
pub fn spawn_auto_checks(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15));
        loop {
            check(&proxy, false);
            std::thread::sleep(CHECK_INTERVAL);
        }
    });
}

/// Manual "Verificar atualizações" from the menu/Sobre.
pub fn spawn_manual_check(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || check(&proxy, true));
}

fn status(proxy: &EventLoopProxy<UserEvent>, text: String) {
    let _ = proxy.send_event(UserEvent::UpdateStatus(text));
}

fn configured_repo() -> Option<String> {
    let file = app_data_dir().join("atualizacao.json");
    if let Ok(text) = std::fs::read_to_string(&file) {
        match serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("repo").and_then(|r| r.as_str()).map(str::to_string))
        {
            Some(repo) if core::is_valid_github_repo(&repo) => return Some(repo),
            _ => {
                log_line("atualizacao: atualizacao.json invalido (esperado {\"repo\":\"owner/repo\"}); usando o padrao");
            }
        }
    }
    if DEFAULT_REPO == "SEU-USUARIO/muse-browser" {
        None
    } else {
        Some(DEFAULT_REPO.to_string())
    }
}

fn check(proxy: &EventLoopProxy<UserEvent>, manual: bool) {
    if CHECK_BUSY.swap(true, Ordering::SeqCst) {
        if manual {
            let _ = proxy.send_event(UserEvent::Toast(
                "Já estou verificando atualizações…".to_string(),
            ));
        }
        return;
    }
    // Always release the guard, whatever path check_inner takes.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check_inner(proxy, manual)
    }));
    CHECK_BUSY.store(false, Ordering::SeqCst);
    if result.is_err() {
        log_line("atualizacao: verificacao interrompida por erro interno");
        status(
            proxy,
            "Não consegui verificar atualizações (erro interno).".to_string(),
        );
    }
}

fn check_inner(proxy: &EventLoopProxy<UserEvent>, manual: bool) {
    let Some(repo) = configured_repo() else {
        log_line(
            "atualizacao: repositorio nao configurado (defina {\"repo\":\"owner/repo\"} em %APPDATA%\\MuseBrowser\\atualizacao.json)",
        );
        status(
            proxy,
            "Atualização automática não configurada: falta o repositório do GitHub \
             (atualizacao.json na pasta de dados)."
                .to_string(),
        );
        if manual {
            let _ = proxy.send_event(UserEvent::Toast(
                "Atualização automática ainda não configurada (repositório do GitHub)."
                    .to_string(),
            ));
        }
        return;
    };

    status(proxy, "Verificando atualizações…".to_string());
    let api_url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let release = match fetch_bytes(&api_url, 1024 * 1024, 30)
        .and_then(|bytes| {
            serde_json::from_slice::<serde_json::Value>(&bytes)
                .map_err(|e| format!("resposta inválida do GitHub ({e})"))
        }) {
        Ok(release) => release,
        Err(error) => {
            log_line(&format!("atualizacao: verificacao falhou: {error}"));
            status(
                proxy,
                "Não consegui verificar atualizações agora.".to_string(),
            );
            if manual {
                let _ = proxy.send_event(UserEvent::Toast(
                    "Não consegui verificar atualizações. Confira a internet.".to_string(),
                ));
            }
            return;
        }
    };

    let tag = release
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    if !core::version_is_newer(&tag, VERSION) {
        log_line(&format!(
            "atualizacao: ja esta na versao mais nova ({VERSION}; release {tag})"
        ));
        status(
            proxy,
            format!("O Muse Browser está atualizado (versão {VERSION})."),
        );
        if manual {
            let _ = proxy.send_event(UserEvent::Toast(format!(
                "Você já está na versão mais nova ({VERSION})."
            )));
        }
        return;
    }
    let version = tag.trim_start_matches(['v', 'V']).to_string();

    let assets = release
        .get("assets")
        .and_then(|a| a.as_array())
        .cloned()
        .unwrap_or_default();
    let asset_url = |name: &str| {
        assets.iter().find_map(|asset| {
            (asset.get("name").and_then(|n| n.as_str()) == Some(name))
                .then(|| {
                    asset
                        .get("browser_download_url")
                        .and_then(|u| u.as_str())
                        .map(str::to_string)
                })
                .flatten()
        })
    };
    let Some(exe_url) = asset_url("MuseBrowser.exe") else {
        log_line(&format!(
            "atualizacao: release {tag} sem asset MuseBrowser.exe; ignorando"
        ));
        status(
            proxy,
            format!("Há uma versão nova ({version}), mas sem o arquivo para baixar."),
        );
        return;
    };

    status(
        proxy,
        format!("Baixando a atualização {version} em segundo plano…"),
    );
    log_line(&format!("atualizacao: baixando versao {version} de {repo}"));
    let bytes = match fetch_bytes(&exe_url, MAX_EXE_BYTES, 600) {
        Ok(bytes) if bytes.starts_with(b"MZ") => bytes,
        Ok(_) => {
            log_line("atualizacao: arquivo baixado nao e um executavel Windows; descartado");
            status(proxy, "A atualização baixada veio inválida e foi descartada.".to_string());
            return;
        }
        Err(error) => {
            log_line(&format!("atualizacao: download falhou: {error}"));
            status(proxy, "Não consegui baixar a atualização.".to_string());
            if manual {
                let _ = proxy.send_event(UserEvent::Toast(
                    "Não consegui baixar a atualização. Confira a internet.".to_string(),
                ));
            }
            return;
        }
    };

    // When the release ships MuseBrowser.exe.sha256, matching it is
    // mandatory: a mismatch means a corrupted or swapped file.
    if let Some(sha_url) = asset_url("MuseBrowser.exe.sha256") {
        match fetch_bytes(&sha_url, 4096, 30) {
            Ok(text) => {
                let expected = String::from_utf8_lossy(&text)
                    .split_whitespace()
                    .find(|token| {
                        token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit())
                    })
                    .map(|token| token.to_ascii_lowercase());
                match expected {
                    Some(expected) if expected == core::sha256_hex(&bytes) => {
                        log_line("atualizacao: SHA-256 confere");
                    }
                    _ => {
                        log_line(
                            "atualizacao: SHA-256 NAO confere; arquivo descartado por seguranca",
                        );
                        status(
                            proxy,
                            "A atualização não passou na conferência de segurança e foi descartada."
                                .to_string(),
                        );
                        let _ = proxy.send_event(UserEvent::Toast(
                            "Atualização descartada: o arquivo não confere com o SHA-256 publicado."
                                .to_string(),
                        ));
                        return;
                    }
                }
            }
            Err(error) => {
                log_line(&format!(
                    "atualizacao: nao consegui baixar o .sha256 ({error}); descartando por seguranca"
                ));
                status(
                    proxy,
                    "Não consegui conferir a atualização; ela foi descartada.".to_string(),
                );
                return;
            }
        }
    }

    match write_pending_exe(&bytes) {
        Ok(path) => {
            log_line(&format!(
                "atualizacao: versao {version} pronta em {}; aguardando reinicio do usuario",
                path.display()
            ));
            let _ = proxy.send_event(UserEvent::UpdateReady { version, path });
        }
        Err(error) => {
            log_line(&format!("atualizacao: nao consegui guardar o arquivo: {error}"));
            status(
                proxy,
                "Baixei a atualização, mas não consegui guardá-la no disco.".to_string(),
            );
        }
    }
}

/// HTTPS GET with manual redirects, re-validating the host allowlist
/// on every hop, and a hard size cap. Runs on a worker thread only.
fn fetch_bytes(url: &str, limit: u64, body_timeout_secs: u64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(10)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_body(Some(std::time::Duration::from_secs(body_timeout_secs)))
        .max_redirects(0)
        .build()
        .into();
    let mut current = url.to_string();
    for _ in 0..=5 {
        let host = core::host_of(&current).to_ascii_lowercase();
        if !current.to_ascii_lowercase().starts_with("https://")
            || !ALLOWED_HOSTS.contains(&host.as_str())
        {
            return Err(format!("endereço recusado por segurança ({host})"));
        }
        let mut response = agent
            .get(&current)
            .header("User-Agent", &format!("MuseBrowser/{VERSION}"))
            .header("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| e.to_string())?;
        let status_code = response.status().as_u16();
        if (300..400).contains(&status_code) {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or("redirecionamento sem destino")?
                .to_string();
            current = resolve_redirect(&current, &location);
            continue;
        }
        if status_code != 200 {
            return Err(format!("o GitHub respondeu HTTP {status_code}"));
        }
        return response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| e.to_string());
    }
    Err("redirecionamentos demais".to_string())
}

fn sibling_with_suffix(exe: &Path, suffix: &str) -> PathBuf {
    let mut name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "MuseBrowser.exe".to_string());
    name.push_str(suffix);
    exe.with_file_name(name)
}

/// Pending update lives next to the running exe (same folder = the
/// final rename is atomic); fall back to the data folder when that
/// folder is not writable (e.g. Program Files without admin).
fn write_pending_exe(bytes: &[u8]) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let beside = sibling_with_suffix(&exe, ".update");
    if std::fs::write(&beside, bytes).is_ok() {
        return Ok(beside);
    }
    let dir = app_data_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let fallback = dir.join("MuseBrowser.exe.update");
    std::fs::write(&fallback, bytes).map_err(|e| e.to_string())?;
    Ok(fallback)
}

/// Remove the previous version left by the last update (and any
/// stale pending download) at startup.
pub fn cleanup_after_update() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old = sibling_with_suffix(&exe, ".old");
    if old.exists() && std::fs::remove_file(&old).is_ok() {
        log_line("atualizacao: versao anterior (.old) removida");
    }
    let pending = sibling_with_suffix(&exe, ".update");
    if pending.exists() {
        let _ = std::fs::remove_file(pending);
    }
}

/// Swap the running exe for the downloaded one and relaunch. The
/// caller closes this process right after; a short-lived helper
/// invocation of the new exe waits for the single-instance mutex to
/// free up before opening the real window.
pub fn apply_update(pending: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = sibling_with_suffix(&exe, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)
        .map_err(|e| format!("não consegui renomear o executável atual ({e})"))?;
    let moved = std::fs::rename(pending, &exe).or_else(|_| {
        // Pending file may live on another volume (data-folder
        // fallback): copy, then remove the original.
        std::fs::copy(pending, &exe).map(|_| {
            let _ = std::fs::remove_file(pending);
        })
    });
    if let Err(error) = moved {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("não consegui colocar a versão nova no lugar ({error})"));
    }
    log_line("atualizacao: executavel substituido; relancando");
    std::process::Command::new(&exe)
        .arg("--relancar-apos-atualizacao")
        .spawn()
        .map_err(|e| {
            format!(
                "a versão nova já está no lugar, mas não consegui reabrir sozinho ({e}); abra o Muse Browser de novo"
            )
        })?;
    Ok(())
}

/// `--relancar-apos-atualizacao`: wait for the old process (and its
/// single-instance mutex) to exit, then open normally.
pub fn relaunch_helper() {
    std::thread::sleep(std::time::Duration::from_millis(2500));
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).spawn();
    }
}
