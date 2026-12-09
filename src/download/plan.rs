//! Pure download planning: target folders, file names and de-duplication.
//!
//! Everything here works on plain data with no I/O and no threads, so it can
//! be tested in isolation. The download engine (worker threads, channels)
//! lives in `main.rs` for now and consumes the plan produced here.

use crate::immich::model::Asset;
use std::collections::HashMap;

#[derive(Clone)]
pub struct DownloadJob {
    pub asset: Asset,
    pub folder_name: String,
    pub group_name: String,
    pub album_position: Option<(usize, usize)>,
    pub output_file_name: String,
}

/// Replaces characters that are invalid in file names on common platforms
/// (and control characters) with underscores, trims trailing dots/spaces.
pub fn sanitize_file_name(name: &str) -> String {
    let bad = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let mut out: String = name
        .chars()
        .map(|c| if bad.contains(&c) || c < ' ' { '_' } else { c })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    if out.is_empty() {
        "Unbenannt".to_string()
    } else {
        out
    }
}

/// Mandatory queue preparation before parallel downloads:
///
/// 1. The same Immich asset is processed at most once per target folder —
///    an asset shared between several selected albums is downloaded once
///    into each album's folder.
/// 2. Distinct assets with the same original file name in the same folder
///    are all kept, but receive unique output file names so parallel
///    workers can never write over each other. Jobs are sorted first, so
///    the assignment of canonical vs. suffixed names is deterministic
///    across runs.
pub fn deduplicate_queue_jobs(jobs: Vec<DownloadJob>) -> Vec<DownloadJob> {
    // Dieselbe Immich-Datei darf pro Zielordner nur einmal verarbeitet werden.
    // Verschiedene Assets mit gleichem Originalnamen bleiben erhalten; ihre
    // Zielnamen werden unten eindeutig gemacht.
    let mut by_asset_and_folder: HashMap<String, DownloadJob> = HashMap::new();

    for job in jobs {
        let key = format!("{}|{}", job.folder_name.to_lowercase(), job.asset.id);
        match by_asset_and_folder.get(&key) {
            Some(existing) if existing.asset.file_size_in_byte >= job.asset.file_size_in_byte => {}
            _ => {
                by_asset_and_folder.insert(key, job);
            }
        }
    }

    // Deterministische Reihenfolge: Die HashMap-Iteration ist zufällig, ohne
    // Sortierung könnte zwischen Läufen wechseln, welcher Asset den
    // Originalnamen behält und welcher einen Suffix erhält.
    let mut ordered: Vec<DownloadJob> = by_asset_and_folder.into_values().collect();
    ordered.sort_by(|a, b| {
        (
            a.folder_name.to_lowercase(),
            a.asset.local_date_time.clone(),
            a.asset.id.clone(),
        )
            .cmp(&(
                b.folder_name.to_lowercase(),
                b.asset.local_date_time.clone(),
                b.asset.id.clone(),
            ))
    });

    let mut used_paths = std::collections::HashSet::new();
    let mut result = Vec::new();
    for mut job in ordered {
        let original_name = sanitize_file_name(&job.asset.file_name());
        let (stem, extension) = match original_name.rsplit_once('.') {
            Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
                (stem.to_string(), format!(".{}", extension))
            }
            _ => (original_name.clone(), String::new()),
        };
        let mut file_name = original_name;
        let mut suffix = 0;
        loop {
            let path_key = format!(
                "{}\\{}",
                job.folder_name.to_lowercase(),
                file_name.to_lowercase()
            );
            if used_paths.insert(path_key) {
                break;
            }
            suffix += 1;
            let extra = if suffix == 1 {
                job.asset.id.clone()
            } else {
                format!("{}-{}", job.asset.id, suffix)
            };
            file_name = format!("{}_{}{}", stem, extra, extension);
        }
        job.output_file_name = file_name;
        result.push(job);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(asset_id: &str, folder_name: &str) -> DownloadJob {
        DownloadJob {
            asset: Asset {
                id: asset_id.to_string(),
                original_file_name: "photo.jpg".to_string(),
                device_asset_id: String::new(),
                asset_type: "IMAGE".to_string(),
                checksum: "same-checksum".to_string(),
                local_date_time: "2026-01-01T00:00:00Z".to_string(),
                file_size_in_byte: 100,
            },
            folder_name: folder_name.to_string(),
            group_name: folder_name.to_string(),
            album_position: None,
            output_file_name: String::new(),
        }
    }

    #[test]
    fn keeps_duplicate_asset_in_each_album_folder() {
        let jobs = vec![job("asset-1", "Album A"), job("asset-1", "Album B")];

        let planned = deduplicate_queue_jobs(jobs);
        assert_eq!(planned.len(), 2);
        assert_eq!(planned[0].output_file_name, "photo.jpg");
        assert_eq!(planned[1].output_file_name, "photo.jpg");
    }

    #[test]
    fn removes_duplicate_asset_within_one_album_folder() {
        let jobs = vec![job("asset-1", "Album A"), job("asset-1", "Album A")];

        assert_eq!(deduplicate_queue_jobs(jobs).len(), 1);
    }

    #[test]
    fn keeps_distinct_assets_with_same_original_filename() {
        let first = job("asset-1", "Album A");
        let mut second = job("asset-2", "Album A");
        second.asset.local_date_time = "2026-01-02T00:00:00Z".to_string();

        let jobs = deduplicate_queue_jobs(vec![first, second]);

        assert_eq!(jobs.len(), 2);
        assert_ne!(jobs[0].output_file_name, jobs[1].output_file_name);
    }

    #[test]
    fn name_assignment_is_deterministic_across_runs() {
        // Insertion order reversed must not change who gets the suffix.
        let mut first = job("asset-1", "Album A");
        first.asset.local_date_time = "2026-01-01T00:00:00Z".to_string();
        let mut second = job("asset-2", "Album A");
        second.asset.local_date_time = "2026-01-02T00:00:00Z".to_string();

        let a = deduplicate_queue_jobs(vec![first.clone(), second.clone()]);
        let b = deduplicate_queue_jobs(vec![second, first]);

        let names_a: Vec<&str> = a.iter().map(|j| j.output_file_name.as_str()).collect();
        let names_b: Vec<&str> = b.iter().map(|j| j.output_file_name.as_str()).collect();
        assert_eq!(names_a, names_b);
        assert_eq!(names_a[0], "photo.jpg");
        assert_eq!(names_a[1], "photo_asset-2.jpg");
    }

    #[test]
    fn sanitizes_invalid_characters() {
        assert_eq!(sanitize_file_name("a<b>:c?.jpg"), "a_b__c_.jpg");
        assert_eq!(sanitize_file_name("   "), "Unbenannt");
    }
}
