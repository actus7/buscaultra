//! Thread única que fala com o SCM: amostra a lista e executa ações, em ordem, fora da interface.
//! O estado (lista, seleção, tabela) fica num `Link` estático, porque o `App` não guarda a aba.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use buscaultra_sys::elevation::is_elevated;
use buscaultra_sys::services::{
    Service, ServiceAction, ServiceState, ServicesCollector, StartType,
};
use buscaultra_view::action_text::action_error;
use buscaultra_view::sort::SortSpec;
use eframe::egui;

use crate::table::TableState;

/// Intervalo da amostragem enquanto a aba está visível.
const SAMPLE_EVERY: Duration = Duration::from_secs(2);

/// Pedido para a thread do SCM.
pub enum Job {
    Sample,
    /// `done` é o aviso de sucesso, já com o nome de exibição.
    Control {
        name: String,
        action: ServiceAction,
        done: String,
    },
}

/// Amostra usada, filtro digitado e índices visíveis que ela produziu.
/// Ordem exibida guardada com a lista, filtro e colunas ordenadas que a produziram.
pub type FilterOrder = (Arc<[Service]>, String, SortSpec<&'static str>, Arc<[usize]>);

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

/// Contagens do cabeçalho, calculadas uma vez por amostra (não por quadro).
#[derive(Default, Clone, Copy)]
pub struct Counts {
    pub total: usize,
    pub running: usize,
    /// Automáticos (ou atrasados) que estão parados: candidatos a falha.
    pub auto_stopped: usize,
}

impl Counts {
    pub fn of(rows: &[Service]) -> Self {
        let auto = |s: &Service| {
            matches!(
                s.start_type,
                StartType::Automatic | StartType::AutomaticDelayed
            )
        };
        Self {
            total: rows.len(),
            running: rows
                .iter()
                .filter(|s| s.state == ServiceState::Running)
                .count(),
            auto_stopped: rows
                .iter()
                .filter(|s| auto(s) && s.state == ServiceState::Stopped)
                .count(),
        }
    }
}

pub struct Link {
    jobs: Sender<(Job, egui::Context)>,
    events: Receiver<Event>,
    pub rows: Arc<[Service]>,
    /// Índices visíveis do último filtro e ordem.
    pub order: Option<FilterOrder>,
    /// Colunas ordenadas, em ordem de prioridade (clicar cicla a coluna).
    pub sort: SortSpec<&'static str>,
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
    pub counts: Counts,
    /// Serviço aguardando confirmação para parar: nome interno e nome de exibição.
    pub confirm_stop: Option<(String, String)>,
    /// Serviço cujas propriedades estão abertas.
    pub props: Option<Service>,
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
                    Job::Control { name, action, done } => {
                        Event::Done(match collector.control(&name, action) {
                            Ok(()) => Notice {
                                text: done,
                                error: false,
                            },
                            Err(error) => Notice {
                                text: action_error(error),
                                error: true,
                            },
                        })
                    }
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
            sort: SortSpec::default(),
            failure: None,
            loaded: false,
            busy: false,
            last_sample: None,
            table: TableState::default(),
            selected: None,
            elevated: is_elevated(),
            counts: Counts::default(),
            confirm_stop: None,
            props: None,
        }
    }

    /// Recebe o que a thread devolveu desde o último quadro.
    pub fn poll(&mut self) -> Vec<Notice> {
        let mut notices = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Rows(rows, failure) => {
                    self.counts = Counts::of(&rows);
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

    /// Serviço selecionado, se ainda estiver na lista.
    pub fn selected_service(&self) -> Option<&Service> {
        let name = self.selected.as_deref()?;
        self.rows.iter().find(|s| s.name == name)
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
