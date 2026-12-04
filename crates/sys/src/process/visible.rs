//! Processos com janela de nível superior visível (EnumWindows → PID).

use std::collections::HashSet;

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};

/// PIDs que possuem pelo menos uma janela visível. Falha de enumeração → conjunto parcial (sem log: é só a marca "App").
pub(super) fn visible_window_pids() -> HashSet<u32> {
    let mut pids = HashSet::new();
    let lparam = LPARAM(&mut pids as *mut HashSet<u32> as isize);
    // SAFETY: a callback só roda durante EnumWindows, enquanto `pids` (e o ponteiro) está vivo.
    let _ = unsafe { EnumWindows(Some(collect_visible), lparam) };
    pids
}

unsafe extern "system" fn collect_visible(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` aponta para o HashSet de `visible_window_pids`, vivo até o fim do EnumWindows.
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            (*(lparam.0 as *mut HashSet<u32>)).insert(pid);
        }
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumeration_completes_and_returns_a_set_without_pid_zero_windows() {
        // Smoke: a enumeração termina; o conjunto não tem PID 0 (janelas reais têm dono).
        let pids = visible_window_pids();
        assert!(!pids.contains(&0));
    }
}
