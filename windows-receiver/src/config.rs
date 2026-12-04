use anyhow::{Context, Result};
use rand::{distributions::Alphanumeric, Rng};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub port: u16,
    pub discovery_port: u16,
    pub token: String,
    pub save_dir: PathBuf,
    pub clipboard_cache_dir: PathBuf,
    pub image_clipboard_mode: ImageClipboardMode,
    pub show_notifications: bool,
    #[serde(default)]
    pub github_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageClipboardMode {
    Bitmap,
    File,
}

impl Default for ImageClipboardMode {
    fn default() -> Self {
        Self::Bitmap
    }
}

impl AppConfig {
    pub fn config_file_path() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("TransFile").join("config.json")
    }

    pub fn default_save_dir() -> PathBuf {
        let desktop = dirs::desktop_dir().unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Desktop")
        });
        desktop.join("Phone files")
    }

    pub fn default_clipboard_cache_dir() -> PathBuf {
        let local = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir);
        local.join("TransFile").join("clipboard_cache")
    }

    pub fn generate_token() -> String {
        rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(32)
            .map(char::from)
            .collect()
    }

    pub fn load_or_create() -> Result<Self> {
        let path = Self::config_file_path();
        if path.exists() {
            let raw = fs::read_to_string(&path)
                .with_context(|| format!("Failed to read config at {}", path.display()))?;
            let cfg: Self = serde_json::from_str(&raw)
                .with_context(|| format!("Failed to parse config at {}", path.display()))?;
            cfg.ensure_dirs()?;
            return Ok(cfg);
        }

        let cfg = Self {
            port: 8787,
            discovery_port: 8788,
            token: Self::generate_token(),
            save_dir: Self::default_save_dir(),
            clipboard_cache_dir: Self::default_clipboard_cache_dir(),
            image_clipboard_mode: ImageClipboardMode::Bitmap,
            show_notifications: true,
            github_token: None,
        };
        cfg.save()?;
        cfg.ensure_dirs()?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_file_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(&path, json)?;
        Ok(())
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.save_dir)
            .with_context(|| format!("Failed to create save_dir {}", self.save_dir.display()))?;
        fs::create_dir_all(&self.clipboard_cache_dir).with_context(|| {
            format!(
                "Failed to create clipboard_cache_dir {}",
                self.clipboard_cache_dir.display()
            )
        })?;
        Ok(())
    }
}
