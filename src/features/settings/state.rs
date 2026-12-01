//! The settings being edited, and checking and saving them.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result};

use crate::core::config::Config;
use crate::features::providers::{ProviderConfig, runner};
use crate::features::service_map::page;

#[derive(Debug, Clone, Copy, PartialEq, Hash)]
pub enum Tab {
    General,
    Tools,
    Maps,
}

/// A list edited as text, one item per line.
#[derive(Debug, Clone, Default)]
pub struct Lines {
    original: Vec<String>,
    pub text: String,
}

impl Lines {
    fn new(items: &[String]) -> Self {
        Self { original: items.to_vec(), text: items.join("\n") }
    }

    /// The edited items. An untouched list comes back as it was, even with items that are empty
    /// or span several lines.
    fn items(&self) -> Vec<String> {
        if self.text == self.original.join("\n") {
            return self.original.clone();
        }
        self.text.lines().filter(|l| !l.trim().is_empty()).map(str::to_owned).collect()
    }
}

/// How a tool is run for the Ask tab (see [`ProviderConfig::chat_args`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Chat {
    BuiltIn,
    Off,
    Custom,
}

/// A [`ProviderConfig`] being edited.
#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub command: String,
    pub args: Lines,
    pub stdin: bool,
    pub model_args: Lines,
    pub models: Lines,
    pub default_model: String,
    pub chat: Chat,
    pub chat_args: Lines,
    /// Whether the command was found when last checked.
    pub installed: bool,
}

impl Tool {
    fn new(p: &ProviderConfig) -> Self {
        Self {
            name: p.name.clone(),
            command: p.command.clone(),
            args: Lines::new(&p.args),
            stdin: p.stdin,
            model_args: Lines::new(&p.model_args),
            models: Lines::new(&p.models),
            default_model: p.default_model.clone().unwrap_or_default(),
            chat: match &p.chat_args {
                None => Chat::BuiltIn,
                Some(args) if args.is_empty() => Chat::Off,
                Some(_) => Chat::Custom,
            },
            chat_args: Lines::new(p.chat_args.as_deref().unwrap_or_default()),
            installed: runner::is_available(p),
        }
    }

    fn provider(&self) -> ProviderConfig {
        let default_model = self.default_model.trim();
        ProviderConfig {
            name: self.name.trim().to_owned(),
            command: self.command.trim().to_owned(),
            args: self.args.items(),
            stdin: self.stdin,
            model_args: self.model_args.items(),
            models: self.models.items(),
            default_model: (!default_model.is_empty()).then(|| default_model.to_owned()),
            chat_args: match self.chat {
                Chat::BuiltIn => None,
                Chat::Off => Some(vec![]),
                Chat::Custom => Some(self.chat_args.items()),
            },
        }
    }

    pub fn check_installed(&mut self) {
        self.installed = runner::is_available(&self.provider());
    }
}

/// The open settings dialog. Nothing is written or applied before [`Settings::save`], except
/// service maps, which are not part of the config.
#[derive(Debug, Clone)]
pub struct Settings {
    path: PathBuf,
    /// The file's text when the dialog opened; `None` if there was no file.
    on_disk: Option<String>,
    /// Why the file could not be read. It is then never written.
    pub load_error: Option<String>,
    /// What went wrong with the last action.
    pub error: Option<String>,
    pub tab: Tab,
    /// The tool whose form is shown.
    pub editing: Option<usize>,

    /// Everything but the tools, the default tool and the terminal, which are edited below.
    pub config: Config,
    pub tools: Vec<Tool>,
    /// Index of the default tool; `None` for the first installed one.
    pub default_tool: Option<usize>,
    pub terminal: Lines,
    pub maps: page::State,
}

