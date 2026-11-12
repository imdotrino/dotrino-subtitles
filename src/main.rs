//! Dotrino Subtítulos — subtítulos traducidos encima de la pantalla.
//!
//! Dos ventanas: la de control (qué se oye y a qué idioma) y la de los subtítulos, transparente,
//! siempre encima y sin atrapar el ratón: los clics pasan a lo que haya debajo.
//!
//! No trae modelos: se los pide al gestor de Dotrino (`dotrino-models`), que baja, enciende y
//! apaga lo que haga falta. Todo corre en esta computadora.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod lang;
mod models;
mod pipeline;
mod segment;
mod settings;

use std::time::{Duration, Instant};

use dotrino_theme::{BODY, BOLD, BRAND, Pal, card, fonts, ghost, primary};
use iced::widget::{button, column, container, image, pick_list, progress_bar, row, slider, space, text};
use iced::{Color, Element, Length, Point, Size, Subscription, Task, Theme, theme, window};

use audio::Source;
use lang::Lang;
use settings::Settings;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-512.png");
/// Lo que tarda en irse un subtítulo cuando nadie habla.
const LINGER: Duration = Duration::from_secs(6);
const OVERLAY_HEIGHT: f32 = 260.0;

fn main() -> iced::Result {
    iced::daemon(App::boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(App::theme)
        // Fondo transparente para todas: la de control pinta el suyo.
        .style(|_, theme: &Theme| theme::Style { background_color: Color::TRANSPARENT, text_color: theme.palette().text })
        .font(fonts::QUICKSAND)
        .font(fonts::QUICKSAND_BOLD)
        .font(fonts::COMFORTAA)
        .default_font(BODY)
        .run()
}

#[derive(Debug, Clone)]
enum Message {
    Opened,
    Closed(window::Id),
    Mode(theme::Mode),
    Sources(Result<(Vec<Source>, String), String>),
    ReloadSources,
    Manager(Result<models::Status, models::Error>),
    Ensured(Result<(), models::Error>),
    StartManager,
    ManagerStarted(Result<(), models::Error>),
    Source(SourceChoice),
    From(Lang),
    To(Lang),
    Size(f32),
    Toggle,
    OverlaySize(Option<Size>),
    Pipeline(pipeline::Out),
    Tick,
    Open(&'static str),
}

/// Una opción de la lista de entradas.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceChoice {
    name: Option<String>,
    label: String,
}

impl std::fmt::Display for SourceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

struct Line {
    text: String,
    done: bool,
}

struct App {
    control: window::Id,
    overlay: Option<window::Id>,
    mode: theme::Mode,
    es: bool,
    settings: Settings,
    settings_error: Option<String>,
    sources: Vec<Source>,
    default_monitor: Option<String>,
    sources_error: Option<String>,
    manager: Option<Result<models::Status, models::Error>>,
    ensured: bool,
    starting_manager: bool,
    error: Option<String>,
    running: bool,
    lines: Vec<Line>,
    last_caption: Option<Instant>,
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let es = dotrino_theme::system_is_spanish();
        let (settings, settings_error) = match settings::read() {
            Ok(Some(s)) => (s, None),
            Ok(None) => (Settings::first_run(es), None),
            Err(e) => (Settings::first_run(es), Some(e)),
        };
        let (control, open) = window::open(window::Settings {
            size: Size::new(560.0, 600.0),
            min_size: Some(Size::new(460.0, 480.0)),
            icon: window::icon::from_file_data(ICON_PNG, None).ok(),
            exit_on_close_request: true,
            ..Default::default()
        });
        let app = App {
            control,
            overlay: None,
            mode: theme::Mode::Light,
            es,
            settings,
            settings_error,
            sources: Vec::new(),
            default_monitor: None,
            sources_error: None,
            manager: None,
            ensured: false,
            starting_manager: false,
            error: None,
            running: false,
            lines: Vec::new(),
            last_caption: None,
        };
        let tasks = Task::batch([
            open.map(|_| Message::Opened),
            iced::system::theme().map(Message::Mode),
            Task::perform(audio::sources(), Message::Sources),
            Task::perform(models::status(), Message::Manager),
        ]);
        (app, tasks)
    }

    fn t(&self, es: &'static str, en: &'static str) -> &'static str {
        if self.es { es } else { en }
    }

    fn title(&self, id: window::Id) -> String {
        if Some(id) == self.overlay { "Dotrino Subtítulos · overlay".into() } else { "Dotrino Subtítulos".into() }
    }

    fn theme(&self, _: window::Id) -> Theme {
        dotrino_theme::theme(self.mode)
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            window::close_events().map(Message::Closed),
            iced::system::theme_changes().map(Message::Mode),
            // El estado del gestor: si está, qué modelo atiende cada tarea y cuánto falta por bajar.
            iced::time::every(Duration::from_millis(1500)).map(|_| Message::Tick),
        ];
        if let Some(job) = self.job() {
            subs.push(Subscription::run_with(job, pipeline::run).map(Message::Pipeline));
        }
        Subscription::batch(subs)
    }

    /// Lo que hay que estar haciendo ahora mismo, si hay que hacer algo.
    fn job(&self) -> Option<pipeline::Job> {
        if !self.running {
            return None;
        }
        Some(pipeline::Job { source: self.source_name()?, from: self.settings.from.clone(), to: self.settings.to.clone() })
    }

    fn source_name(&self) -> Option<String> {
        self.settings.source.clone().or_else(|| self.default_monitor.clone())
    }

    fn ready(&self) -> bool {
        matches!(&self.manager, Some(Ok(s)) if models::TASKS.iter().all(|t| s.ready(t))) && self.source_name().is_some()
    }

    fn save(&mut self) {
        self.settings_error = settings::write(&self.settings).err();
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Opened => {}
            Message::Closed(id) => {
                if id == self.control {
                    return iced::exit();
                }
                if Some(id) == self.overlay {
                    self.overlay = None;
                    self.running = false;
                }
            }
            Message::Mode(m) => self.mode = m,
            Message::Sources(Ok((list, monitor))) => {
                self.sources = list;
                self.default_monitor = Some(monitor);
                self.sources_error = None;
            }
            Message::Sources(Err(e)) => self.sources_error = Some(e),
            Message::ReloadSources => return Task::perform(audio::sources(), Message::Sources),
            Message::Tick => {
                if let Some(t) = self.last_caption {
                    if t.elapsed() > LINGER {
                        self.lines.clear();
                        self.last_caption = None;
                    }
                }
                return Task::perform(models::status(), Message::Manager);
            }
            Message::Manager(r) => {
                let up = r.is_ok();
                self.manager = Some(r);
                if up {
                    self.starting_manager = false;
                } else {
                    self.ensured = false;
                }
                // Cada vez que aparece el gestor (también tras reiniciarse) se le pide lo que esta
                // app necesita: si falta algo, lo baja; si ya está, no hace nada.
                if up && !self.ensured {
                    self.ensured = true;
                    return Task::perform(models::ensure(), Message::Ensured);
                }
            }
            Message::Ensured(Ok(())) => {}
            Message::Ensured(Err(e)) => self.error = Some(e.to_string()),
            Message::StartManager => {
                self.starting_manager = true;
                self.error = None;
                return Task::perform(models::start_manager(), Message::ManagerStarted);
            }
            Message::ManagerStarted(Ok(())) => {}
            Message::ManagerStarted(Err(e)) => {
                self.starting_manager = false;
                self.error = Some(e.to_string());
            }
            Message::Source(c) => {
                self.settings.source = c.name;
                self.save();
            }
            Message::From(l) => {
                self.settings.from = l.code.into();
                self.save();
            }
            Message::To(l) => {
                self.settings.to = l.code.into();
                self.save();
            }
            Message::Size(s) => {
                self.settings.size = s;
                self.save();
            }
            Message::Toggle => {
                self.error = None;
                if self.running {
                    self.running = false;
                    self.lines.clear();
                    if let Some(id) = self.overlay.take() {
                        return window::close(id);
                    }
                } else {
                    self.running = true;
                    return self.open_overlay();
                }
            }
            Message::OverlaySize(Some(monitor)) => {
                if let Some(id) = self.overlay {
                    let w = (monitor.width * 0.8).round();
                    let at = Point::new(((monitor.width - w) / 2.0).round(), (monitor.height - OVERLAY_HEIGHT - 48.0).round());
                    return Task::batch([window::resize(id, Size::new(w, OVERLAY_HEIGHT)), window::move_to(id, at)]);
                }
            }
            Message::OverlaySize(None) => {}
            Message::Pipeline(pipeline::Out::Caption { text, done }) => {
                if self.lines.last().is_some_and(|l| !l.done) {
                    self.lines.pop();
                }
                self.lines.push(Line { text, done });
                if self.lines.len() > 2 {
                    self.lines.remove(0);
                }
                self.last_caption = Some(Instant::now());
            }
            Message::Pipeline(pipeline::Out::Error(e)) => self.error = Some(e),
            Message::Pipeline(pipeline::Out::Stopped(e)) => {
                self.error = Some(e);
                self.running = false;
                if let Some(id) = self.overlay.take() {
                    return window::close(id);
                }
            }
            Message::Open(url) => {
                let _ = open::that(url);
            }
        }
        Task::none()
    }

    fn open_overlay(&mut self) -> Task<Message> {
        let (id, open) = window::open(window::Settings {
            size: Size::new(1200.0, OVERLAY_HEIGHT),
            position: window::Position::SpecificWith(|win, mon| {
                Point::new(((mon.width - win.width) / 2.0).max(0.0), (mon.height - win.height - 48.0).max(0.0))
            }),
            decorations: false,
            transparent: true,
            resizable: false,
            level: window::Level::AlwaysOnTop,
            exit_on_close_request: false,
            platform_specific: window::settings::PlatformSpecific {
                application_id: "dotrino-subtitles-overlay".into(),
                ..Default::default()
            },
            ..Default::default()
        });
        self.overlay = Some(id);
        open.then(move |id| {
            Task::batch([window::enable_mouse_passthrough(id), window::monitor_size(id).map(Message::OverlaySize)])
        })
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.overlay { self.overlay_view() } else { self.control_view() }
    }

    // ---------------------------- los subtítulos -----------------------------

    fn overlay_view(&self) -> Element<'_, Message> {
        let size = self.settings.size;
        let mut c = column![].spacing(8).align_x(iced::Alignment::Center);
        for l in &self.lines {
            let color = if l.done { Color::WHITE } else { Color::from_rgb(0.86, 0.86, 0.86) };
            c = c.push(
                container(text(l.text.clone()).size(size).color(color).font(BOLD).align_x(iced::alignment::Horizontal::Center))
                    .padding([6, 16])
                    .style(|_| container::Style {
                        background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.62).into()),
                        border: iced::Border { radius: 10.0.into(), ..Default::default() },
                        ..Default::default()
                    }),
            );
        }
        container(c).width(Length::Fill).height(Length::Fill).center_x(Length::Fill).align_bottom(Length::Fill).into()
    }

    // ------------------------------- el control ------------------------------

    fn control_view(&self) -> Element<'_, Message> {
        let pal = Pal::of(self.mode);
        let mut col = column![self.top_bar(pal)];
        if let Some(e) = self.error.as_ref().or(self.settings_error.as_ref()).or(self.sources_error.as_ref()) {
            col = col.push(
                container(text(e.clone()).size(13).color(pal.danger))
                    .padding([8, 20])
                    .width(Length::Fill)
                    .style(move |_| container::Style { background: Some(pal.warn_soft.into()), ..Default::default() }),
            );
        }
        let body = column![self.manager_card(pal), self.choices(pal), self.start_button(pal)].spacing(14);
        col = col.push(container(body).padding([16, 20]).width(Length::Fill));
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style { background: Some(pal.bg.into()), ..Default::default() })
            .into()
    }

    fn top_bar(&self, pal: Pal) -> Element<'_, Message> {
        let logo = image(image::Handle::from_bytes(ICON_PNG)).width(28).height(28);
        let brand = text(self.t("Dotrino Subtítulos", "Dotrino Subtitles")).font(BRAND).size(19).color(pal.accent);
        let manager = match &self.manager {
            Some(Ok(s)) => format!("{} {} · ", self.t("gestor", "manager"), s.v.version),
            _ => String::new(),
        };
        container(
            row![logo, brand, space().width(Length::Fill), text(format!("{manager}v{VERSION}")).size(13).color(pal.text_dim)]
                .spacing(10)
                .align_y(iced::Alignment::Center)
                .padding([10, 20]),
        )
        .width(Length::Fill)
        .style(move |_| container::Style { background: Some(pal.surface.into()), ..Default::default() })
        .into()
    }

    fn task_label(&self, task: &str) -> &'static str {
        match task {
            "transcribe" => self.t("Voz a texto", "Speech to text"),
            _ => self.t("Traducir", "Translate"),
        }
    }

    /// Lo que hace falta del gestor: que esté corriendo y que cada tarea tenga su modelo bajado.
    fn manager_card(&self, pal: Pal) -> Element<'_, Message> {
        let c: Element<'_, Message> = match &self.manager {
            None => text(self.t("Buscando el gestor de modelos…", "Looking for the model manager…")).color(pal.text_dim).into(),
            Some(Err(e)) if e.code == "not-running" => column![
                text(self.t("El gestor de modelos no está corriendo.", "The model manager is not running.")).font(BOLD).size(15),
                row![
                    button(text(if self.starting_manager { self.t("Arrancando…", "Starting…") } else { self.t("Arrancarlo", "Start it") }).size(14))
                        .padding([8, 16])
                        .style(move |_, st| primary(pal, st))
                        .on_press_maybe((!self.starting_manager).then_some(Message::StartManager)),
                    button(text(self.t("Cómo instalarlo", "How to install it")).size(14))
                        .padding([8, 16])
                        .style(move |_, st| ghost(pal, st))
                        .on_press(Message::Open(models_url(self.es))),
                ]
                .spacing(8),
            ]
            .spacing(10)
            .into(),
            Some(Err(e)) => text(e.to_string()).size(13).color(pal.danger).into(),
            Some(Ok(s)) => {
                let mut c = column![].spacing(8);
                // §14: una versión del gestor que habla otro protocolo se dice, no se adivina.
                if s.v.protocol != models::PROTOCOL {
                    c = c.push(
                        text(format!(
                            "{} {} ({} {}, {} {})",
                            self.t("Esta versión no entiende el gestor", "This version does not understand the manager"),
                            s.v.version,
                            self.t("protocolo", "protocol"),
                            s.v.protocol,
                            self.t("esperaba", "expected"),
                            models::PROTOCOL
                        ))
                        .size(13)
                        .color(pal.danger),
                    );
                }
                for task in models::TASKS {
                    let mut r = row![text(self.task_label(task)).font(BOLD).size(14).width(130)].spacing(8).align_y(iced::Alignment::Center);
                    match s.model_for(task) {
                        None => r = r.push(text(self.t("sin modelo elegido", "no model chosen")).size(13).color(pal.danger)),
                        Some(m) => {
                            r = r.push(text(m.name.clone()).size(13));
                            let state = match m.state.as_str() {
                                "installing" => self.t("bajando", "downloading"),
                                "absent" => self.t("sin bajar", "not downloaded"),
                                "running" => self.t("encendido", "running"),
                                "failed" => self.t("falló", "failed"),
                                "unavailable" => self.t("no disponible aquí", "not available here"),
                                _ => self.t("listo", "ready"),
                            };
                            r = r.push(text(state).size(13).color(pal.text_dim));
                        }
                    }
                    c = c.push(r);
                    if let Some(m) = s.model_for(task) {
                        if let Some(p) = &m.progress {
                            let pct = if p.total > 0.0 { (p.done / p.total * 100.0) as f32 } else { 0.0 };
                            c = c.push(progress_bar(0.0..=100.0, pct).girth(6));
                        }
                        if let Some(e) = &m.error {
                            c = c.push(text(e.clone()).size(12).color(pal.danger));
                        }
                    }
                }
                c.into()
            }
        };
        container(c).padding([12, 14]).width(Length::Fill).style(move |_| card(pal, false)).into()
    }

    fn choices(&self, pal: Pal) -> Element<'_, Message> {
        let mut opts = vec![SourceChoice { name: None, label: self.t("Lo que suena ahora (salida por defecto)", "What is playing (default output)").into() }];
        // Primero los monitores (lo que suena por cada salida), después los micrófonos.
        let mut list: Vec<&Source> = self.sources.iter().collect();
        list.sort_by_key(|s| !s.monitor);
        for s in list {
            let label = if s.monitor {
                format!("{} {}", self.t("Lo que suena por", "What plays on"), s.description.trim_start_matches("Monitor of "))
            } else {
                format!("{} {}", self.t("Micrófono:", "Microphone:"), s.description)
            };
            opts.push(SourceChoice { name: Some(s.name.clone()), label });
        }
        let selected = opts.iter().find(|o| o.name == self.settings.source).cloned();
        let origins = lang::origins(self.es);
        let targets = lang::targets(self.es);
        let from = origins.iter().find(|l| l.code == self.settings.from).cloned();
        let to = targets.iter().find(|l| l.code == self.settings.to).cloned();
        let field = |label: &'static str, w: Element<'static, Message>| -> Element<'static, Message> {
            column![text(label).size(13).color(pal.text_dim), w].spacing(4).into()
        };
        let source_row = row![
            pick_list(opts, selected, Message::Source).width(Length::Fill).text_size(14),
            button(text("↻").size(14)).padding([6, 12]).style(move |_, st| ghost(pal, st)).on_press(Message::ReloadSources),
        ]
        .spacing(8);
        column![
            field(self.t("Qué se oye", "What to listen to"), source_row.into()),
            row![
                field(self.t("Idioma de origen", "Spoken language"), pick_list(origins, from, Message::From).width(Length::Fill).text_size(14).into()),
                field(self.t("Traducir a", "Translate to"), pick_list(targets, to, Message::To).width(Length::Fill).text_size(14).into()),
            ]
            .spacing(12),
            field(
                self.t("Tamaño de la letra", "Text size"),
                slider(18.0..=56.0, self.settings.size, Message::Size).step(2.0).into()
            ),
        ]
        .spacing(12)
        .into()
    }

    fn start_button(&self, pal: Pal) -> Element<'_, Message> {
        let label = if self.running { self.t("Quitar los subtítulos", "Hide subtitles") } else { self.t("Poner los subtítulos", "Show subtitles") };
        let enabled = self.running || self.ready();
        let b = button(text(label).size(15).font(BOLD))
            .padding([10, 22])
            .style(move |_, st| primary(pal, st))
            .on_press_maybe(enabled.then_some(Message::Toggle));
        let mut c = column![b].spacing(6);
        if self.running && self.lines.is_empty() {
            c = c.push(text(self.t("Escuchando…", "Listening…")).size(13).color(pal.text_dim));
        }
        c.into()
    }
}

fn models_url(es: bool) -> &'static str {
    if es { "https://wiki.dotrino.com/herramientas/modelos/" } else { "https://wiki.dotrino.com/en/herramientas/modelos/" }
}
