//! Conexões de rede por processo (IP Helper: `GetExtendedTcpTable` e `GetExtendedUdpTable`).
//! Só leitura, exceto `close_tcp`, que exige administrador.

use std::ffi::c_void;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6};

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP_STATE_DELETE_TCB, MIB_TCP6ROW_OWNER_PID,
    MIB_TCPROW_LH, MIB_TCPROW_LH_0, MIB_TCPROW_OWNER_PID, MIB_UDP6ROW_OWNER_PID,
    MIB_UDPROW_OWNER_PID, SetTcpEntry, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};

use crate::error::SysError;

/// Tamanho inicial do buffer; a tabela cresce se o Windows pedir mais.
const FIRST_TRY_BYTES: usize = 16 * 1024;
const TRIES: usize = 4;
/// Folga somada ao tamanho pedido, para a tabela não crescer de novo na tentativa seguinte.
const SLACK_BYTES: usize = 4096;
/// `SetTcpEntry` sem privilégio devolve 317 (e 5 com acesso negado).
const SET_ENTRY_DENIED: u32 = 317;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_NOT_FOUND: u32 = 1168;
/// Estado `LISTEN` na numeração do IP Helper.
const MIB_TCP_LISTEN: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tcp4,
    Tcp6,
    Udp4,
    Udp6,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub protocol: Protocol,
    pub pid: u32,
    pub local: SocketAddr,
    /// `None` em UDP e em TCP escutando.
    pub remote: Option<SocketAddr>,
    /// Estado TCP em texto neutro (ex.: "ESTABLISHED"); vazio em UDP.
    pub state: String,
}

/// Coletor das tabelas TCP/UDP (IP Helper).
#[derive(Default)]
pub struct ConnectionsCollector;

impl ConnectionsCollector {
    /// Tabelas TCP e UDP; falha de qualquer uma falha a amostra inteira (sem lista pela metade).
    pub fn sample(&mut self) -> Result<Vec<Connection>, SysError> {
        let mut out = tcp(AF_INET.0 as u32)?;
        out.extend(tcp(AF_INET6.0 as u32)?);
        out.extend(udp(AF_INET.0 as u32)?);
        out.extend(udp(AF_INET6.0 as u32)?);
        Ok(out)
    }
}

/// Fecha uma conexão TCP IPv4 (`SetTcpEntry`). Exige administrador; IPv6 e UDP não têm equivalente.
pub fn close_tcp(conn: &Connection) -> Result<(), SysError> {
    let row = delete_row(conn)?;
    // A linha pode vir de uma amostra antiga: confere que a mesma conexão (PID e 4-tupla) ainda existe.
    if !ConnectionsCollector.sample()?.contains(conn) {
        return Err(SysError::NotFound);
    }
    // SAFETY: `row` é uma estrutura local válida pelo tempo da chamada; a API só lê o ponteiro.
    match unsafe { SetTcpEntry(&row) } {
        0 => Ok(()),
        code => Err(set_entry_error(code)),
    }
}

/// Linha de `SetTcpEntry` que apaga a conexão (só IPv4 com endereço remoto).
fn delete_row(conn: &Connection) -> Result<MIB_TCPROW_LH, SysError> {
    let (SocketAddr::V4(local), Some(SocketAddr::V4(remote)), Protocol::Tcp4) =
        (conn.local, conn.remote, conn.protocol)
    else {
        return Err(SysError::Unsupported);
    };
    Ok(MIB_TCPROW_LH {
        Anonymous: MIB_TCPROW_LH_0 {
            State: MIB_TCP_STATE_DELETE_TCB,
        },
        dwLocalAddr: u32::from_ne_bytes(local.ip().octets()),
        dwLocalPort: u32::from(local.port().to_be()),
        dwRemoteAddr: u32::from_ne_bytes(remote.ip().octets()),
        dwRemotePort: u32::from(remote.port().to_be()),
    })
}

fn set_entry_error(code: u32) -> SysError {
    match code {
        ERROR_ACCESS_DENIED | SET_ENTRY_DENIED => SysError::AccessDenied,
        ERROR_NOT_FOUND => SysError::NotFound,
        code => SysError::from_win32("SetTcpEntry", code),
    }
}

fn tcp(family: u32) -> Result<Vec<Connection>, SysError> {
    let buf = fetch("GetExtendedTcpTable", |p, size| unsafe {
        GetExtendedTcpTable(Some(p), size, false, family, TCP_TABLE_OWNER_PID_ALL, 0)
    })?;
    Ok(if family == AF_INET.0 as u32 {
        parse_tcp4(&buf)
    } else {
        parse_tcp6(&buf)
    })
}

fn udp(family: u32) -> Result<Vec<Connection>, SysError> {
    let buf = fetch("GetExtendedUdpTable", |p, size| unsafe {
        GetExtendedUdpTable(Some(p), size, false, family, UDP_TABLE_OWNER_PID, 0)
    })?;
    Ok(if family == AF_INET.0 as u32 {
        parse_udp4(&buf)
    } else {
        parse_udp6(&buf)
    })
}

