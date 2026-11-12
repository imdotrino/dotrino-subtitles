//! La cadena: grabar la entrada → cortar en frases → voz a texto → traducir → subtítulo.
//!
//! Corre mientras la suscripción viva: al parar o cambiar de entrada o de idiomas, iced suelta
//! el stream y con él `parec` (kill_on_drop).
//!
//! Un trozo a la vez al gestor. Si mientras tanto llegaron varios, los definitivos van todos y
//! en orden, y de los parciales solo el último: un parcial viejo ya no le sirve a nadie.

use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};
use tokio::io::AsyncReadExt;
use tokio::sync::mpsc;

use crate::segment::{Event, FRAME, Segmenter, wav};
use crate::{audio, models};

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct Job {
    pub source: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone)]
pub enum Out {
    Caption { text: String, done: bool },
    /// Algo falló con un trozo; la cadena sigue.
    Error(String),
    /// La grabación se cortó: la cadena no sigue.
    Stopped(String),
}

pub fn run(job: &Job) -> impl Stream<Item = Out> + use<> {
    let job = job.clone();
    iced::stream::channel(32, async move |mut out: Sender<Out>| {
        let why = chain(&job, &mut out).await;
        let _ = out.send(Out::Stopped(why)).await;
        std::future::pending::<()>().await
    })
}

async fn chain(job: &Job, out: &mut Sender<Out>) -> String {
    let mut child = match audio::record(&job.source) {
        Ok(c) => c,
        Err(e) => return format!("parec: {e} (pulseaudio-utils)"),
    };
    let mut stdout = child.stdout.take().expect("piped stdout");
    let (tx, mut rx) = mpsc::unbounded_channel::<Event>();

    let reader = async move {
        let mut seg = Segmenter::default();
        let mut bytes = vec![0u8; FRAME * 2];
        let mut frame = vec![0i16; FRAME];
        loop {
            if let Err(e) = stdout.read_exact(&mut bytes).await {
                return e.to_string();
            }
            for (i, s) in frame.iter_mut().enumerate() {
                *s = i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]);
            }
            if let Some(ev) = seg.push(&frame) {
                if tx.send(ev).is_err() {
                    return "pipeline closed".into();
                }
            }
        }
    };

    let worker = async {
        while let Some(first) = rx.recv().await {
            let mut pending = vec![first];
            while let Ok(ev) = rx.try_recv() {
                pending.push(ev);
            }
            for ev in pick(pending) {
                let (samples, done) = match ev {
                    Event::Final(s) => (s, true),
                    Event::Partial(s) => (s, false),
                };
                let msg = match caption(&samples, job).await {
                    Ok(text) if text.is_empty() => continue,
                    Ok(text) => Out::Caption { text, done },
                    Err(e) => Out::Error(e.to_string()),
                };
                if out.send(msg).await.is_err() {
                    return;
                }
            }
        }
    };

    tokio::select! {
        why = reader => {
            let mut stderr = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut stderr).await;
            }
            let stderr = stderr.trim();
            if stderr.is_empty() { format!("parec: {why}") } else { format!("parec: {stderr}") }
        }
        _ = worker => "pipeline closed".into(),
    }
}

/// Todos los definitivos en orden; de los parciales, solo el último y solo si va después del
/// último definitivo.
fn pick(pending: Vec<Event>) -> Vec<Event> {
    let last_final = pending.iter().rposition(|e| matches!(e, Event::Final(_)));
    let last_partial = pending.iter().rposition(|e| matches!(e, Event::Partial(_)));
    pending
        .into_iter()
        .enumerate()
        .filter(|(i, e)| match e {
            Event::Final(_) => true,
            Event::Partial(_) => Some(*i) == last_partial && last_final.is_none_or(|f| *i > f),
        })
        .map(|(_, e)| e)
        .collect()
}

async fn caption(samples: &[i16], job: &Job) -> Result<String, models::Error> {
    let text = models::transcribe(&wav(samples), &job.from).await?;
    if text.is_empty() || job.from == job.to {
        return Ok(text);
    }
    models::translate(&text, &job.from, &job.to).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(v: &[Event]) -> Vec<(char, usize)> {
        v.iter()
            .map(|e| match e {
                Event::Final(s) => ('F', s.len()),
                Event::Partial(s) => ('P', s.len()),
            })
            .collect()
    }

    #[test]
    fn se_queda_el_ultimo_parcial() {
        let v = vec![Event::Partial(vec![0; 1]), Event::Partial(vec![0; 2])];
        assert_eq!(kinds(&pick(v)), [('P', 2)]);
    }

    #[test]
    fn los_definitivos_van_todos() {
        let v = vec![Event::Partial(vec![0; 1]), Event::Final(vec![0; 2]), Event::Partial(vec![0; 3]), Event::Final(vec![0; 4])];
        assert_eq!(kinds(&pick(v)), [('F', 2), ('F', 4)]);
        let v = vec![Event::Final(vec![0; 2]), Event::Partial(vec![0; 3])];
        assert_eq!(kinds(&pick(v)), [('F', 2), ('P', 3)]);
    }
}
