//! Lo que el usuario eligió: la entrada, el par de idiomas y el tamaño de la letra.
//! En `$XDG_CONFIG_HOME/dotrino/subtitles.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// `None`: el monitor de la salida por defecto, sea cual sea en ese momento.
    pub source: Option<String>,
    pub from: String,
    pub to: String,
    pub size: f32,
}

impl Settings {
    pub fn first_run(es: bool) -> Self {
        Settings { source: None, from: crate::lang::AUTO.into(), to: if es { "es" } else { "en" }.into(), size: 30.0 }
    }
}

fn path() -> Result<PathBuf, String> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?).join(".config"),
    };
    Ok(base.join("dotrino").join("subtitles.json"))
}

/// `Ok(None)`: todavía no hay nada guardado. Un archivo ilegible es un error, no «lo de
/// siempre»: se enseña y no se pisa sin que el usuario cambie algo.
pub fn read() -> Result<Option<Settings>, String> {
    let p = path()?;
    match std::fs::read(&p) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| format!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", p.display())),
    }
}

pub fn write(s: &Settings) -> Result<(), String> {
    let p = path()?;
    let dir = p.parent().ok_or("bad settings path")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &p).map_err(|e| format!("{}: {e}", p.display()))
}
