use crate::config::AppConfig;
use crate::notify;
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use tracing::{error, info, warn};

const RELEASES_API: &str = "https://api.github.com/repos/pecora31/phone-link/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/pecora31/phone-link/releases";
const ASSET_NAME: &str = "transfile-receiver.exe";

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    url: String,
    browser_download_url: String,
}

pub enum UpdateOutcome {
    UpToDate(String),
    Restarting(String),
    OpenedBrowser(String),
}

pub fn cleanup_old_executable() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("exe.old");
        if old.exists() {
            let _ = fs::remove_file(old);
        }
    }
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote_tag: &str, current_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current_version)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn check_and_apply(cfg: &AppConfig) -> Result<UpdateOutcome> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("TransFile-Windows")
        .build()?;

    let mut req = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json");
    if let Some(tok) = cfg.github_token.as_deref().filter(|t| !t.trim().is_empty()) {
        req = req.bearer_auth(tok.trim());
    }

    let resp = req.send().context("GitHub request failed")?;
    if resp.status().as_u16() == 404 || resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
        let _ = open::that(RELEASES_PAGE);
        return Ok(UpdateOutcome::OpenedBrowser("Opened GitHub Releases".into()));
    }
    if !resp.status().is_success() {
        return Err(anyhow!("GitHub HTTP {}", resp.status()));
    }

    let release: GithubRelease = resp.json().context("Invalid GitHub response")?;
    let current = env!("CARGO_PKG_VERSION");

    if !is_newer(&release.tag_name, current) {
        return Ok(UpdateOutcome::UpToDate(format!("v{current}")));
    }

    let Some(asset) = release.assets.iter().find(|a| a.name == ASSET_NAME) else {
        let _ = open::that(&release.html_url);
        return Ok(UpdateOutcome::OpenedBrowser(release.tag_name));
    };

    notify::show_toast(
        cfg.show_notifications,
        "Updating",
        &format!("Downloading {}", release.tag_name),
    );

    let exe_path = std::env::current_exe().context("Cannot locate current executable")?;
    let new_path = exe_path.with_extension("exe.new");
    let old_path = exe_path.with_extension("exe.old");

    download_asset(&client, asset, cfg.github_token.as_deref(), &new_path)?;

    if old_path.exists() {
        let _ = fs::remove_file(&old_path);
    }
    fs::rename(&exe_path, &old_path).context("Failed to stage old executable")?;
    if let Err(e) = fs::rename(&new_path, &exe_path) {
        let _ = fs::rename(&old_path, &exe_path);
        return Err(anyhow!("Failed to activate new executable: {e}"));
    }

    info!("Updated to {}, restarting...", release.tag_name);
    Command::new(&exe_path)
        .spawn()
        .context("Failed to launch updated executable")?;

    Ok(UpdateOutcome::Restarting(release.tag_name))
}

fn download_asset(
    client: &reqwest::blocking::Client,
    asset: &GithubAsset,
    github_token: Option<&str>,
    dest: &PathBuf,
) -> Result<()> {
    let mut resp = if let Some(tok) = github_token.filter(|t| !t.trim().is_empty()) {
        client
            .get(&asset.url)
            .header("Accept", "application/octet-stream")
            .bearer_auth(tok.trim())
            .send()?
    } else {
        client.get(&asset.browser_download_url).send()?
    };

    if !resp.status().is_success() {
        return Err(anyhow!("Download failed: HTTP {}", resp.status()));
    }

    let mut file = fs::File::create(dest)?;
    std::io::copy(&mut resp, &mut file)?;
    file.flush()?;
    Ok(())
}

pub fn check_in_background(cfg: AppConfig, on_restart: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || match check_and_apply(&cfg) {
        Ok(UpdateOutcome::UpToDate(ver)) => {
            notify::show_toast(cfg.show_notifications, "Up to date", &ver);
        }
        Ok(UpdateOutcome::OpenedBrowser(msg)) => {
            warn!("Update check fell back to browser: {msg}");
            notify::show_toast(cfg.show_notifications, "GitHub", &msg);
        }
        Ok(UpdateOutcome::Restarting(ver)) => {
            notify::show_toast(cfg.show_notifications, "Updated", &ver);
            on_restart();
        }
        Err(e) => {
            error!("Update check failed: {e}");
            notify::show_toast(cfg.show_notifications, "Update failed", &e.to_string());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_tags() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
    }
}
