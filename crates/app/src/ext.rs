//! Browser extension storage: unpacked extensions live in
//! `%APPDATA%\MuseBrowser\Extensoes\<id>\`, which is also the folder
//! handed to WebView2 (`with_extensions_path`) so they load on startup.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct InstalledExtension {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// Page to open for the extension (action popup or options page),
    /// relative to `chrome-extension://<id>/`.
    pub page: Option<String>,
    #[serde(skip)]
    pub path: PathBuf,
}

fn resolve_message(root: &Path, manifest: &serde_json::Value, text: &str) -> String {
    // "__MSG_appName__" -> _locales/<default_locale>/messages.json
    let Some(key) = text
        .strip_prefix("__MSG_")
        .and_then(|t| t.strip_suffix("__"))
    else {
        return text.to_string();
    };
    let locale_raw = manifest
        .get("default_locale")
        .and_then(|v| v.as_str())
        .unwrap_or("en");
    // Never let a manifest walk out of the extension folder.
    let locale = if locale_raw
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        locale_raw
    } else {
        "en"
    };
    for candidate in [locale, "pt_BR", "pt", "en"] {
        let path = root
            .join("_locales")
            .join(candidate)
            .join("messages.json");
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(messages) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(message) = messages
                    .get(key)
                    .and_then(|entry| entry.get("message"))
                    .and_then(|m| m.as_str())
                {
                    return message.to_string();
                }
            }
        }
    }
    text.to_string()
}

fn read_extension(root: &Path) -> Option<InstalledExtension> {
    if std::fs::metadata(root.join("manifest.json")).map(|m| m.len()).unwrap_or(0) > 1024 * 1024 {
        return None;
    }
    let raw = std::fs::read_to_string(root.join("manifest.json")).ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let get = |field: &str| {
        manifest
            .get(field)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let name = resolve_message(root, &manifest, &get("name"));
    let description = resolve_message(root, &manifest, &get("description"));
    let id = manifest
        .get("key")
        .and_then(|v| v.as_str())
        .and_then(muse_browser_core::extension_id_from_public_key)
        .or_else(|| {
            root.file_name()
                .and_then(|n| n.to_str())
                .filter(|n| n.len() == 32 && n.chars().all(|c| ('a'..='p').contains(&c)))
                .map(|n| n.to_string())
        })
        .unwrap_or_else(|| {
            root.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("extensao")
                .to_string()
        });
    let page = manifest
        .pointer("/action/default_popup")
        .or_else(|| manifest.pointer("/browser_action/default_popup"))
        .or_else(|| manifest.pointer("/options_ui/page"))
        .or_else(|| manifest.get("options_page"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_start_matches('/').to_string());
    Some(InstalledExtension {
        id,
        name: if name.is_empty() {
            "Extensão".to_string()
        } else {
            name
        },
        version: get("version"),
        description,
        page,
        path: root.to_path_buf(),
    })
}

pub fn scan_extensions(dir: &Path) -> Vec<InstalledExtension> {
    let mut found = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if let Some(extension) = read_extension(&path) {
                    found.push(extension);
                }
            }
        }
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

/// What the user is about to install, read from the package manifest
/// without extracting it: shown in the confirmation prompt.
pub struct ExtensionPreview {
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
}

pub fn preview_package(file: &Path) -> Result<ExtensionPreview, String> {
    use std::io::Read;
    if std::fs::metadata(file).map(|m| m.len()).unwrap_or(0) > 200 * 1024 * 1024 {
        return Err("pacote da extensão grande demais".to_string());
    }
    let bytes = std::fs::read(file).map_err(|e| format!("não consegui ler o arquivo: {e}"))?;
    if bytes.len() > 200 * 1024 * 1024 {
        return Err("pacote da extensão grande demais".to_string());
    }
    let offset = muse_browser_core::crx_zip_offset(&bytes)
        .ok_or("o arquivo não é um .crx/.zip de extensão válido")?;
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes[offset..]))
        .map_err(|e| format!("pacote da extensão inválido: {e}"))?;
    // Pick the same manifest install_from_file will use: root wins,
    // else the first top-level folder (sorted) containing one.
    // Duplicate entries: extraction keeps the last, so preview must
    // read the last too, or permissions could be spoofed.
    if archive.len() > 5000 {
        return Err("pacote da extensão com arquivos demais".to_string());
    }
    let mut root_index: Option<usize> = None;
    let mut nested: Vec<(String, usize)> = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|e| e.to_string())?;
        let name = entry
            .name()
            .map_err(|e| e.to_string())?
            .replace('\\', "/");
        let name = name.trim_start_matches("./");
        if name == "manifest.json" {
            root_index = Some(index);
        } else if let Some(folder) = name.strip_suffix("/manifest.json") {
            if !folder.contains('/') {
                nested.push((folder.to_string(), index));
            }
        }
    }
    nested.sort();
    // First folder (sorted, like install); within it, last duplicate.
    let nested_index = nested.first().and_then(|(folder, _)| {
        nested
            .iter()
            .filter(|(f, _)| f == folder)
            .map(|(_, index)| *index)
            .last()
    });
    let manifest_index = root_index
        .or(nested_index)
        .ok_or("o pacote não tem manifest.json — não é uma extensão")?;
    let mut manifest_raw = String::new();
    archive
        .by_index(manifest_index)
        .map_err(|e| e.to_string())?
        .take(1024 * 1024)
        .read_to_string(&mut manifest_raw)
        .map_err(|e| e.to_string())?;
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_raw).map_err(|_| "manifest.json da extensão inválido")?;
    let mut permissions: Vec<String> = Vec::new();
    for field in ["permissions", "optional_permissions", "host_permissions", "optional_host_permissions"] {
        if let Some(list) = manifest.get(field).and_then(|v| v.as_array()) {
            for item in list {
                if let Some(text) = item.as_str() {
                    permissions.push(text.to_string());
                }
            }
        }
    }
    if let Some(scripts) = manifest.get("content_scripts").and_then(|v| v.as_array()) {
        for script in scripts {
            if let Some(matches) = script.get("matches").and_then(|v| v.as_array()) {
                permissions.extend(
                    matches
                        .iter()
                        .filter_map(|m| m.as_str().map(str::to_string)),
                );
            }
        }
    }
    if let Some(matches) = manifest
        .get("externally_connectable")
        .and_then(|v| v.get("matches"))
        .and_then(|v| v.as_array())
    {
        for m in matches.iter().filter_map(|m| m.as_str()) {
            permissions.push(format!("sites podem falar com ela: {m}"));
        }
    }
    if let Some(resources) = manifest.get("web_accessible_resources").and_then(|v| v.as_array()) {
        for item in resources {
            if let Some(text) = item.as_str() {
                permissions.push(format!("recurso exposto a sites: {text}"));
            } else if let Some(list) = item.get("resources").and_then(|v| v.as_array()) {
                for text in list.iter().filter_map(|r| r.as_str()) {
                    permissions.push(format!("recurso exposto a sites: {text}"));
                }
            }
        }
    }
    permissions.sort();
    permissions.dedup();
    // Translate __MSG_x__ names via _locales when present.
    let raw_name = manifest
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Extensão")
        .to_string();
    let name = translate_msg_name(&mut archive, &manifest, &raw_name);
    Ok(ExtensionPreview {
        name,
        version: manifest
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
        permissions,
    })
}

