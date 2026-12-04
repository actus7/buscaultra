//! Thread única que fala com o SCM: amostra a lista e executa ações, em ordem, fora da interface.
//! O estado (lista, seleção, tabela) fica num `Link` estático, porque o `App` não guarda a aba.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use buscaultra_sys::elevation::is_elevated;
use buscaultra_sys::services::{Service, ServiceAction, ServicesCollector};
use buscaultra_view::action_text::action_error;
use eframe::egui;

use crate::table::TableState;

/// Intervalo da amostragem enquanto a aba está visível.
const SAMPLE_EVERY: Duration = Duration::from_secs(2);

/// Pedido para a thread do SCM.
pub enum Job {
    Sample,
    /// `done` é o aviso de sucesso, já com o nome de exibição.
    Control { name: String, action: ServiceAction, done: String },
}

/// Amostra usada, filtro digitado e índices visíveis que ela produziu.
pub type FilterOrder = (Arc<[Service]>, String, Arc<[usize]>);

/// Aviso em texto para a barra de avisos.
pub struct Notice {
    pub text: String,
    pub error: bool,
}

enum Event {
    /// Lista e, se a enumeração falhou no meio, o motivo (lista incompleta).
    Rows(Arc<[Service]>, Option<String>),
    Done(Notice),
}

pub struct Link {
    jobs: Sender<(Job, egui::Context)>,
    events: Receiver<Event>,
    pub rows: Arc<[Service]>,
    /// Índices visíveis do último filtro.
    pub order: Option<FilterOrder>,
    /// Motivo de a lista estar incompleta, se a última amostra falhou.
    pub failure: Option<String>,
    /// Já chegou pelo menos uma amostra.
    pub loaded: bool,
    /// Uma amostra está em curso.
    busy: bool,
    last_sample: Option<Instant>,
    pub table: TableState,
    /// Nome interno do serviço selecionado.
    pub selected: Option<String>,
    /// Processo com privilégio de administrador (ações exigem).
    pub elevated: bool,
}

static LINK: LazyLock<Mutex<Link>> = LazyLock::new(|| Mutex::new(Link::spawn()));

/// Acesso exclusivo ao estado da aba. Quem chama não deve segurar o bloqueio por muito tempo.
pub fn with<R>(f: impl FnOnce(&mut Link) -> R) -> R {
    let mut guard = LINK.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut guard)
}

impl Link {
    fn spawn() -> Self {
        let (jobs, job_rx) = mpsc::channel::<(Job, egui::Context)>();
        let (event_tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            let mut collector = ServicesCollector::default();
            for (job, ctx) in job_rx {
                let event = match job {
                    Job::Sample => {
                        let sample = collector.sample();
                        Event::Rows(Arc::from(sample.services), sample.error.map(action_error))
                    }
                    Job::Control { name, action, done } => Event::Done(match collector.control(&name, action) {
                        Ok(()) => Notice { text: done, error: false },
                        Err(error) => Notice { text: action_error(error), error: true },
                    }),
                };
                if event_tx.send(event).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self {
            jobs,
            events,
            rows: Arc::from(Vec::new()),
            order: None,
            failure: None,
            loaded: false,
            busy: false,
            last_sample: None,
            table: TableState::default(),
            selected: None,
            elevated: is_elevated(),
        }
    }

    /// Recebe o que a thread devolveu desde o último quadro.
    pub fn poll(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Rows(rows, failure) => {
                    self.rows = rows;
                    self.failure = failure;
                    self.loaded = true;
                    self.busy = false;
                }
                Event::Done(notice) => {
                    // Uma ação pode ter mudado o estado: amostra de novo já no próximo quadro.
                    self.last_sample = None;
                    notices.push(notice);
                }
            }
        }
        notices
    }

    /// Pede uma amostra se a anterior já tiver envelhecido e nenhuma estiver em curso.
    pub fn want_sample(&mut self, ctx: &egui::Context) {
        let due = self.last_sample.is_none_or(|t| t.elapsed() >= SAMPLE_EVERY);
        if due && !self.busy {
            self.busy = true;
            self.last_sample = Some(Instant::now());
            self.send(Job::Sample, ctx);
        }
        ctx.request_repaint_after(SAMPLE_EVERY);
    }

    pub fn send(&self, job: Job, ctx: &egui::Context) {
        // A thread vive enquanto o processo viver; falha de envio não tem o que fazer.
        let _ = self.jobs.send((job, ctx.clone()));
    }
}
