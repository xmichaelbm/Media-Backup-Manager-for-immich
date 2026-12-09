//! Data types mirroring the Immich API resources used by this app.

use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Clone, Deserialize)]
pub struct Album {
    pub id: String,
    #[serde(rename = "albumName")]
    pub album_name: String,
    #[serde(rename = "assetCount", default)]
    pub asset_count: usize,
    #[serde(default)]
    pub shared: bool,
    #[serde(rename = "albumThumbnailAssetId", default)]
    pub album_thumbnail_asset_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub id: String,
    #[serde(rename = "originalFileName", default)]
    pub original_file_name: String,
    #[serde(rename = "deviceAssetId", default)]
    pub device_asset_id: String,
    #[serde(rename = "type", default)]
    pub asset_type: String,
    #[serde(default)]
    pub checksum: String,
    #[serde(rename = "localDateTime", default)]
    pub local_date_time: String,
    #[serde(rename = "fileSizeInByte", default)]
    pub file_size_in_byte: i64,
}

impl Asset {
    /// Best-effort file name for the downloaded copy of this asset.
    pub fn file_name(&self) -> String {
        if !self.original_file_name.trim().is_empty() {
            return Path::new(&self.original_file_name)
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_else(|| self.original_file_name.clone());
        }
        if !self.device_asset_id.trim().is_empty() {
            return Path::new(&self.device_asset_id)
                .file_name()
                .map(|x| x.to_string_lossy().to_string())
                .unwrap_or_else(|| self.device_asset_id.clone());
        }
        format!("{}.bin", self.id)
    }

    /// Year used for "by year" folder grouping, falling back to digits in
    /// the file name and finally to "Unbekannt".
    pub fn year(&self) -> String {
        let dt = self.local_date_time.trim();
        if dt.len() >= 4 && dt.chars().take(4).all(|c| c.is_ascii_digit()) {
            return dt[0..4].to_string();
        }
        let name = self.file_name();
        let digits: String = name.chars().filter(|c| c.is_ascii_digit()).collect();
        for i in 0..digits.len().saturating_sub(3) {
            let part = &digits[i..i + 4];
            if let Ok(year) = part.parse::<i32>() {
                if (1900..=2100).contains(&year) {
                    return part.to_string();
                }
            }
        }
        "Unbekannt".to_string()
    }
}

#[derive(PartialEq, Clone, Copy)]
pub enum MediaMode {
    All,
    Photos,
    Videos,
}

impl MediaMode {
    pub fn matches(self, asset: &Asset) -> bool {
        match self {
            MediaMode::All => true,
            MediaMode::Photos => asset.asset_type == "IMAGE",
            MediaMode::Videos => asset.asset_type == "VIDEO",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(original_file_name: &str, local_date_time: &str) -> Asset {
        Asset {
            id: "asset-1".to_string(),
            original_file_name: original_file_name.to_string(),
            device_asset_id: String::new(),
            asset_type: "IMAGE".to_string(),
            checksum: String::new(),
            local_date_time: local_date_time.to_string(),
            file_size_in_byte: 0,
        }
    }

    #[test]
    fn year_uses_local_date_time_when_present() {
        assert_eq!(asset("x.jpg", "2021-05-05T10:00:00Z").year(), "2021");
    }

    #[test]
    fn year_falls_back_to_unknown() {
        assert_eq!(asset("x.jpg", "").year(), "Unbekannt");
    }

    #[test]
    fn file_name_strips_paths() {
        assert_eq!(asset("a/b/c.jpg", "").file_name(), "c.jpg");
    }
}
