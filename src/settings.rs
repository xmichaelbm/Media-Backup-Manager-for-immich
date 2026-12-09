//! Persistent application settings (server, API key, language).
//!
//! On Windows the API key is stored encrypted with DPAPI; on other platforms
//! it is stored as plaintext in a file with `0600` permissions.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SavedSettings {
    pub server: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_key_dpapi: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default, skip_serializing)]
    pub english: Option<bool>,
}

pub fn normalized_language(settings: &SavedSettings) -> &'static str {
    match settings.language.as_deref() {
        Some("en") => "en",
        Some("de") => "de",
        _ if settings.english == Some(true) => "en",
        _ => "de",
    }
}

#[cfg(windows)]
fn protect_api_key(api_key: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::ptr::{null, null_mut};
    use winapi::shared::minwindef::DWORD;
    use winapi::um::dpapi::CryptProtectData;
    use winapi::um::winbase::LocalFree;
    use winapi::um::wincrypt::DATA_BLOB;
    const CRYPTPROTECT_UI_FORBIDDEN: DWORD = 0x1;

    let mut input = api_key.as_bytes().to_vec();
    let mut input_blob = DATA_BLOB {
        cbData: input.len() as DWORD,
        pbData: input.as_mut_ptr(),
    };
    let mut output_blob = DATA_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &mut input_blob,
            null(),
            null_mut(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output_blob,
        )
    };
    if ok == 0 {
        return Err("Windows DPAPI could not encrypt the API key.".to_string());
    }

    let encrypted = unsafe {
        std::slice::from_raw_parts(output_blob.pbData, output_blob.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(output_blob.pbData as *mut _);
    }
    Ok(STANDARD.encode(encrypted))
}

#[cfg(not(windows))]
fn protect_api_key(_api_key: &str) -> Result<String, String> {
    Err("DPAPI encryption is only available on Windows.".to_string())
}

#[cfg(windows)]
fn unprotect_api_key(encoded: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::ptr::null_mut;
    use winapi::shared::minwindef::DWORD;
    use winapi::um::dpapi::CryptUnprotectData;
    use winapi::um::winbase::LocalFree;
    use winapi::um::wincrypt::DATA_BLOB;
    const CRYPTPROTECT_UI_FORBIDDEN: DWORD = 0x1;

    let mut encrypted = STANDARD
        .decode(encoded)
        .map_err(|e| format!("Invalid encrypted API key: {e}"))?;
    let mut input_blob = DATA_BLOB {
        cbData: encrypted.len() as DWORD,
        pbData: encrypted.as_mut_ptr(),
    };
    let mut output_blob = DATA_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &mut input_blob,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output_blob,
        )
    };
    if ok == 0 {
        return Err(
            "Windows DPAPI could not decrypt the API key for this Windows user.".to_string(),
        );
    }

    let decrypted = unsafe {
        std::slice::from_raw_parts(output_blob.pbData, output_blob.cbData as usize).to_vec()
    };
    unsafe {
        LocalFree(output_blob.pbData as *mut _);
    }
    String::from_utf8(decrypted).map_err(|e| format!("Decrypted API key is not valid UTF-8: {e}"))
}

#[cfg(not(windows))]
fn unprotect_api_key(_encoded: &str) -> Result<String, String> {
    Err("DPAPI decryption is only available on Windows.".to_string())
}

#[cfg(windows)]
fn settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Media_Backup_Manager")
            .join("settings.json"),
    )
}

#[cfg(not(windows))]
fn settings_path() -> Option<PathBuf> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;

    Some(
        config_dir
            .join("Media_Backup_Manager")
            .join("settings.json"),
    )
}

#[cfg(windows)]
fn legacy_settings_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(
        PathBuf::from(appdata)
            .join("Immich_Backup_Manager")
            .join("settings.json"),
    )
}

#[cfg(not(windows))]
fn legacy_settings_path() -> Option<PathBuf> {
    None
}

pub fn load_saved_settings() -> SavedSettings {
    let Some(path) = settings_path() else {
        return SavedSettings::default();
    };

    let (data, migrated_from_legacy) = match fs::read_to_string(&path) {
        Ok(data) => (data, false),
        Err(_) => {
            let Some(old_path) = legacy_settings_path() else {
                return SavedSettings::default();
            };
            let Ok(data) = fs::read_to_string(&old_path) else {
                return SavedSettings::default();
            };
            (data, true)
        }
    };

    let mut settings: SavedSettings = serde_json::from_str(&data).unwrap_or_default();

    if !settings.api_key_dpapi.trim().is_empty() {
        settings.api_key = unprotect_api_key(&settings.api_key_dpapi).unwrap_or_default();
        if migrated_from_legacy && !settings.api_key.trim().is_empty() {
            let _ = save_settings(
                &settings.server,
                &settings.api_key,
                normalized_language(&settings),
            );
        }
        return settings;
    }

    // Automatic one-time migration from older plaintext settings.
    if !settings.api_key.trim().is_empty() {
        let plaintext_key = settings.api_key.clone();
        if let Ok(encrypted) = protect_api_key(&plaintext_key) {
            settings.api_key_dpapi = encrypted;
            settings.api_key.clear();
            if let Ok(json) = serde_json::to_string_pretty(&settings) {
                let _ = fs::write(&path, json);
            }
            settings.api_key = plaintext_key;
        }
    }

    if migrated_from_legacy && !settings.api_key.trim().is_empty() {
        let _ = save_settings(
            &settings.server,
            &settings.api_key,
            normalized_language(&settings),
        );
    }

    settings
}

pub fn save_settings(server: &str, api_key: &str, language: &str) -> Result<(), String> {
    let path = settings_path().ok_or_else(|| {
        if cfg!(windows) {
            "APPDATA-Ordner wurde nicht gefunden.".to_string()
        } else {
            "Linux-Konfigurationsordner konnte nicht bestimmt werden.".to_string()
        }
    })?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    #[cfg(windows)]
    let settings = SavedSettings {
        server: server.to_string(),
        api_key: String::new(),
        api_key_dpapi: protect_api_key(api_key)?,
        language: Some(language.to_string()),
        english: None,
    };

    #[cfg(not(windows))]
    let settings = SavedSettings {
        server: server.to_string(),
        api_key: api_key.to_string(),
        api_key_dpapi: String::new(),
        language: Some(language.to_string()),
        english: None,
    };

    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }

    Ok(())
}

pub fn delete_saved_settings() -> Result<(), String> {
    let Some(path) = settings_path() else {
        return Ok(());
    };

    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_prefers_explicit_setting_over_legacy_flag() {
        let mut settings = SavedSettings::default();
        settings.language = Some("de".to_string());
        settings.english = Some(true);
        assert_eq!(normalized_language(&settings), "de");

        settings.language = None;
        assert_eq!(normalized_language(&settings), "en");
    }
}
