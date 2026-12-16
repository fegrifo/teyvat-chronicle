#![allow(dead_code)]

use serde::Deserialize;

/// Current compiled launcher version from `Cargo.toml`.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default GitHub repository slug (`owner/repo`) used for self-updates when not overridden.
pub const DEFAULT_UPDATE_REPO: &str = "teyvat-chronicle/teyvat-chronicle";

/// Result of comparing the local launcher version against a remote release tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate {
        current: String,
    },
    UpdateAvailable {
        current: String,
        latest: String,
        download_url: Option<String>,
    },
}

#[derive(Debug, Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct ReleasePayload {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

/// Build the GitHub Releases API URL (or accept a direct custom manifest URL).
pub fn resolve_release_api_url(repo_or_url: Option<&str>) -> String {
    let raw = repo_or_url.unwrap_or(DEFAULT_UPDATE_REPO).trim();
    if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://api.github.com/repos/{raw}/releases/latest")
    }
}

/// Parse a semver-like tag (`v0.2.0` or `0.2.0`) into `(major, minor, patch)`.
pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches('v');
    let mut parts = clean.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split('-').next()?.parse().ok()?;
    Some((major, minor, patch))
}

/// Compare `current_tag` against `latest_tag` to determine if a self-update is available.
pub fn compare_versions(current_tag: &str, latest_tag: &str) -> Option<UpdateCheck> {
    let cur = parse_semver(current_tag)?;
    let lat = parse_semver(latest_tag)?;
    if lat > cur {
        Some(UpdateCheck::UpdateAvailable {
            current: current_tag.to_string(),
            latest: latest_tag.to_string(),
            download_url: None,
        })
    } else {
        Some(UpdateCheck::UpToDate {
            current: current_tag.to_string(),
        })
    }
}

/// Parse a GitHub Releases JSON response and match the current platform's binary asset.
pub fn check_release_json(current_tag: &str, release_json: &str) -> Result<UpdateCheck, String> {
    let payload: ReleasePayload =
        serde_json::from_str(release_json).map_err(|e| format!("invalid release json: {e}"))?;
    let mut check = compare_versions(current_tag, &payload.tag_name)
        .ok_or_else(|| format!("invalid semver tag: {}", payload.tag_name))?;

    if let UpdateCheck::UpdateAvailable {
        ref mut download_url,
        ..
    } = check
    {
        let target_asset = platform_asset_name();
        *download_url = payload
            .assets
            .into_iter()
            .find(|a| a.name == target_asset)
            .map(|a| a.browser_download_url);
    }
    Ok(check)
}

/// Return the expected release asset name for the current OS/architecture.
pub fn platform_asset_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "teyvat-launcher-windows-x86_64.zip"
    } else {
        "teyvat-launcher-linux-x86_64.tar.gz"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_github_or_custom_url_and_parses_release_json() {
        assert_eq!(
            resolve_release_api_url(Some("owner/teyvat-chronicle")),
            "https://api.github.com/repos/owner/teyvat-chronicle/releases/latest"
        );
        assert_eq!(
            resolve_release_api_url(Some("https://mirror.example.org/latest.json")),
            "https://mirror.example.org/latest.json"
        );

        let asset = platform_asset_name();
        let json = format!(
            r#"{{
                "tag_name": "v0.2.0",
                "assets": [
                    {{ "name": "{asset}", "browser_download_url": "https://example.com/{asset}" }}
                ]
            }}"#
        );
        let check = check_release_json("0.1.0", &json).expect("parse release");
        assert_eq!(
            check,
            UpdateCheck::UpdateAvailable {
                current: "0.1.0".to_string(),
                latest: "v0.2.0".to_string(),
                download_url: Some(format!("https://example.com/{asset}")),
            }
        );
    }
}
