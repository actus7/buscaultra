//! Tabela única das classes de prioridade: valor do Windows ↔ `PriorityClass`.

use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, REALTIME_PRIORITY_CLASS,
};

use super::PriorityClass;

const CLASSES: [(PriorityClass, u32); 6] = [
    (PriorityClass::Idle, IDLE_PRIORITY_CLASS.0),
    (PriorityClass::BelowNormal, BELOW_NORMAL_PRIORITY_CLASS.0),
    (PriorityClass::Normal, NORMAL_PRIORITY_CLASS.0),
    (PriorityClass::AboveNormal, ABOVE_NORMAL_PRIORITY_CLASS.0),
    (PriorityClass::High, HIGH_PRIORITY_CLASS.0),
    (PriorityClass::Realtime, REALTIME_PRIORITY_CLASS.0),
];

/// Flags do Windows para a classe. A tabela cobre todas as variantes.
pub(crate) fn flags_of(class: PriorityClass) -> u32 {
    CLASSES
        .iter()
        .find(|(c, _)| *c == class)
        .map_or(NORMAL_PRIORITY_CLASS.0, |(_, flags)| *flags)
}

/// Classe para as flags devolvidas por `GetPriorityClass` (`None` se desconhecidas).
pub(crate) fn class_of(flags: u32) -> Option<PriorityClass> {
    CLASSES.iter().find(|(_, f)| *f == flags).map(|(class, _)| *class)
}
