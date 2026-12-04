//! Menu de contexto da aba Conexões. `connection_menu` é função pura sobre a linha escolhida;
//! `actions.rs` aplica a ação.

use buscaultra_sys::connections::{Connection, Protocol};

use super::Owner;
use crate::theme::icon;
use crate::widgets::MenuEntry;

/// Ação escolhida no menu da linha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConnAct {
    GoProcess,
    CopyLocal,
    CopyRemote,
    CopyRow,
    CloseConn,
    KillOwner,
}

/// Linha escolhida e o dono dela, se ainda estiver no roster.
#[derive(Debug, Default, Clone)]
pub(super) struct MenuCtx {
    pub conn: Option<Connection>,
    pub owner: Option<Owner>,
}

fn item(id: ConnAct, label: &'static str, icon: &'static str, enabled: bool) -> MenuEntry<ConnAct> {
    MenuEntry::Item { id, label, icon, shortcut: None, danger: false, enabled }
}

/// Itens do menu de uma conexão. Sem linha, todos ficam desabilitados.
pub(super) fn connection_menu(m: &MenuCtx) -> Vec<MenuEntry<ConnAct>> {
    let conn = m.conn.as_ref();
    let has_owner = m.owner.is_some();
    let has_remote = conn.is_some_and(|c| c.remote.is_some());
    let can_close = conn.is_some_and(|c| c.protocol == Protocol::Tcp4 && c.remote.is_some());
    vec![
        item(ConnAct::GoProcess, "Ir para o processo", icon::PC, has_owner),
        MenuEntry::Separator,
        item(ConnAct::CopyLocal, "Copiar endereço local", icon::COPY, conn.is_some()),
        item(ConnAct::CopyRemote, "Copiar endereço remoto", icon::COPY, has_remote),
        item(ConnAct::CopyRow, "Copiar linha", icon::COPY, conn.is_some()),
        MenuEntry::Separator,
        MenuEntry::Item {
            id: ConnAct::CloseConn,
            label: "Encerrar conexão",
            icon: icon::CLEAR,
            shortcut: None,
            danger: true,
            enabled: can_close,
        },
        MenuEntry::Item {
            id: ConnAct::KillOwner,
            label: "Encerrar processo",
            icon: icon::CLEAR,
            shortcut: None,
            danger: true,
            enabled: has_owner,
        },
    ]
}

/// Linha copiada: endereços, estado e processo dono, separados por espaço.
pub(super) fn row_text(conn: &Connection, owner: Option<&Owner>) -> String {
    let remote = conn.remote.map_or_else(|| "—".to_owned(), |r| r.to_string());
    let who = owner.map_or_else(|| format!("PID {}", conn.pid), |o| format!("{} (PID {})", o.name, conn.pid));
    format!("{} → {}  {}  {}", conn.local, remote, conn.state, who)
}

#[cfg(test)]
mod tests {
    use super::*;
    use buscaultra_sys::process::ProcessKey;
    use std::net::{Ipv4Addr, SocketAddr};
    use std::sync::Arc;

    fn conn(protocol: Protocol, remote: bool) -> Connection {
        Connection {
            protocol,
            pid: 7,
            local: SocketAddr::from((Ipv4Addr::LOCALHOST, 5000)),
            remote: remote.then_some(SocketAddr::from((Ipv4Addr::new(10, 0, 0, 1), 443))),
            state: "ESTABLISHED".to_owned(),
        }
    }

    fn owner() -> Owner {
        Owner { key: ProcessKey { pid: 7, birth: 1 }, name: Arc::from("chrome.exe"), image: None }
    }

    fn enabled_of(entries: &[MenuEntry<ConnAct>], id: ConnAct) -> bool {
        entries
            .iter()
            .any(|e| matches!(e, MenuEntry::Item { id: i, enabled, .. } if *i == id && *enabled))
    }

    #[test]
    fn empty_menu_disables_every_action() {
        let menu = connection_menu(&MenuCtx::default());
        for id in [ConnAct::GoProcess, ConnAct::CopyLocal, ConnAct::CopyRemote, ConnAct::CopyRow, ConnAct::CloseConn, ConnAct::KillOwner] {
            assert!(!enabled_of(&menu, id), "{id:?} sem linha");
        }
    }

    #[test]
    fn established_tcp_with_owner_enables_close_and_kill() {
        let m = MenuCtx { conn: Some(conn(Protocol::Tcp4, true)), owner: Some(owner()) };
        let menu = connection_menu(&m);
        assert!(enabled_of(&menu, ConnAct::CloseConn));
        assert!(enabled_of(&menu, ConnAct::KillOwner));
        assert!(enabled_of(&menu, ConnAct::GoProcess));
        assert!(enabled_of(&menu, ConnAct::CopyRemote));
    }

    #[test]
    fn listening_socket_has_no_remote_nor_close() {
        let m = MenuCtx { conn: Some(conn(Protocol::Tcp4, false)), owner: None };
        let menu = connection_menu(&m);
        assert!(!enabled_of(&menu, ConnAct::CopyRemote));
        assert!(!enabled_of(&menu, ConnAct::CloseConn));
        assert!(!enabled_of(&menu, ConnAct::GoProcess));
        assert!(enabled_of(&menu, ConnAct::CopyLocal));
    }

    #[test]
    fn row_text_names_both_ends_state_and_owner() {
        let text = row_text(&conn(Protocol::Tcp4, true), Some(&owner()));
        assert_eq!(text, "127.0.0.1:5000 → 10.0.0.1:443  ESTABLISHED  chrome.exe (PID 7)");
        assert!(row_text(&conn(Protocol::Tcp4, false), None).contains("→ —"));
    }
}