/// Extract with hard limits so a hostile package cannot fill the disk
/// (zip bomb) or write outside the staging folder.
fn extract_limited(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    staging: &Path,
) -> Result<(), String> {
    use std::io::Read;
    const MAX_TOTAL: u64 = 200 * 1024 * 1024;
    const MAX_ENTRIES: usize = 5000;
    if archive.len() > MAX_ENTRIES {
        return Err("pacote da extensão com arquivos demais".to_string());
    }
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("não consegui descompactar a extensão: {e}"))?;
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let destination = staging.join(&relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&destination).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&destination).map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut entry.by_ref().take(MAX_TOTAL - total + 1), &mut out)
            .map_err(|e| e.to_string())?;
        total += copied;
        if total > MAX_TOTAL {
            return Err("extensão grande demais ao descompactar".to_string());
        }
    }
    Ok(())
}

/// Install a `.crx` (Chrome Web Store package) or `.zip` containing an
/// unpacked extension into `extensions_dir\<id>\`.
pub fn install_from_file(
    file: &Path,
    extensions_dir: &Path,
) -> Result<InstalledExtension, String> {
    if std::fs::metadata(file).map(|m| m.len()).unwrap_or(0) > 200 * 1024 * 1024 {
        return Err("pacote da extensão grande demais".to_string());
    }
    let bytes = std::fs::read(file).map_err(|e| format!("não consegui ler o arquivo: {e}"))?;
    if bytes.len() > 200 * 1024 * 1024 {
        return Err("pacote da extensão grande demais".to_string());
    }
    let offset = muse_browser_core::crx_zip_offset(&bytes)
        .ok_or("o arquivo não é um .crx/.zip de extensão válido")?;
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes[offset..]))
        .map_err(|e| format!("pacote da extensão inválido: {e}"))?;

    std::fs::create_dir_all(extensions_dir).map_err(|e| e.to_string())?;
    let staging = extensions_dir.join(format!(".instalando-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let result = (|| {
        extract_limited(&mut archive, &staging)?;

        // manifest.json at the root, or inside a single top folder.
        let root = if staging.join("manifest.json").exists() {
            staging.clone()
        } else {
            let mut candidates: Vec<PathBuf> = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&staging) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() && path.join("manifest.json").exists() {
                        candidates.push(path);
                    }
                }
            }
            candidates.sort();
            let inner = candidates.into_iter().next();
            inner.ok_or("o pacote não tem manifest.json — não é uma extensão")?
        };

        let mut extension = read_extension(&root).ok_or("manifest.json da extensão inválido")?;
        // Manifests from the store often have no `key`, so the id may
        // have fallen back to the staging folder name. Recover the real
        // id from the package file name (<id>.crx) or derive a stable
        // folder name from the extension name.
        let valid_id = |candidate: &str| {
            candidate.len() == 32 && candidate.chars().all(|c| ('a'..='p').contains(&c))
        };
        if !valid_id(&extension.id) {
            let stem = file
                .file_stem()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            extension.id = if valid_id(&stem) {
                stem
            } else {
                let slug: String = extension
                    .name
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                    .collect();
                let slug = slug.trim_matches('-').to_string();
                let base = if slug.is_empty() { "extensao" } else { &slug };
                // Hash suffix: two same-named extensions must not
                // silently overwrite each other.
                use std::collections::hash_map::DefaultHasher;
                use std::hash::{Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                extension.name.hash(&mut hasher);
                extension.version.hash(&mut hasher);
                format!("{base}-{:08x}", hasher.finish() as u32)
            };
        }
        let destination = extensions_dir.join(&extension.id);
        if destination != root {
            // Atomic-ish swap: keep the old version until the new one
            // is in place, restore it if the move fails.
            let backup = extensions_dir.join(format!(
                ".backup-{}-{}",
                extension.id,
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&backup);
            let had_old = destination.exists();
            if had_old {
                std::fs::rename(&destination, &backup).map_err(|e| {
                    format!("não consegui fazer backup da versão anterior: {e}")
                })?;
            }
            let moved = std::fs::rename(&root, &destination)
                .or_else(|_| copy_dir_all(&root, &destination));
            if let Err(e) = moved {
                let _ = std::fs::remove_dir_all(&destination);
                if had_old {
                    let _ = std::fs::rename(&backup, &destination);
                }
                return Err(format!("não consegui guardar a extensão: {e}"));
            }
            let _ = std::fs::remove_dir_all(&backup);
        }
        read_extension(&destination).ok_or_else(|| "extensão instalada mas ilegível".to_string())
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}


fn copy_dir_all(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn install_zip_without_manifest_key() {
        let dir = std::env::temp_dir().join(format!("muse-ext-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("fnalonmlenogoaknbeikifdbaokkhmjj.crx");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                br#"{"manifest_version":3,"name":"Gerar DANFe/DACTe","version":"3.12.2","action":{"default_popup":"popup.html"}}"#,
            )
            .unwrap();
            zip.start_file("popup.html", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"<html></html>").unwrap();
            zip.finish().unwrap();
        }
        let extensions_dir = dir.join("Extensoes");
        let installed = install_from_file(&zip_path, &extensions_dir).unwrap();
        assert_eq!(installed.id, "fnalonmlenogoaknbeikifdbaokkhmjj");
        assert!(extensions_dir
            .join("fnalonmlenogoaknbeikifdbaokkhmjj/manifest.json")
            .exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_crx3_with_real_header() {
        // Synthetic CRX3 in the real store format (magic, version=3,
        // header length, protobuf-ish header bytes, then the ZIP):
        // preview must strip the header by parsing it, not scanning.
        let dir = std::env::temp_dir().join(format!("muse-ext-crx3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut zip_bytes = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut zip_bytes));
            zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(
                br#"{"manifest_version":3,"name":"Muse from Meta","version":"2.1.113","permissions":["storage","sidePanel","tabs"]}"#,
            )
            .unwrap();
            zip.finish().unwrap();
        }
        let header = [0x12u8, 0x04, b'P', b'K', 0x03, 0x04]; // fake PK inside header
        let mut crx = Vec::new();
        crx.extend_from_slice(b"Cr24");
        crx.extend_from_slice(&3u32.to_le_bytes());
        crx.extend_from_slice(&(header.len() as u32).to_le_bytes());
        crx.extend_from_slice(&header);
        crx.extend_from_slice(&zip_bytes);
        let crx_path = dir.join("jnakhhjmpmoohbjgfccbccfoifnmbdjd.crx");
        std::fs::write(&crx_path, &crx).unwrap();
        let preview = preview_package(&crx_path).unwrap();
        assert_eq!(preview.name, "Muse from Meta");
        assert_eq!(preview.version, "2.1.113");
        assert!(preview.permissions.iter().any(|p| p == "tabs"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn translate_msg_name(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    manifest: &serde_json::Value,
    raw: &str,
) -> String {
    use std::io::Read;
    let Some(key) = raw
        .strip_prefix("__MSG_")
        .and_then(|r| r.strip_suffix("__"))
    else {
        return raw.to_string();
    };
    let locale = manifest
        .get("default_locale")
        .and_then(|v| v.as_str())
        .unwrap_or("en");
    for candidate in [
        format!("_locales/{locale}/messages.json"),
        "_locales/pt_BR/messages.json".to_string(),
        "_locales/en/messages.json".to_string(),
    ] {
        if let Ok(mut entry) = archive.by_name(&candidate) {
            let mut text = String::new();
            if entry.take(1024 * 1024).read_to_string(&mut text).is_ok() {
                if let Ok(messages) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(message) = messages
                        .get(key)
                        .and_then(|v| v.get("message"))
                        .and_then(|v| v.as_str())
                    {
                        return message.to_string();
                    }
                }
            }
        }
    }
    raw.to_string()
}
