//! Tabela de interfaces (GetIfTable2) e endereços por adaptador (GetAdaptersAddresses).

use std::collections::HashMap;

use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
    GetAdaptersAddresses, GetIfTable2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_IF_TABLE2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKET_ADDRESS};

use super::{Row, global_v6, ipv4_text};

/// Endereços por LUID: (IPv4, IPv6 global).
pub(super) type Addresses = HashMap<u64, (Option<String>, Option<String>)>;

const FLAG_HARDWARE: u8 = 0x01;
const FLAG_FILTER: u8 = 0x02;
const ERROR_BUFFER_OVERFLOW: u32 = 111;
const ADDRESS_ATTEMPTS: usize = 3;
const ADDRESS_BUFFER_BYTES: u32 = 16 * 1024;
/// Offsets de `sockaddr_in` e `sockaddr_in6`.
const SOCKADDR_V4_ADDR: std::ops::Range<usize> = 4..8;
const SOCKADDR_V6_ADDR: std::ops::Range<usize> = 8..24;
const SOCKADDR_MIN_BYTES: usize = 8;

pub(super) fn rows() -> Vec<Row> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    // SAFETY: GetIfTable2 aloca a tabela; ela é liberada com FreeMibTable logo abaixo.
    let status = unsafe { GetIfTable2(&mut table) };
    if status.0 != 0 {
        eprintln!("buscaultra: rede: tabela de interfaces falhou ({:#x})", status.0);
        return Vec::new();
    }
    if table.is_null() {
        return Vec::new();
    }
    // SAFETY: a tabela tem NumEntries linhas válidas até FreeMibTable.
    let rows = unsafe {
        let count = (*table).NumEntries as usize;
        std::slice::from_raw_parts((*table).Table.as_ptr(), count)
            .iter()
            .map(row)
            .collect()
    };
    // SAFETY: a tabela foi alocada por GetIfTable2 e não é mais usada.
    unsafe { FreeMibTable(table.cast()) };
    rows
}

fn row(raw: &MIB_IF_ROW2) -> Row {
    let flags = raw.InterfaceAndOperStatusFlags._bitfield;
    // SAFETY: LUID é um union de um campo só; leitura do valor.
    let luid = unsafe { raw.InterfaceLuid.Value };
    Row {
        luid,
        guid: raw.InterfaceGuid.to_u128(),
        name: wide_text(&raw.Alias),
        if_type: raw.Type,
        hardware: flags & FLAG_HARDWARE != 0,
        filter: flags & FLAG_FILTER != 0,
        up: raw.OperStatus == IfOperStatusUp,
        in_octets: raw.InOctets,
        out_octets: raw.OutOctets,
        link_bps: raw.ReceiveLinkSpeed.max(raw.TransmitLinkSpeed),
    }
}

/// Texto UTF-16 até o terminador zero.
fn wide_text(units: &[u16]) -> String {
    let end = units.iter().position(|&unit| unit == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

pub(super) fn addresses() -> Addresses {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = ADDRESS_BUFFER_BYTES;
    let mut buffer = aligned_buffer(size);
    for _ in 0..ADDRESS_ATTEMPTS {
        // SAFETY: `buffer` tem `size` bytes vivos e alinhados a 8; `size` é local.
        let status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_UNSPEC.0),
                flags,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            )
        };
        match status {
            0 => return walk(buffer.as_ptr().cast()),
            ERROR_BUFFER_OVERFLOW => buffer = aligned_buffer(size),
            code => {
                eprintln!("buscaultra: rede: endereços falharam ({code:#x})");
                return Addresses::new();
            }
        }
    }
    Addresses::new()
}

/// Buffer de u64 para ter alinhamento de 8 bytes, como exige a lista de adaptadores.
fn aligned_buffer(bytes: u32) -> Vec<u64> {
    vec![0u64; (bytes as usize).div_ceil(8)]
}

fn walk(mut adapter: *const IP_ADAPTER_ADDRESSES_LH) -> Addresses {
    let mut map = Addresses::new();
    while !adapter.is_null() {
        // SAFETY: a lista vive no buffer de `addresses`, que segue vivo durante esta função.
        let entry = unsafe { &*adapter };
        let (mut ipv4, mut ipv6) = (None, None);
        let mut unicast = entry.FirstUnicastAddress;
        while !unicast.is_null() {
            // SAFETY: cada endereço unicast vem da mesma lista viva.
            let address = unsafe { &*unicast };
            record(&mut ipv4, &mut ipv6, &address.Address);
            unicast = address.Next;
        }
        // SAFETY: LUID é um union de um campo só; leitura do valor.
        let luid = unsafe { entry.Luid.Value };
        map.insert(luid, (ipv4, ipv6));
        adapter = entry.Next;
    }
    map
}

/// Guarda o primeiro IPv4 e o primeiro IPv6 global de um endereço.
fn record(ipv4: &mut Option<String>, ipv6: &mut Option<String>, address: &SOCKET_ADDRESS) {
    let len = address.iSockaddrLength.max(0) as usize;
    if address.lpSockaddr.is_null() || len < SOCKADDR_MIN_BYTES {
        return;
    }
    // SAFETY: `lpSockaddr` aponta para `len` bytes do buffer de endereços, vivo na chamada.
    let bytes = unsafe { std::slice::from_raw_parts(address.lpSockaddr.cast::<u8>(), len) };
    let family = u16::from_le_bytes([bytes[0], bytes[1]]);
    if family == AF_INET.0 && ipv4.is_none() {
        *ipv4 = octets::<4>(bytes, SOCKADDR_V4_ADDR).map(ipv4_text);
    } else if family == AF_INET6.0 && ipv6.is_none() {
        *ipv6 = octets::<16>(bytes, SOCKADDR_V6_ADDR).and_then(global_v6);
    }
}

fn octets<const N: usize>(bytes: &[u8], range: std::ops::Range<usize>) -> Option<[u8; N]> {
    <[u8; N]>::try_from(bytes.get(range)?).ok()
}
