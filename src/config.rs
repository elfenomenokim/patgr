use crate::error::{Error, Result};
use serde::Deserialize;
use std::{
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
};

pub struct Credential {
    pub value: String,
    pub supplied_by: &'static str,
}

#[derive(Deserialize)]
struct Config {
    kipris_api_key: Option<String>,
    /// Folder of a local BM25 prior-art index for `patgr check`; absolute path.
    prior_art_index: Option<String>,
    /// Optional PATCIT01 file for one-hop expansion; absolute path.
    citation_table: Option<String>,
    /// Folder of a fetched, verified claims index; absolute path.
    claims_index: Option<String>,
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

fn settings_path() -> Result<PathBuf> {
    Ok(local_base("XDG_CONFIG_HOME", ".config")?.join("patgr/config.toml"))
}

fn settings() -> Result<Option<Config>> {
    let path = settings_path()?;
    let invalid = || {
        Error::new(
            "config_error",
            "Check permissions and TOML syntax for patgr/config.toml.",
        )
    };
    match fs::read_to_string(path) {
        Ok(raw) => toml::from_str(&raw).map(Some).map_err(|_| invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid()),
    }
}

pub fn credential() -> Result<Option<Credential>> {
    let usable = |value: String| (!value.trim().is_empty()).then(|| value.trim().to_owned());
    if let Some(value) = env::var("KIPRIS_API_KEY").ok().and_then(usable) {
        return Ok(Some(Credential {
            value,
            supplied_by: "environment",
        }));
    }
    Ok(settings()?
        .and_then(|settings| settings.kipris_api_key)
        .and_then(usable)
        .map(|value| Credential {
            value,
            supplied_by: "config",
        }))
}

/// PATGR_PRIOR_ART_INDEX, else the prior_art_index key in patgr/config.toml.
pub fn prior_art_index() -> Result<Option<PathBuf>> {
    if let Some(dir) = env::var_os("PATGR_PRIOR_ART_INDEX").filter(|v| !v.is_empty()) {
        return Ok(Some(PathBuf::from(dir)));
    }
    let Some(value) = settings()?.and_then(|s| s.prior_art_index) else {
        return Ok(None);
    };
    let path = PathBuf::from(value.trim());
    if value.trim().is_empty() || !path.is_absolute() {
        return Err(Error::new(
            "config_error",
            "prior_art_index in patgr/config.toml must be an absolute folder path.",
        ));
    }
    Ok(Some(path))
}

/// PATGR_CITATION_TABLE, else the citation_table key in patgr/config.toml.
pub fn citation_table() -> Result<Option<PathBuf>> {
    if let Some(path) = env::var_os("PATGR_CITATION_TABLE").filter(|v| !v.is_empty()) {
        return Ok(Some(PathBuf::from(path)));
    }
    let Some(value) = settings()?.and_then(|s| s.citation_table) else {
        return Ok(None);
    };
    let path = PathBuf::from(value.trim());
    if !path.is_absolute() {
        return Err(Error::new(
            "config_error",
            "citation_table in patgr/config.toml must be an absolute file path.",
        ));
    }
    Ok(Some(path))
}

pub fn claims_index() -> Result<Option<PathBuf>> {
    let value = settings()?.and_then(|s| s.claims_index).map(PathBuf::from);
    if value.as_ref().is_some_and(|p| !p.is_absolute()) {
        return Err(Error::new(
            "config_error",
            "claims_index must be an absolute folder path.",
        ));
    }
    Ok(value)
}

/// Read the latest file under a lock; keep unrelated keys and comments, and replace atomically.
pub fn install_index_paths(paths: &[(&str, &Path)]) -> Result<()> {
    let error = || {
        Error::new(
            "config_error",
            "Cannot update patgr/config.toml; check ownership and TOML syntax.",
        )
    };
    let path = settings_path()?;
    let parent = path.parent().ok_or_else(error)?;
    fs::create_dir_all(parent).map_err(|_| error())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(parent.join(".index-config.lock"))
        .map_err(|_| error())?;
    fs4::FileExt::lock_exclusive(&lock).map_err(|_| error())?;
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err(error()),
    };
    let mut doc = raw.parse::<toml_edit::DocumentMut>().map_err(|_| error())?;
    for (key, value) in paths {
        doc[*key] = toml_edit::value(value.to_str().ok_or_else(error)?);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|_| error())?;
    tmp.write_all(doc.to_string().as_bytes())
        .map_err(|_| error())?;
    tmp.as_file().sync_all().map_err(|_| error())?;
    tmp.persist(path).map_err(|_| error())?;
    Ok(())
}