/// Chama a API até a tabela caber; devolve os bytes dela. Erro da API vira `SysError`.
fn fetch(call_name: &'static str, call: impl Fn(*mut c_void, &mut u32) -> u32) -> Result<Vec<u8>, SysError> {
    let mut words = vec![0u64; FIRST_TRY_BYTES / 8];
    for _ in 0..TRIES {
        let mut size = (words.len() * 8) as u32;
        let code = call(words.as_mut_ptr().cast(), &mut size);
        if code == NO_ERROR.0 {
            let bytes = words.as_ptr().cast::<u8>();
            // SAFETY: a API preencheu `size` bytes dentro de `words` (cabe porque devolveu NO_ERROR).
            return Ok(unsafe { std::slice::from_raw_parts(bytes, size as usize) }.to_vec());
        }
        if code != ERROR_INSUFFICIENT_BUFFER.0 {
            return Err(SysError::from_win32(call_name, code));
        }
        words = vec![0u64; (size as usize + SLACK_BYTES).div_ceil(8)];
    }
    Err(SysError::from_win32(call_name, ERROR_INSUFFICIENT_BUFFER.0))
}

/// Porta fica em ordem de rede nos 16 bits baixos.
fn port(raw: u32) -> u16 {
    u16::from_be(raw as u16)
}

fn v4(addr: u32, raw_port: u32) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(
        Ipv4Addr::from(addr.to_ne_bytes()),
        port(raw_port),
    ))
}

fn v6(addr: [u8; 16], raw_port: u32) -> SocketAddr {
    SocketAddr::V6(SocketAddrV6::new(
        Ipv6Addr::from(addr),
        port(raw_port),
        0,
        0,
    ))
}

/// Texto neutro de um estado TCP (`MIB_TCP_STATE_*`).
fn tcp_state(state: u32) -> &'static str {
    match state {
        1 => "CLOSED",
        2 => "LISTEN",
        3 => "SYN_SENT",
        4 => "SYN_RCVD",
        5 => "ESTABLISHED",
        6 => "FIN_WAIT_1",
        7 => "FIN_WAIT_2",
        8 => "CLOSE_WAIT",
        9 => "CLOSING",
        10 => "LAST_ACK",
        11 => "TIME_WAIT",
        _ => "DELETE_TCB",
    }
}

/// Lê as linhas de uma tabela `MIB_*TABLE_OWNER_PID`: um `u32` com a contagem, depois as linhas.
/// Tabela truncada: lê só o que cabe.
fn read_rows<T: Copy>(buf: &[u8]) -> Vec<T> {
    const HEADER: usize = std::mem::size_of::<u32>();
    let Some(head) = buf.get(..HEADER) else {
        return Vec::new();
    };
    let count = u32::from_ne_bytes([head[0], head[1], head[2], head[3]]) as usize;
    let size = std::mem::size_of::<T>();
    let fit = buf.len().saturating_sub(HEADER) / size;
    (0..count.min(fit))
        // SAFETY: cada linha ocupa `size` bytes dentro de `buf` (conferido em `fit`) e `T` é um
        // struct de inteiros e vetores de bytes, sem ponteiros; a leitura não exige alinhamento.
        .map(|i| unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(HEADER + i * size).cast::<T>())
        })
        .collect()
}

fn parse_tcp4(buf: &[u8]) -> Vec<Connection> {
    read_rows::<MIB_TCPROW_OWNER_PID>(buf)
        .into_iter()
        .map(|r| Connection {
            protocol: Protocol::Tcp4,
            pid: r.dwOwningPid,
            local: v4(r.dwLocalAddr, r.dwLocalPort),
            remote: (r.dwState != MIB_TCP_LISTEN).then(|| v4(r.dwRemoteAddr, r.dwRemotePort)),
            state: tcp_state(r.dwState).to_owned(),
        })
        .collect()
}

fn parse_tcp6(buf: &[u8]) -> Vec<Connection> {
    read_rows::<MIB_TCP6ROW_OWNER_PID>(buf)
        .into_iter()
        .map(|r| Connection {
            protocol: Protocol::Tcp6,
            pid: r.dwOwningPid,
            local: v6(r.ucLocalAddr, r.dwLocalPort),
            remote: (r.dwState != MIB_TCP_LISTEN).then(|| v6(r.ucRemoteAddr, r.dwRemotePort)),
            state: tcp_state(r.dwState).to_owned(),
        })
        .collect()
}

fn parse_udp4(buf: &[u8]) -> Vec<Connection> {
    read_rows::<MIB_UDPROW_OWNER_PID>(buf)
        .into_iter()
        .map(|r| Connection {
            protocol: Protocol::Udp4,
            pid: r.dwOwningPid,
            local: v4(r.dwLocalAddr, r.dwLocalPort),
            remote: None,
            state: String::new(),
        })
        .collect()
}

