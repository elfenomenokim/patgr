use crate::error::{Error, Result};
use serde::Deserialize;
use std::{env, fs, io, path::PathBuf};

pub struct Credential {
    pub value: String,
    pub supplied_by: &'static str,
}

#[derive(Deserialize)]
struct Config {
    kipris_api_key: Option<String>,
}

fn local_base(var: &str, default: &str) -> Result<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|home| home.join(default)))
        .ok_or_else(|| Error::new("config_error", "Home directory is unavailable."))
}

pub fn cache_path() -> Result<PathBuf> {
    Ok(local_base("XDG_CACHE_HOME", ".cache")?.join("patgr/cache.db"))
}

pub fn credential() -> Result<Option<Credential>> {
    let usable = |value: String| (!value.trim().is_empty()).then(|| value.trim().to_owned());
    if let Some(value) = env::var("KIPRIS_API_KEY").ok().and_then(usable) {
        return Ok(Some(Credential {
            value,
            supplied_by: "environment",
        }));
    }
    let path = local_base("XDG_CONFIG_HOME", ".config")?.join("patgr/config.toml");
    let invalid = || {
        Error::new(
            "config_error",
            "Check permissions and TOML syntax for patgr/config.toml.",
        )
    };
    match fs::read_to_string(path) {
        Ok(raw) => {
            let settings: Config = toml::from_str(&raw).map_err(|_| invalid())?;
            Ok(settings
                .kipris_api_key
                .and_then(usable)
                .map(|value| Credential {
                    value,
                    supplied_by: "config",
                }))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid()),
    }
}
