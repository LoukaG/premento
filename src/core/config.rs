//! App settings, loaded from (and first written to) `config.toml`.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::paths::{app_config_dir, config_path};
use crate::features::providers::ProviderConfig;
use crate::features::providers::config::{default_providers, legacy_args};

/// Format version of the config files written now. Older ones have none.
const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Follow the OS.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Keeps files that already have model options from being migrated again.
    #[serde(default)]
    version: u32,
    #[serde(default)]
    pub theme: Theme,
    /// Whether the home page moves.
    #[serde(default = "default_animations")]
    pub animations: bool,
    /// Name of the provider selected at startup.
    #[serde(default)]
    pub default_provider: Option<String>,
    /// Diff is truncated beyond this many characters before being sent to the LLM.
    #[serde(default = "default_max_diff")]
    pub max_diff_chars: usize,
    /// Kill the LLM process after this many seconds.
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    /// Maximum number of PRs returned per GitHub search query.
    #[serde(default = "default_limit")]
    pub search_limit: u32,
    /// Command that opens a terminal running `{script}` (the Ask tab). Empty: Terminal.app on
    /// macOS, `x-terminal-emulator -e` on Linux. E.g. `["open", "-a", "iTerm", "{script}"]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminal: Vec<String>,
    #[serde(default = "default_providers")]
    pub providers: Vec<ProviderConfig>,
}

fn default_animations() -> bool {
    true
}
fn default_max_diff() -> usize {
    150_000
}
fn default_timeout() -> u64 {
    900
}
fn default_limit() -> u32 {
    100
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            theme: Theme::default(),
            animations: default_animations(),
            default_provider: Some("Claude Code".into()),
            max_diff_chars: default_max_diff(),
            timeout_secs: default_timeout(),
            search_limit: default_limit(),
            terminal: vec![],
            providers: default_providers(),
        }
    }
}

impl Config {
    /// Gives untouched default providers from older versions their model options.
    /// Returns true if anything changed.
    fn migrate(&mut self) -> bool {
        if self.version >= VERSION {
            return false;
        }
        self.version = VERSION;
        let defaults = default_providers();
        let mut changed = false;
        for p in &mut self.providers {
            if p.supports_models() || legacy_args(&p.command).as_ref() != Some(&p.args) {
                continue;
            }
            if let Some(d) = defaults.iter().find(|d| d.command == p.command) {
                if self.default_provider.as_deref() == Some(p.name.as_str()) {
                    self.default_provider = Some(d.name.clone());
                }
                *p = d.clone();
                changed = true;
            }
        }
        changed
    }

    /// Loads the config file, writing the defaults to disk on first run so they can be edited.
    pub fn load_or_init() -> Result<Self> {
        let path = config_path();
        if path.exists() {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let (config, migrated) =
                Self::parse(&text).with_context(|| format!("parsing {}", path.display()))?;
            if migrated {
                let _ = config.save(&path);
            }
            return Ok(config);
        }
        let config = Config::default();
        std::fs::create_dir_all(app_config_dir())?;
        config.save(&path)?;
        Ok(config)
    }

    /// The config in a file's text, migrated. The flag tells whether migrating changed it.
    pub fn parse(text: &str) -> Result<(Self, bool)> {
        let mut config: Config = toml::from_str(text)?;
        let migrated = config.migrate();
        Ok((config, migrated))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::write(path, toml::to_string_pretty(self)?)
            .with_context(|| format!("writing {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::providers::config::provider;

    #[test]
    fn migrates_untouched_legacy_providers_only() {
        let mut c = Config { version: 0, ..Config::default() };
        for p in &mut c.providers {
            *p = provider(&p.name, &p.command, &[]);
            p.args = legacy_args(&p.command).unwrap();
        }
        c.providers[3].name = "Ollama (llama3.1)".into();
        c.providers[2].args.push("--custom".into());
        c.default_provider = Some("Ollama (llama3.1)".into());
        assert!(c.migrate());
        assert_eq!(c.providers[0], Config::default().providers[0]);
        assert!(!c.providers[2].supports_models(), "edited provider is left alone");
        assert_eq!(c.default_provider.as_deref(), Some("Ollama"));
        assert!(!c.migrate());
    }

    #[test]
    fn tools_saved_without_model_args_stay_that_way() {
        let mut c = Config::default();
        c.providers[0].model_args.clear();
        let (loaded, migrated) = Config::parse(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert!(!migrated);
        assert_eq!(loaded, c);
    }

    #[test]
    fn theme_is_optional_and_kept() {
        assert_eq!(Config::parse("timeout_secs = 5").unwrap().0.theme, Theme::System);
        let c = Config { theme: Theme::Light, ..Config::default() };
        let text = toml::to_string_pretty(&c).unwrap();
        assert!(text.contains("theme = \"light\""), "{text}");
        assert_eq!(Config::parse(&text).unwrap().0, c);
    }
}
