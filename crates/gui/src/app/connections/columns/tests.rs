//! Testes das colunas da aba Conexões (filtro, ordenação, taxas e textos).

use std::sync::Arc;

use buscaultra_sys::process::ProcessKey;

use super::*;

fn conn(
    protocol: Protocol,
    pid: u32,
    local: &str,
    remote: Option<&str>,
    state: &str,
) -> Connection {
    Connection {
        protocol,
        pid,
        local: local.parse().unwrap(),
        remote: remote.map(|r| r.parse().unwrap()),
        state: state.to_owned(),
    }
}

fn owners() -> HashMap<u32, Owner> {
    HashMap::from([(
        10,
        Owner {
            key: ProcessKey { pid: 10, birth: 1 },
            name: Arc::from("navegador.exe"),
            image: None,
        },
    )])
}

#[test]
fn filter_matches_process_port_and_state_in_portuguese() {
    let conns = [
        conn(
            Protocol::Tcp4,
            10,
            "192.168.0.2:51000",
            Some("93.184.216.34:443"),
            "ESTABLISHED",
        ),
        conn(Protocol::Udp4, 99, "0.0.0.0:5353", None, ""),
    ];
    assert_eq!(visible(&conns, &owners(), ":443", &SortSpec::default(), None), vec![0]);
    assert_eq!(visible(&conns, &owners(), "navegador", &SortSpec::default(), None), vec![0]);
    assert_eq!(visible(&conns, &owners(), "estabelecida", &SortSpec::default(), None), vec![0]);
    assert_eq!(visible(&conns, &owners(), "", &SortSpec::default(), None), vec![0, 1]);
}

#[test]
fn unknown_owner_shows_a_dash_and_listening_has_no_remote() {
    let listener = conn(Protocol::Tcp4, 77, "127.0.0.1:8080", None, "LISTEN");
    assert_eq!(text(&listener, &owners(), "process"), DASH);
    assert_eq!(text(&listener, &owners(), "remote"), DASH);
    assert_eq!(text(&listener, &owners(), "state"), "Escutando");
}

#[test]
fn group_header_comes_before_its_connections() {
    let conns = [
        conn(Protocol::Udp4, 99, "0.0.0.0:5353", None, ""),
        conn(Protocol::Tcp4, 10, "127.0.0.1:1", None, "LISTEN"),
        conn(Protocol::Tcp4, 10, "127.0.0.1:2", None, "LISTEN"),
    ];
    let rows = visible(&conns, &owners(), "", &SortSpec::default(), None);
    assert_eq!(
        grouped(&conns, &owners(), &rows),
        vec![
            Entry::Group { name: "—".into(), count: 1 },
            Entry::Conn(0),
            Entry::Group { name: "navegador.exe".into(), count: 2 },
            Entry::Conn(1),
            Entry::Conn(2),
        ]
    );
}

#[test]
fn sorts_pid_numerically_with_the_secondary_column_breaking_ties() {
    let conns = [
        conn(Protocol::Udp4, 100, "0.0.0.0:1", None, ""),
        conn(Protocol::Udp4, 9, "0.0.0.0:2", None, ""),
        conn(Protocol::Udp4, 9, "0.0.0.0:10", None, ""),
        conn(Protocol::Udp4, 9, "0.0.0.0:9", None, ""),
    ];
    let mut sort = SortSpec::default();
    sort.cycle("pid");
    sort.cycle("local");
    assert_eq!(visible(&conns, &owners(), "", &sort, None), vec![1, 3, 2, 0]);
}

#[test]
fn text_sort_is_natural_and_ignores_case() {
    let conns = [
        conn(Protocol::Tcp4, 1, "10.0.0.10:1", None, ""),
        conn(Protocol::Tcp4, 1, "10.0.0.9:1", None, ""),
        conn(Protocol::Tcp4, 1, "10.0.0.9:1", None, ""),
    ];
    let mut sort = SortSpec::default();
    sort.cycle("local");
    assert_eq!(visible(&conns, &owners(), "", &sort, None), vec![1, 2, 0]);
}

#[test]
fn send_and_receive_columns_sort_each_direction_on_its_own() {
    let conns = [
        conn(Protocol::Tcp4, 10, "127.0.0.1:1", None, ""),
        conn(Protocol::Tcp4, 99, "127.0.0.1:2", None, ""),
    ];
    let rates: Rates = Arc::new(HashMap::from([
        (10, Rate { sent: 5, received: 100 }),
        (99, Rate { sent: 50, received: 1 }),
    ]));
    let mut sent = SortSpec::default();
    sent.cycle(SENT_KEY);
    assert_eq!(visible(&conns, &owners(), "", &sent, Some(&rates)), vec![0, 1]);
    let mut received = SortSpec::default();
    received.cycle(RECV_KEY);
    assert_eq!(visible(&conns, &owners(), "", &received, Some(&rates)), vec![1, 0]);
}

#[test]
fn rate_columns_appear_only_with_measurement_and_are_numeric() {
    assert!(columns(false, 2000.0).iter().all(|c| !is_rate(c.key)));
    let with = columns(true, 2000.0);
    assert!(with.iter().any(|c| c.key == SENT_KEY && c.title == "↑ Envio"));
    assert!(with.iter().any(|c| c.key == RECV_KEY && c.title == "↓ Recebimento"));
    assert!(is_numeric(SENT_KEY) && is_numeric(RECV_KEY));
}
