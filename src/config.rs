use std::path::PathBuf;
use std::time::SystemTime;

use serde::Deserialize;

use crate::sys::{app_dir, log};

pub const TEMPLATE: &str = r#"# Glance settings. Paste each key between the quotes and save.
# Glance reads this file again when the panel opens, and every 5 minutes.
# Leave everything empty to see the built-in sample data.

# Todoist API token.
# Todoist web: Settings > Integrations > Developer > API token > Copy.
todoist_token = ""

# Google OAuth client of type "Desktop app".
# Google Cloud Console: APIs & Services > Credentials > your client.
# After saving, right click the Glance tray icon and choose "Connect Google".
google_client_id = ""
google_client_secret = ""
"#;

#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub todoist_token: String,
    #[serde(default)]
    pub google_client_id: String,
    #[serde(default)]
    pub google_client_secret: String,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, usize> {
        match toml::from_str::<Config>(text) {
            Ok(c) => Ok(Config {
                todoist_token: c.todoist_token.trim().to_string(),
                google_client_id: c.google_client_id.trim().to_string(),
                google_client_secret: c.google_client_secret.trim().to_string(),
            }),
            Err(e) => {
                let at = e.span().map_or(0, |s| s.start);
                Err(text[..at.min(text.len())].lines().count().max(1))
            }
        }
    }

    pub fn todoist(&self) -> Option<&str> {
        Some(self.todoist_token.as_str()).filter(|t| !t.is_empty())
    }

    pub fn google(&self) -> Option<(&str, &str)> {
        if self.google_client_id.is_empty() || self.google_client_secret.is_empty() {
            None
        } else {
            Some((&self.google_client_id, &self.google_client_secret))
        }
    }

    pub fn is_empty(&self) -> bool {
        self.todoist().is_none()
            && self.google_client_id.is_empty()
            && self.google_client_secret.is_empty()
    }
}

pub fn path() -> PathBuf {
    app_dir().join("config.toml")
}

pub fn ensure() -> PathBuf {
    let p = path();
    if !p.exists() {
        let _ = std::fs::write(&p, TEMPLATE);
        log("config.toml created from template");
    }
    p
}

pub fn mtime() -> Option<SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

pub fn load() -> Config {
    let text = std::fs::read_to_string(ensure()).unwrap_or_default();
    match Config::parse(&text) {
        Ok(c) => {
            log(&format!(
                "config loaded: todoist={} google_client={}",
                c.todoist().is_some(),
                c.google().is_some()
            ));
            c
        }
        Err(line) => {
            log(&format!("config.toml is not valid TOML near line {line}"));
            Config::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_is_empty_config() {
        let c = Config::parse(TEMPLATE).unwrap();
        assert!(c.is_empty());
        assert!(c.todoist().is_none());
        assert!(c.google().is_none());
    }

    #[test]
    fn missing_file_contents() {
        let c = Config::parse("").unwrap();
        assert_eq!(c, Config::default());
        assert!(c.is_empty());
    }

    #[test]
    fn partial_configs() {
        let c = Config::parse("todoist_token = \" abc \"\n").unwrap();
        assert_eq!(c.todoist(), Some("abc"));
        assert!(c.google().is_none());
        assert!(!c.is_empty());

        let c = Config::parse("google_client_id = \"id\"\ngoogle_client_secret = \"\"").unwrap();
        assert!(c.google().is_none());
        assert!(!c.is_empty());

        let c = Config::parse("google_client_id = \"id\"\ngoogle_client_secret = \"s\"").unwrap();
        assert_eq!(c.google(), Some(("id", "s")));
        assert!(c.todoist().is_none());
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let c = Config::parse("todoist_token = \"t\"\nextra = 1\n").unwrap();
        assert_eq!(c.todoist(), Some("t"));
    }

    #[test]
    fn invalid_toml_reports_line_only() {
        let err = Config::parse("todoist_token = \"t\"\ngoogle_client_id = oops\n").unwrap_err();
        assert_eq!(err, 2);
    }
}