impl Settings {
    /// Starts from the file at `path`, or from `current` if it is missing or can't be read.
    pub fn open(path: PathBuf, current: &Config) -> Self {
        let (on_disk, config, load_error) = match read(&path) {
            Ok(None) => (None, current.clone(), None),
            Ok(Some(text)) => match Config::parse(&text).with_context(|| format!("parsing {}", path.display())) {
                Ok((config, _)) => (Some(text), config, None),
                Err(e) => (Some(text), current.clone(), Some(format!("{e:#}"))),
            },
            Err(e) => (None, current.clone(), Some(format!("{e:#}"))),
        };
        Self {
            path,
            on_disk,
            load_error,
            error: None,
            tab: Tab::General,
            editing: None,
            tools: config.providers.iter().map(Tool::new).collect(),
            default_tool: config
                .default_provider
                .as_ref()
                .and_then(|name| config.providers.iter().position(|p| p.name == *name)),
            terminal: Lines::new(&config.terminal),
            maps: page::State::default(),
            config,
        }
    }

    /// Adds an empty tool and shows its form.
    pub fn add_tool(&mut self) {
        self.editing = Some(self.tools.len());
        self.tools.push(Tool {
            name: String::new(),
            command: String::new(),
            args: Lines::default(),
            stdin: true,
            model_args: Lines::default(),
            models: Lines::default(),
            default_model: String::new(),
            chat: Chat::BuiltIn,
            chat_args: Lines::default(),
            installed: false,
        });
    }

    /// Removes a tool. If it was the default, the first one left takes its place.
    pub fn remove_tool(&mut self, i: usize) {
        self.tools.remove(i);
        self.default_tool = match self.default_tool {
            Some(_) if self.tools.is_empty() => None,
            Some(d) if d == i => Some(0),
            Some(d) if d > i => Some(d - 1),
            d => d,
        };
    }

    /// Why the settings can't be saved as they are.
    pub fn problem(&self) -> Option<String> {
        if self.tools.is_empty() {
            return Some("Add at least one tool.".into());
        }
        for (i, tool) in self.tools.iter().enumerate() {
            let name = tool.name.trim();
            if name.is_empty() {
                return Some("A tool has no name.".into());
            }
            if tool.command.trim().is_empty() {
                return Some(format!("{name} has no command."));
            }
            if self.tools[..i].iter().any(|t| t.name.trim() == name) {
                return Some(format!("Two tools are named {name}."));
            }
        }
        None
    }

    pub fn can_save(&self) -> bool {
        self.load_error.is_none() && self.problem().is_none()
    }

    /// Writes the file and returns the new config; on failure `error` tells why.
    pub fn save(&mut self) -> Option<Config> {
        if !self.can_save() {
            return None;
        }
        match self.try_save() {
            Ok(config) => Some(config),
            Err(e) => {
                self.error = Some(format!("{e:#}"));
                None
            }
        }
    }

    fn try_save(&self) -> Result<Config> {
        anyhow::ensure!(
            read(&self.path)? == self.on_disk,
            "config.toml was changed while this dialog was open. Close it and open it again to see the new settings."
        );
        let config = self.result();
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        config.save(&self.path)?;
        Ok(config)
    }

    fn result(&self) -> Config {
        let providers: Vec<ProviderConfig> = self.tools.iter().map(Tool::provider).collect();
        let mut config = self.config.clone();
        config.default_provider = self.default_tool.map(|i| providers[i].name.clone());
        config.terminal = self.terminal.items();
        config.providers = providers;
        config
    }

    /// Opens the config file in the default text editor.
    pub fn open_file(&mut self) {
        let mut command = if cfg!(target_os = "macos") {
            let mut c = Command::new("open");
            c.arg("-t");
            c
        } else {
            Command::new("xdg-open")
        };
        if let Err(e) = command.arg(&self.path).spawn() {
            self.error = Some(format!("Could not open {}: {e}", self.path.display()));
        }
    }
}

