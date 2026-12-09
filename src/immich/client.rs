//! Blocking HTTP client for the Immich API.
//!
//! One `ImmichClient` bundles the validated base URL, the API key and a
//! `reqwest::blocking::Client` (10-minute timeout, same as before). It is
//! cheap to clone for worker threads.

use super::model::Album;
use reqwest::blocking::Client;
use reqwest::header::{CONTENT_RANGE, RANGE};
use serde_json::json;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub struct ImmichClient {
    base: String,
    api_key: String,
    http: Client,
}

impl ImmichClient {
    /// Validates the server address and API key (with the same error
    /// messages the UI previously produced) and builds the HTTP client.
    pub fn new(server: &str, api_key: &str) -> Result<Self, String> {
        let s = server.trim().trim_end_matches('/').to_string();
        let base = if s.is_empty() {
            return Err("Bitte Immich-Serveradresse eingeben.".to_string());
        } else if s.starts_with("http://") || s.starts_with("https://") {
            s
        } else {
            format!("http://{}", s)
        };

        let key = api_key.trim();
        if key.is_empty() {
            return Err("Bitte API-Key eingeben.".to_string());
        }

        let http = Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| e.to_string())?;

        Ok(Self {
            base,
            api_key: key.to_string(),
            http,
        })
    }

    pub fn albums(&self) -> Result<Vec<Album>, String> {
        let resp = self
            .http
            .get(format!("{}/api/albums", self.base))
            .header("x-api-key", &self.api_key)
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        resp.json().map_err(|e| e.to_string())
    }

    /// Raw album detail; returns `None` on any transport or parse error,
    /// matching the previous fire-and-forget thumbnail fallback behavior.
    pub fn album_detail(&self, album_id: &str) -> Option<serde_json::Value> {
        self.http
            .get(format!("{}/api/albums/{}", self.base, album_id))
            .header("x-api-key", &self.api_key)
            .send()
            .and_then(|r| r.error_for_status())
            .ok()
            .and_then(|r| r.json::<serde_json::Value>().ok())
    }

    /// Resolves a usable thumbnail asset id for an album: the album's own
    /// thumbnail id if set, otherwise the id of its first asset.
    pub fn album_thumbnail_id(&self, album_id: &str) -> Option<String> {
        self.album_detail(album_id).and_then(|value| {
            value
                .get("albumThumbnailAssetId")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .or_else(|| {
                    value
                        .get("assets")
                        .and_then(|x| x.as_array())
                        .and_then(|items| items.first())
                        .and_then(|asset| asset.get("id"))
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                })
        })
    }

    pub fn thumbnail_bytes(&self, asset_id: &str) -> Result<Vec<u8>, String> {
        let resp = self
            .http
            .get(format!(
                "{}/api/assets/{}/thumbnail?size=thumbnail",
                self.base, asset_id
            ))
            .header("x-api-key", &self.api_key)
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        let bytes = resp.bytes().map_err(|e| e.to_string())?;
        Ok(bytes.to_vec())
    }

    /// Paged metadata search; returns the raw JSON response so callers keep
    /// their specific error messages when interpreting it.
    pub fn search_metadata(&self, body: &serde_json::Value) -> Result<serde_json::Value, String> {
        let resp = self
            .http
            .post(format!("{}/api/search/metadata", self.base))
            .header("x-api-key", &self.api_key)
            .json(body)
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        resp.json().map_err(|e| e.to_string())
    }

    /// Size of the remote original via HEAD, falling back to a 1-byte
    /// ranged GET (`Content-Range`) and finally to `Content-Length`.
    pub fn remote_original_size(&self, asset_id: &str) -> Option<u64> {
        let url = format!("{}/api/assets/{}/original", self.base, asset_id);

        // Zuerst HEAD versuchen: schnell und ohne Dateidaten.
        if let Ok(response) = self
            .http
            .head(&url)
            .header("x-api-key", &self.api_key)
            .send()
        {
            if response.status().is_success() {
                if let Some(len) = response.content_length() {
                    if len > 0 {
                        return Some(len);
                    }
                }
            }
        }

        // Falls HEAD nicht unterstützt wird: nur das erste Byte anfordern.
        // Aus "Content-Range: bytes 0-0/GESAMT" lässt sich die echte
        // Größe bestimmen, ohne die komplette Datei herunterzuladen.
        if let Ok(response) = self
            .http
            .get(&url)
            .header("x-api-key", &self.api_key)
            .header(RANGE, "bytes=0-0")
            .send()
        {
            if response.status().is_success()
                || response.status() == reqwest::StatusCode::PARTIAL_CONTENT
            {
                if let Some(value) = response.headers().get(CONTENT_RANGE) {
                    if let Ok(text) = value.to_str() {
                        if let Some(total) = text.rsplit('/').next() {
                            if total != "*" {
                                if let Ok(size) = total.parse::<u64>() {
                                    if size > 0 {
                                        return Some(size);
                                    }
                                }
                            }
                        }
                    }
                }

                // Manche Server ignorieren Range und liefern bei GET trotzdem
                // einen korrekten Content-Length-Header.
                if let Some(len) = response.content_length() {
                    if len > 1 {
                        return Some(len);
                    }
                }
            }
        }

        None
    }

    /// Downloads the original asset to `target_path` with up to three
    /// attempts; removes a partial file after the final failure.
    pub fn download_original(&self, asset_id: &str, target_path: &Path) -> Result<(), String> {
        let url = format!("{}/api/assets/{}/original", self.base, asset_id);
        let mut last_error = String::from("unbekannter Downloadfehler");

        for attempt in 0..3 {
            let result = self
                .http
                .get(&url)
                .header("x-api-key", &self.api_key)
                .send()
                .and_then(|r| r.error_for_status());

            match result {
                Ok(mut response) => match fs::File::create(target_path) {
                    Ok(mut file) => match response.copy_to(&mut file) {
                        Ok(_) => return Ok(()),
                        Err(error) => last_error = error.to_string(),
                    },
                    Err(error) => return Err(error.to_string()),
                },
                Err(error) => last_error = error.to_string(),
            }

            if attempt < 2 {
                thread::sleep(Duration::from_millis(250 * (attempt + 1) as u64));
            }
        }

        let _ = fs::remove_file(target_path);
        Err(last_error)
    }
}

/// Extracts `(items, nextPage)` from a metadata search response, handling
/// both the wrapped `assets` shape and the flat shape.
pub fn search_items_and_next(
    value: &serde_json::Value,
) -> (serde_json::Value, Option<serde_json::Value>) {
    if let Some(assets) = value.get("assets") {
        (
            assets.get("items").cloned().unwrap_or_else(|| json!([])),
            assets.get("nextPage").cloned(),
        )
    } else {
        (
            value.get("items").cloned().unwrap_or_else(|| json!([])),
            value.get("nextPage").cloned(),
        )
    }
}

pub fn parse_next_page(value: Option<serde_json::Value>) -> Option<i64> {
    match value {
        Some(serde_json::Value::Number(n)) => n.as_i64(),
        Some(serde_json::Value::String(s)) => s.parse::<i64>().ok(),
        _ => None,
    }
}
