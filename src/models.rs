//! Cliente del gestor de modelos (`dotrino-models`): HTTP por su socket UNIX privado.
//!
//! Sin puertos: el gestor solo escucha en `$XDG_RUNTIME_DIR/dotrino-models/models.sock`. La
//! app pide TAREAS (`transcribe`, `translate`); qué modelo las atiende lo decide el usuario en
//! el gestor.

use std::path::PathBuf;

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

pub const TASKS: [&str; 2] = ["transcribe", "translate"];
/// El protocolo del gestor que esta versión entiende (`PROTOCOL` en dotrino-models/src/server.js).
pub const PROTOCOL: u32 = 1;

#[derive(Debug, Clone)]
pub struct Error {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

fn err(code: &str, message: impl Into<String>) -> Error {
    Error { code: code.into(), message: message.into() }
}

pub fn socket_path() -> Result<PathBuf, Error> {
    if let Some(d) = std::env::var_os("DOTRINO_MODELS_RUN_DIR") {
        return Ok(PathBuf::from(d).join("models.sock"));
    }
    let run = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| err("no-runtime-dir", "XDG_RUNTIME_DIR is not set"))?;
    Ok(PathBuf::from(run).join("dotrino-models").join("models.sock"))
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Progress {
    pub done: f64,
    pub total: f64,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub progress: Option<Progress>,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Declaration {
    pub version: String,
    pub protocol: u32,
}

#[derive(Debug, Clone, Deserialize, Default, PartialEq)]
pub struct Status {
    pub v: Declaration,
    #[serde(default)]
    pub tasks: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub models: Vec<Model>,
}

impl Status {
    /// El modelo que atiende una tarea, si ya hay uno elegido.
    pub fn model_for(&self, task: &str) -> Option<&Model> {
        let id = self.tasks.get(task)?;
        self.models.iter().find(|m| &m.id == id)
    }

    /// Listo para usarse: instalado (encendido o no; el gestor lo enciende al pedirlo).
    pub fn ready(&self, task: &str) -> bool {
        self.model_for(task).is_some_and(|m| matches!(m.state.as_str(), "stopped" | "starting" | "running" | "stopping"))
    }
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Una petición, una conexión (`Connection: close`).
pub async fn request(method: &str, path: &str, content_type: &str, body: &[u8]) -> Result<Response, Error> {
    let sock = socket_path()?;
    let mut s = UnixStream::connect(&sock).await.map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
            err("not-running", "dotrino-models is not running")
        }
        _ => err("io", format!("{}: {e}", sock.display())),
    })?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let io = |e: std::io::Error| err("io", e.to_string());
    s.write_all(head.as_bytes()).await.map_err(io)?;
    s.write_all(body).await.map_err(io)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.map_err(io)?;
    parse_response(&raw)
}

pub fn parse_response(raw: &[u8]) -> Result<Response, Error> {
    let bad = || err("bad-response", "the manager sent a malformed HTTP answer");
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(bad)?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad())?;
    let status: u16 = head.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or_else(bad)?;
    let chunked = head
        .lines()
        .any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    let rest = &raw[split + 4..];
    let body = if chunked { dechunk(rest).ok_or_else(bad)? } else { rest.to_vec() };
    Ok(Response { status, body })
}

fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let line = b.windows(2).position(|w| w == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&b[..line]).ok()?.split(';').next()?.trim(), 16).ok()?;
        b = &b[line + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(b.get(..size)?);
        b = b.get(size + 2..)?;
    }
}

#[derive(Deserialize)]
struct WireError {
    error: String,
    #[serde(default)]
    message: String,
}

async fn call<T: for<'de> Deserialize<'de>>(method: &str, path: &str, ct: &str, body: &[u8]) -> Result<T, Error> {
    let r = request(method, path, ct, body).await?;
    if r.status != 200 {
        return Err(match serde_json::from_slice::<WireError>(&r.body) {
            Ok(w) => err(&w.error, w.message),
            Err(_) => err("http", format!("HTTP {}", r.status)),
        });
    }
    serde_json::from_slice(&r.body).map_err(|e| err("bad-response", e.to_string()))
}

pub async fn status() -> Result<Status, Error> {
    call("GET", "/status", "application/json", b"").await
}

/// Lo que pide la app al arrancar: que el gestor baje lo que falte para sus tareas.
pub async fn ensure() -> Result<(), Error> {
    let body = serde_json::json!({ "tasks": TASKS }).to_string();
    call::<serde_json::Value>("POST", "/ensure", "application/json", body.as_bytes()).await.map(|_| ())
}

#[derive(Deserialize)]
struct Text {
    text: String,
}

pub async fn transcribe(wav: &[u8], language: &str) -> Result<String, Error> {
    let path = format!("/tasks/transcribe?language={language}");
    Ok(call::<Text>("POST", &path, "audio/wav", wav).await?.text)
}

pub async fn translate(text: &str, from: &str, to: &str) -> Result<String, Error> {
    let body = serde_json::json!({ "text": text, "from": from, "to": to }).to_string();
    Ok(call::<Text>("POST", "/tasks/translate", "application/json", body.as_bytes()).await?.text)
}

/// `dotrino-models up`: arranca el gestor en segundo plano. Está en el PATH si se instaló
/// (`npm i -g @dotrino/models`); `DOTRINO_MODELS_BIN` apunta a un checkout al desarrollar.
pub async fn start_manager() -> Result<(), Error> {
    let bin = std::env::var_os("DOTRINO_MODELS_BIN").unwrap_or_else(|| "dotrino-models".into());
    let out = tokio::process::Command::new(&bin)
        .arg("up")
        .output()
        .await
        .map_err(|e| err("no-manager", format!("{}: {e}", bin.to_string_lossy())))?;
    if !out.status.success() {
        return Err(err("manager-start-failed", String::from_utf8_lossy(&out.stderr).trim().to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respuesta_con_longitud() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"text\":\"hi\"}").unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"{\"text\":\"hi\"}");
    }

    #[test]
    fn respuesta_por_trozos() {
        let r = parse_response(b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n4\r\n:1}\n\r\n0\r\n\r\n").unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(r.body, b"{\"a\":1}\n");
    }

    #[test]
    fn respuesta_rota() {
        assert_eq!(parse_response(b"garbage").err().unwrap().code, "bad-response");
    }

    #[test]
    fn el_estado_del_gestor() {
        let s: Status = serde_json::from_str(r#"{"v":{"product":"models","version":"0.1.0","protocol":1,"speaks":[1]},"tasks":{"transcribe":"w"},"models":[{"id":"w","name":"W","tasks":["transcribe"],"state":"installing","progress":{"phase":"model","done":1,"total":2}},{"id":"q","name":"Q","tasks":["translate"],"state":"stopped"}]}"#).unwrap();
        assert!(!s.ready("transcribe"));
        assert!(!s.ready("translate"));
        assert_eq!(s.model_for("transcribe").unwrap().progress.as_ref().unwrap().total, 2.0);
    }
}