/// The file's text, or `None` if it does not exist.
fn read(path: &std::path::Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Theme;

    /// A config file in its own temp folder, deleted at the end of the test.
    struct TempConfig(PathBuf);

    impl TempConfig {
        fn new(name: &str, text: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("premento-settings-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.toml"), text).unwrap();
            Self(dir)
        }

        fn path(&self) -> PathBuf {
            self.0.join("config.toml")
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.path()).unwrap()
        }
    }

    impl Drop for TempConfig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Settings opened on the default config, with no file.
    fn defaults() -> Settings {
        Settings::open(std::env::temp_dir().join("premento-no-such-config.toml"), &Config::default())
    }

    #[test]
    fn untouched_settings_change_nothing() {
        let mut config = Config::default();
        config.providers[0].args = vec!["".into(), "two\nlines".into(), "two words".into()];
        config.providers[0].chat_args = None;
        config.providers[1].chat_args = Some(vec![]);
        config.terminal = vec!["open".into(), "-a".into(), "My Terminal".into(), "{script}".into()];
        let file = TempConfig::new("untouched", &toml::to_string_pretty(&config).unwrap());
        assert_eq!(Settings::open(file.path(), &Config::default()).result(), config);
    }

    #[test]
    fn saves_edits() {
        let file = TempConfig::new("edits", &toml::to_string_pretty(&Config::default()).unwrap());
        let mut s = Settings::open(file.path(), &Config::default());
        s.config.theme = Theme::Dark;
        s.config.timeout_secs = 60;
        s.tools[0].name = " Claude ".into();
        s.tools[0].args.text = "-p\n\nkeep these words together\n".into();
        s.tools[0].chat = Chat::Off;
        let saved = s.save().unwrap();
        assert_eq!(Config::parse(&file.text()).unwrap().0, saved);
        assert_eq!((saved.theme, saved.timeout_secs), (Theme::Dark, 60));
        assert_eq!(saved.providers[0].args, ["-p", "keep these words together"]);
        assert_eq!(saved.providers[0].chat_args, Some(vec![]));
        assert_eq!(saved.default_provider.as_deref(), Some("Claude"), "a renamed default stays the default");
    }

    #[test]
    fn chat_choices_survive() {
        let mut s = defaults();
        assert_eq!(s.tools[0].chat, Chat::Custom);
        for (chat, expected) in [
            (Chat::BuiltIn, None),
            (Chat::Off, Some(vec![])),
            (Chat::Custom, Some(vec!["{prompt}".to_owned()])),
        ] {
            s.tools[0].chat = chat;
            let provider = s.tools[0].provider();
            assert_eq!(provider.chat_args, expected);
            assert_eq!(Tool::new(&provider).chat, chat);
        }
    }

    #[test]
    fn invalid_file_is_never_written() {
        let file = TempConfig::new("invalid", "timeout_secs = oops");
        let mut s = Settings::open(file.path(), &Config::default());
        assert!(s.load_error.is_some());
        assert!(s.save().is_none());
        assert_eq!(file.text(), "timeout_secs = oops");
    }

    #[test]
    fn file_changed_meanwhile_is_not_overwritten() {
        let file = TempConfig::new("changed", "timeout_secs = 5");
        let mut s = Settings::open(file.path(), &Config::default());
        std::fs::write(file.path(), "timeout_secs = 6").unwrap();
        assert!(s.save().is_none());
        assert!(s.error.is_some());
        assert_eq!(file.text(), "timeout_secs = 6");
    }

    #[test]
    fn reports_problems() {
        let mut s = defaults();
        assert_eq!(s.problem(), None);
        s.tools[1].name = format!(" {}", s.tools[0].name);
        assert_eq!(s.problem().unwrap(), "Two tools are named Claude Code.");
        s.tools[1].command = " ".into();
        assert_eq!(s.problem().unwrap(), "Claude Code has no command.");
        s.tools[1].name.clear();
        assert_eq!(s.problem().unwrap(), "A tool has no name.");
        s.tools.clear();
        assert_eq!(s.problem().unwrap(), "Add at least one tool.");
        assert!(!s.can_save());
    }

    #[test]
    fn removing_tools_keeps_the_default_right() {
        let mut s = defaults();
        s.default_tool = Some(2);
        s.remove_tool(0);
        assert_eq!(s.tools[s.default_tool.unwrap()].name, "Gemini CLI");
        s.remove_tool(1);
        assert_eq!(s.default_tool, Some(0));
        while !s.tools.is_empty() {
            s.remove_tool(0);
        }
        assert_eq!(s.default_tool, None);
    }
}
