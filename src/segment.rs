//! Cortar el audio en frases: detecta voz por energía y entrega trozos para pasar a texto.
//!
//! Mientras alguien habla, cada segundo sale un parcial (el trozo entero hasta ahora), para
//! que el subtítulo aparezca sin esperar a que termine la frase. Al callarse, o a los 8 s,
//! sale el definitivo. La GPU tarda ~0,35 s en pasar a texto y traducir un trozo (medido el
//! 2026-11-12), así que rehacer el trozo creciente cada segundo cabe de sobra.

use std::collections::VecDeque;

pub const RATE: usize = 16_000;
/// 30 ms por cuadro.
pub const FRAME: usize = RATE * 30 / 1000;
const FRAME_MS: u32 = 30;
const PREROLL_FRAMES: usize = 10;
const END_SILENCE_MS: u32 = 600;
const MAX_MS: u32 = 8_000;
const PARTIAL_EVERY_MS: u32 = 1_000;
const MIN_SPEECH_MS: u32 = 250;
const FLOOR: f32 = 0.008;

#[derive(Debug, PartialEq)]
pub enum Event {
    Partial(Vec<i16>),
    Final(Vec<i16>),
}

pub struct Segmenter {
    preroll: VecDeque<Vec<i16>>,
    buf: Vec<i16>,
    in_speech: bool,
    silence_ms: u32,
    speech_ms: u32,
    since_partial_ms: u32,
    noise: f32,
}

impl Default for Segmenter {
    fn default() -> Self {
        Segmenter {
            preroll: VecDeque::new(),
            buf: Vec::new(),
            in_speech: false,
            silence_ms: 0,
            speech_ms: 0,
            since_partial_ms: 0,
            noise: FLOOR / 3.0,
        }
    }
}

pub fn rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f64 = frame.iter().map(|&s| (s as f64) * (s as f64)).sum();
    ((sum / frame.len() as f64).sqrt() / 32768.0) as f32
}

impl Segmenter {
    /// Un cuadro de 30 ms (16 kHz mono).
    pub fn push(&mut self, frame: &[i16]) -> Option<Event> {
        let level = rms(frame);
        let speech = level > (self.noise * 3.0).max(FLOOR);
        if !self.in_speech {
            if !speech {
                // El ruido de fondo se aprende solo de lo que no es voz.
                self.noise = self.noise * 0.95 + level * 0.05;
                self.preroll.push_back(frame.to_vec());
                if self.preroll.len() > PREROLL_FRAMES {
                    self.preroll.pop_front();
                }
                return None;
            }
            self.in_speech = true;
            self.buf = self.preroll.drain(..).flatten().collect();
            self.silence_ms = 0;
            self.speech_ms = 0;
            self.since_partial_ms = 0;
        }
        self.buf.extend_from_slice(frame);
        if speech {
            self.silence_ms = 0;
            self.speech_ms += FRAME_MS;
        } else {
            self.silence_ms += FRAME_MS;
        }
        self.since_partial_ms += FRAME_MS;
        let len_ms = (self.buf.len() * 1000 / RATE) as u32;
        if self.silence_ms >= END_SILENCE_MS || len_ms >= MAX_MS {
            let buf = std::mem::take(&mut self.buf);
            let enough = self.speech_ms >= MIN_SPEECH_MS;
            // Cortado por largo y todavía hablando: el siguiente trozo empieza ya.
            self.in_speech = len_ms >= MAX_MS && speech;
            self.silence_ms = 0;
            self.speech_ms = 0;
            self.since_partial_ms = 0;
            // Un golpe o un clic no es una frase: whisper se inventa texto con ellos.
            return enough.then_some(Event::Final(buf));
        }
        if self.since_partial_ms >= PARTIAL_EVERY_MS && self.speech_ms >= MIN_SPEECH_MS {
            self.since_partial_ms = 0;
            return Some(Event::Partial(self.buf.clone()));
        }
        None
    }
}

/// WAV de 16 kHz mono, 16 bits: lo que pide la tarea `transcribe` del gestor.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&(RATE as u32).to_le_bytes());
    w.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: i16) -> Vec<i16> {
        (0..FRAME).map(|i| if i % 2 == 0 { amp } else { -amp }).collect()
    }

    fn feed(s: &mut Segmenter, frame: &[i16], n: usize) -> Vec<Event> {
        (0..n).filter_map(|_| s.push(frame)).collect()
    }

    #[test]
    fn silencio_no_da_nada() {
        let mut s = Segmenter::default();
        assert!(feed(&mut s, &tone(30), 200).is_empty());
    }

    #[test]
    fn una_frase_da_parciales_y_un_final() {
        let mut s = Segmenter::default();
        feed(&mut s, &tone(30), 20);
        let ev = feed(&mut s, &tone(8000), 80); // 2,4 s de voz
        assert_eq!(ev.iter().filter(|e| matches!(e, Event::Partial(_))).count(), 2);
        let ev = feed(&mut s, &tone(30), 30); // 0,9 s de silencio
        assert_eq!(ev.len(), 1);
        let Event::Final(buf) = &ev[0] else { panic!("expected a final") };
        // El trozo lleva los 300 ms de antes de la voz y los 600 ms de silencio del final.
        assert_eq!(buf.len(), (10 + 80 + 20) * FRAME);
    }

    #[test]
    fn un_golpe_no_es_una_frase() {
        let mut s = Segmenter::default();
        feed(&mut s, &tone(30), 20);
        feed(&mut s, &tone(8000), 3);
        assert!(feed(&mut s, &tone(30), 30).is_empty());
    }

    #[test]
    fn hablar_sin_parar_corta_a_los_8_s() {
        let mut s = Segmenter::default();
        feed(&mut s, &tone(30), 20);
        let finals = feed(&mut s, &tone(8000), 600).into_iter().filter(|e| matches!(e, Event::Final(_))).count();
        assert_eq!(finals, 2);
    }

    #[test]
    fn la_cabecera_del_wav() {
        let w = wav(&[1, -1]);
        assert_eq!(w.len(), 48);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[24..28].try_into().unwrap()), 16_000);
    }
}
