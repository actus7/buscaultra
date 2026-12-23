//! Estado journaled da troca do Gerenciador de Tarefas. Funções puras sobre o
//! trait `Store`: o registro real fica em `ifeo.rs` e o diário em `journal.rs`.
//! O diário é gravado antes da primeira escrita no registro, e cada passo
//! confere o valor lido antes de agir.
//!
//! Este arquivo não usa `crate::`: o bin `buscaultra-taskmgr-recover` o inclui
//! por `#[path]`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Outro programa já usa o IFEO do taskmgr.exe: nada é alterado.
    Foreign,
    /// O valor mudou entre a leitura e a escrita: nada é alterado.
    Changed,
    /// Depois da ativação, outro programa mudou o valor: ele não é revertido.
    Modified,
    /// A releitura não bate com o que foi escrito.
    Verify,
    /// Falha do registro ou do diário. `denied` = o Windows negou o acesso.
    Io { denied: bool, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io {
            denied: error.kind() == std::io::ErrorKind::PermissionDenied,
            message: error.to_string(),
        }
    }
}

/// O valor `Debugger` do IFEO, do jeito que importa para a decisão.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Debugger {
    #[default]
    Absent,
    /// REG_SZ com este texto.
    Text(String),
    /// Qualquer outro tipo de valor: sempre de outro programa.
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub debugger: Debugger,
    /// Existe `UseFilter`: o Windows filtra o taskmgr por outra regra.
    pub filtered: bool,
    /// Existem subchaves (ex.: PerfOptions), que pertencem a outro programa.
    pub has_subkeys: bool,
}

impl Observation {
    /// Nada no IFEO do taskmgr.exe: é seguro escrever.
    pub fn is_clean(&self) -> bool {
        self.debugger == Debugger::Absent && !self.filtered && !self.has_subkeys
    }

