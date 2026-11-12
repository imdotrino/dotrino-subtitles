//! Los idiomas que entiende la tarea `translate` del gestor (`LANGUAGE_NAMES` en
//! dotrino-models/src/tasks.js). Whisper usa los mismos códigos.

pub const AUTO: &str = "auto";

pub const LANGS: [(&str, &str, &str); 19] = [
    ("es", "Español", "Spanish"),
    ("en", "Inglés", "English"),
    ("fr", "Francés", "French"),
    ("de", "Alemán", "German"),
    ("pt", "Portugués", "Portuguese"),
    ("it", "Italiano", "Italian"),
    ("nl", "Neerlandés", "Dutch"),
    ("pl", "Polaco", "Polish"),
    ("ru", "Ruso", "Russian"),
    ("uk", "Ucraniano", "Ukrainian"),
    ("tr", "Turco", "Turkish"),
    ("ar", "Árabe", "Arabic"),
    ("zh", "Chino", "Chinese"),
    ("ja", "Japonés", "Japanese"),
    ("ko", "Coreano", "Korean"),
    ("hi", "Hindi", "Hindi"),
    ("ca", "Catalán", "Catalan"),
    ("gl", "Gallego", "Galician"),
    ("eu", "Euskera", "Basque"),
];

/// Una opción de las listas: el código y cómo se lee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lang {
    pub code: &'static str,
    pub label: &'static str,
}

impl std::fmt::Display for Lang {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label)
    }
}

pub fn targets(es: bool) -> Vec<Lang> {
    LANGS.iter().map(|&(code, l_es, l_en)| Lang { code, label: if es { l_es } else { l_en } }).collect()
}

pub fn origins(es: bool) -> Vec<Lang> {
    let mut v = vec![Lang { code: AUTO, label: if es { "Detectar solo" } else { "Detect" } }];
    v.extend(targets(es));
    v
}