fn parse_udp6(buf: &[u8]) -> Vec<Connection> {
    read_rows::<MIB_UDP6ROW_OWNER_PID>(buf)
        .into_iter()
        .map(|r| Connection {
            protocol: Protocol::Udp6,
            pid: r.dwOwningPid,
            local: v6(r.ucLocalAddr, r.dwLocalPort),
            remote: None,
            state: String::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes de uma tabela sintética: contagem seguida das linhas, como o IP Helper devolve.
    fn table_bytes<T: Copy>(rows: &[T]) -> Vec<u8> {
        let mut out = (rows.len() as u32).to_ne_bytes().to_vec();
        for row in rows {
            // SAFETY: lê os bytes de um struct Copy de layout fixo, só para montar o buffer do teste.
            let bytes = unsafe {
                std::slice::from_raw_parts((row as *const T).cast::<u8>(), std::mem::size_of::<T>())
            };
            out.extend_from_slice(bytes);
        }
        out
    }

    fn tcp_row(
        state: u32,
        local: ([u8; 4], u16),
        remote: ([u8; 4], u16),
        pid: u32,
    ) -> MIB_TCPROW_OWNER_PID {
        MIB_TCPROW_OWNER_PID {
            dwState: state,
            dwLocalAddr: u32::from_ne_bytes(local.0),
            dwLocalPort: u32::from(local.1.to_be()),
            dwRemoteAddr: u32::from_ne_bytes(remote.0),
            dwRemotePort: u32::from(remote.1.to_be()),
            dwOwningPid: pid,
        }
    }

    #[test]
    fn parses_tcp4_rows_with_ports_in_network_order() {
        let rows = [tcp_row(
            5,
            ([192, 168, 0, 2], 51000),
            ([93, 184, 216, 34], 443),
            4242,
        )];
        let conns = parse_tcp4(&table_bytes(&rows));
        assert_eq!(conns.len(), 1);
        assert_eq!(conns[0].protocol, Protocol::Tcp4);
        assert_eq!(conns[0].pid, 4242);
        assert_eq!(conns[0].local, "192.168.0.2:51000".parse().unwrap());
        assert_eq!(conns[0].remote, Some("93.184.216.34:443".parse().unwrap()));
        assert_eq!(conns[0].state, "ESTABLISHED");
    }

    #[test]
    fn listening_tcp_has_no_remote() {
        let rows = [tcp_row(2, ([0, 0, 0, 0], 8080), ([0, 0, 0, 0], 0), 7)];
        let conns = parse_tcp4(&table_bytes(&rows));
        assert_eq!(conns[0].remote, None);
        assert_eq!(conns[0].state, "LISTEN");
    }

    #[test]
    fn truncated_table_keeps_only_complete_rows() {
        let rows = [
            tcp_row(2, ([127, 0, 0, 1], 1), ([0; 4], 0), 1),
            tcp_row(2, ([127, 0, 0, 1], 2), ([0; 4], 0), 2),
        ];
        let mut bytes = table_bytes(&rows);
        bytes.truncate(bytes.len() - 1);
        assert_eq!(parse_tcp4(&bytes).len(), 1);
        assert!(parse_tcp4(&[]).is_empty());
    }

    #[test]
    fn udp_rows_have_no_remote_or_state() {
        let rows = [MIB_UDPROW_OWNER_PID {
            dwLocalAddr: u32::from_ne_bytes([127, 0, 0, 1]),
            dwLocalPort: u32::from(53u16.to_be()),
            dwOwningPid: 9,
        }];
        let conns = parse_udp4(&table_bytes(&rows));
        assert_eq!(conns[0].protocol, Protocol::Udp4);
        assert_eq!(conns[0].local, "127.0.0.1:53".parse().unwrap());
        assert_eq!(conns[0].remote, None);
        assert!(conns[0].state.is_empty());
    }

    #[test]
    fn close_refuses_ipv6_and_udp_without_calling_windows() {
        let v6 = Connection {
            protocol: Protocol::Tcp6,
            pid: 1,
            local: "[::1]:1".parse().unwrap(),
            remote: Some("[::1]:2".parse().unwrap()),
            state: "ESTABLISHED".into(),
        };
        assert_eq!(close_tcp(&v6), Err(SysError::Unsupported));
        let udp = Connection {
            protocol: Protocol::Udp4,
            pid: 1,
            local: "127.0.0.1:1".parse().unwrap(),
            remote: None,
            state: String::new(),
        };
        assert_eq!(close_tcp(&udp), Err(SysError::Unsupported));
    }

    #[test]
    fn sample_sees_own_listener() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let conns = ConnectionsCollector.sample().expect("tabela de conexões");
        let mine = conns
            .iter()
            .any(|c| c.pid == std::process::id() && c.local.port() == port && c.state == "LISTEN");
        assert!(mine, "o próprio listener deveria aparecer na tabela");
    }
}