    /// Exatamente o nosso valor, e nada além dele.
    pub fn is_ours(&self, replacement: &str) -> bool {
        !self.filtered && !self.has_subkeys && self.debugger == Debugger::Text(replacement.to_owned())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Prepared,
    Active,
    Restoring,
    Restored,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journal {
    pub version: u32,
    pub replacement: String,
    pub phase: Phase,
}

impl Journal {
    pub fn new(replacement: &str) -> Self {
        Self { version: 1, replacement: replacement.to_owned(), phase: Phase::Prepared }
    }
}

pub trait Store {
    fn observe(&mut self) -> Result<Observation>;
    fn write_debugger(&mut self, value: Option<&str>) -> Result<()>;
    fn save(&mut self, journal: &Journal) -> Result<()>;
}

/// Ativa a troca. Só age sobre um IFEO limpo; devolve o diário ativo.
pub fn enable(store: &mut impl Store, replacement: &str) -> Result<Journal> {
    let before = store.observe()?;
    if !before.is_clean() {
        return Err(Error::Foreign);
    }
    let mut journal = Journal::new(replacement);
    store.save(&journal)?;
    if store.observe()? != before {
        return Err(Error::Changed);
    }
    if let Err(error) = store.write_debugger(Some(replacement)) {
        return Err(rollback(store, &mut journal, error));
    }
    if !store.observe()?.is_ours(replacement) {
        return Err(rollback(store, &mut journal, Error::Verify));
    }
    journal.phase = Phase::Active;
    if let Err(error) = store.save(&journal) {
        return Err(rollback(store, &mut journal, error));
    }
    Ok(journal)
}

/// Desfaz o que a ativação escreveu. Se a restauração também falhar, vale o
/// erro dela: o diário continua gravado para a próxima tentativa.
fn rollback(store: &mut impl Store, journal: &mut Journal, error: Error) -> Error {
    match restore(store, journal) {
        Ok(()) => error,
        Err(recovery) => recovery,
    }
}

/// Restaura o IFEO limpo. Um valor de outro programa nunca é removido.
pub fn restore(store: &mut impl Store, journal: &mut Journal) -> Result<()> {
    let actual = store.observe()?;
    if actual.is_clean() {
        journal.phase = Phase::Restored;
        return store.save(journal);
    }
    if !actual.is_ours(&journal.replacement) {
        return Err(Error::Modified);
    }
    journal.phase = Phase::Restoring;
    store.save(journal)?;
    if store.observe()? != actual {
        return Err(Error::Changed);
    }
    store.write_debugger(None)?;
    if !store.observe()?.is_clean() {
        return Err(Error::Verify);
    }
    journal.phase = Phase::Restored;
    store.save(journal)
}

/// Como `restore`, mas depois de uma restauração concluída o valor que
/// aparecer depois pertence a outro programa e fica intocado.
pub fn settle(store: &mut impl Store, journal: &mut Journal) -> Result<()> {
    if journal.phase == Phase::Restored && !store.observe()?.is_ours(&journal.replacement) {
        return Ok(());
    }
    restore(store, journal)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registro em memória; `fail_*` simulam queda no meio do caminho.
    #[derive(Default)]
    struct Memory {
        live: Observation,
        disk: Option<Journal>,
        writes: usize,
        fail_save: Option<Phase>,
        fail_write: bool,
        observed: usize,
        change_on: Option<usize>,
    }

    impl Store for Memory {
        fn observe(&mut self) -> Result<Observation> {
            self.observed += 1;
            if self.change_on == Some(self.observed) {
                self.live.debugger = Debugger::Text("outro.exe".into());
            }
            Ok(self.live.clone())
        }
        fn save(&mut self, journal: &Journal) -> Result<()> {
            if self.fail_save == Some(journal.phase) {
                return Err(Error::Io { denied: false, message: "disco cheio".into() });
            }
            self.disk = Some(journal.clone());
            Ok(())
        }
        fn write_debugger(&mut self, value: Option<&str>) -> Result<()> {
            if self.fail_write {
                return Err(Error::Io { denied: true, message: "negado".into() });
            }
            self.live.debugger = value.map_or(Debugger::Absent, |text| Debugger::Text(text.into()));
            self.writes += 1;
            Ok(())
        }
    }

    const OURS: &str = "\"C:\\BuscaUltra\\launcher.exe\"";

    fn text(value: &str) -> Debugger {
        Debugger::Text(value.into())
    }

    #[test]
    fn enable_and_restore_are_durable_and_idempotent() {
        let mut s = Memory::default();
        let mut j = enable(&mut s, OURS).unwrap();
        assert_eq!(s.disk.as_ref().unwrap().phase, Phase::Active);
        assert!(s.live.is_ours(OURS));
        restore(&mut s, &mut j).unwrap();
        restore(&mut s, &mut j).unwrap();
        assert!(s.live.is_clean());
        assert_eq!(s.writes, 2);
    }

    #[test]
    fn refuses_foreign_debugger_filter_and_subkeys_without_writing() {
        let foreign = [
            Observation { debugger: text(""), ..Default::default() },
            Observation { debugger: Debugger::Other, ..Default::default() },
            Observation { debugger: text("procexp64.exe"), ..Default::default() },
            Observation { filtered: true, ..Default::default() },
            Observation { has_subkeys: true, ..Default::default() },
        ];
        for live in foreign {
            let mut s = Memory { live: live.clone(), ..Default::default() };
            assert_eq!(enable(&mut s, OURS).unwrap_err(), Error::Foreign);
            assert_eq!(s.live, live);
            assert!(s.disk.is_none());
        }
    }

    #[test]
    fn backup_failure_never_changes_registry_and_commit_failure_rolls_back() {
        let mut s = Memory { fail_save: Some(Phase::Prepared), ..Default::default() };
        assert!(enable(&mut s, OURS).is_err());
        assert_eq!(s.writes, 0);
        assert!(s.live.is_clean());

        let mut s = Memory { fail_save: Some(Phase::Active), ..Default::default() };
        assert!(enable(&mut s, OURS).is_err());
        assert!(s.live.is_clean());
    }

    #[test]
    fn value_changed_between_read_and_write_is_not_overwritten() {
        let mut s = Memory { change_on: Some(2), ..Default::default() };
        assert_eq!(enable(&mut s, OURS).unwrap_err(), Error::Changed);
        assert_eq!(s.writes, 0);
    }

    #[test]
    fn interrupted_enable_and_restore_recover_from_journal() {
        for phase in [Phase::Prepared, Phase::Active, Phase::Restoring] {
            let mut s = Memory::default();
            let mut j = enable(&mut s, OURS).unwrap();
            j.phase = phase;
            s.save(&j).unwrap();
            let mut recovered = s.disk.clone().unwrap();
            settle(&mut s, &mut recovered).unwrap();
            assert!(s.live.is_clean(), "fase {phase:?}");
        }
    }

    #[test]
    fn foreign_value_after_restore_is_left_alone() {
        let mut s = Memory::default();
        let mut j = enable(&mut s, OURS).unwrap();
        restore(&mut s, &mut j).unwrap();
        s.live.debugger = text("procexp64.exe");
        let mut loaded = s.disk.clone().unwrap();
        settle(&mut s, &mut loaded).unwrap();
        assert_eq!(s.live.debugger, text("procexp64.exe"));
        assert_eq!(s.disk.unwrap().phase, Phase::Restored);
    }

    #[test]
    fn unfinished_journal_refuses_someone_elses_value() {
        for phase in [Phase::Prepared, Phase::Active, Phase::Restoring] {
            let mut s = Memory::default();
            let mut j = enable(&mut s, OURS).unwrap();
            j.phase = phase;
            s.live.debugger = text("procexp64.exe");
            assert_eq!(settle(&mut s, &mut j).unwrap_err(), Error::Modified);
            assert_eq!(s.live.debugger, text("procexp64.exe"));
        }
    }

    #[test]
    fn failed_restore_keeps_ownership_and_journal_for_retry() {
        let mut s = Memory::default();
        let mut j = enable(&mut s, OURS).unwrap();
        s.fail_write = true;
        assert!(restore(&mut s, &mut j).is_err());
        assert!(s.live.is_ours(OURS));
        assert_eq!(s.disk.unwrap().phase, Phase::Restoring);
    }
}
