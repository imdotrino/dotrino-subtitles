//! Las entradas de audio, por PulseAudio (o PipeWire con su capa de Pulse): `pactl` las lista y
//! `parec` graba. Cada salida de sonido tiene su «monitor», que es lo que suena por ella: con
//! eso se subtitula un video o una llamada sin tocar nada más.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Source {
    pub name: String,
    pub description: String,
    pub monitor: bool,
}

#[derive(Deserialize)]
struct Wire {
    name: String,
    description: String,
}

pub fn parse_sources(json: &[u8]) -> Result<Vec<Source>, String> {
    let list: Vec<Wire> = serde_json::from_slice(json).map_err(|e| format!("pactl: {e}"))?;
    Ok(list
        .into_iter()
        .map(|w| Source { monitor: w.name.ends_with(".monitor"), name: w.name, description: w.description })
        .collect())
}

async fn pactl(args: &[&str]) -> Result<Vec<u8>, String> {
    let out = tokio::process::Command::new("pactl")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("pactl: {e} (pulseaudio-utils)"))?;
    if !out.status.success() {
        return Err(format!("pactl: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// Las entradas, y el monitor de la salida por defecto (lo que se está oyendo).
pub async fn sources() -> Result<(Vec<Source>, String), String> {
    let list = parse_sources(&pactl(&["-f", "json", "list", "sources"]).await?)?;
    let sink = String::from_utf8_lossy(&pactl(&["get-default-sink"]).await?).trim().to_string();
    Ok((list, format!("{sink}.monitor")))
}

/// `parec` a 16 kHz mono, 16 bits: lo que piden el detector de voz y whisper.
pub fn record(source: &str) -> std::io::Result<tokio::process::Child> {
    tokio::process::Command::new("parec")
        .args(["-d", source, "--format=s16le", "--rate=16000", "--channels=1", "--raw", "--latency-msec=60"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_lista_de_pactl() {
        let s = parse_sources(br#"[{"index":1,"name":"out.monitor","description":"Monitor of Out","x":1},{"name":"mic","description":"Mic"}]"#).unwrap();
        assert_eq!(s.len(), 2);
        assert!(s[0].monitor);
        assert!(!s[1].monitor);
    }
}
