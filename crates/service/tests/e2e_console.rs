//! Teste ponta a ponta do serviço em modo console, com pipe e pasta temporários.
//! Não instala nem registra nada: sobe o binário `console` em primeiro plano.
//! Rodar: `cargo test -p buscaultra-service --features test-pipe --test e2e_console`.
#![cfg(all(windows, feature = "test-pipe"))]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use buscaultra_core::privileged::{ActionErrorKind, PriorityLevel, ProcessRef};
use buscaultra_core::protocol::{Client, Request, Response, PROTOCOL_VERSION};
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
use windows_sys::Win32::System::Threading::{
    GetPriorityClass, GetProcessTimes, OpenProcess, BELOW_NORMAL_PRIORITY_CLASS,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Mata o serviço e o filho e apaga a pasta temporária, mesmo se o teste falhar.
struct Cleanup {
    service: Child,
    child: Child,
    dir: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.service.kill();
        let _ = self.child.wait();
        let _ = self.service.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// SID do usuário que roda o teste (`whoami /user /fo csv /nh`).
fn current_sid() -> String {
    let out = Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .output()
        .expect("whoami");
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .rsplit(',')
        .next()
        .expect("campo SID")
        .trim_matches('"')
        .to_string()
}

/// Pid de um processo pelo nome de imagem (`tasklist`).
fn pid_of(image: &str) -> u32 {
    let out = Command::new("tasklist")
        .args(["/fi", &format!("imagename eq {image}"), "/fo", "csv", "/nh"])
        .output()
        .expect("tasklist");
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let field = text.trim().split(',').nth(1).expect("campo PID");
    field.trim_matches('"').parse().expect("pid numérico")
}

/// Horário de criação do processo, no mesmo formato que o serviço usa (FILETIME).
fn birth_of(pid: u32) -> u64 {
    // SAFETY: handle aberto e fechado aqui; ponteiros apontam para FILETIME locais.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        assert!(!handle.is_null(), "OpenProcess({pid}) falhou");
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let ok = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user);
        CloseHandle(handle);
        assert!(ok != 0, "GetProcessTimes falhou");
        (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)
    }
}

/// Classe de prioridade atual do processo (valor bruto do Windows).
fn priority_class_of(pid: u32) -> u32 {
    // SAFETY: handle aberto e fechado aqui.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        assert!(!handle.is_null());
        let class = GetPriorityClass(handle);
        CloseHandle(handle);
        class
    }
}

fn connect_with_retry() -> Client {
    let start = Instant::now();
    loop {
        match Client::connect(Duration::from_millis(500)) {
            Ok(client) => return client,
            Err(e) if start.elapsed() < CONNECT_TIMEOUT => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => panic!("não conectou ao pipe de teste: {e}"),
        }
    }
}

fn start_service(exe: &Path, dir: &Path, pipe: &str) -> Child {
    Command::new(exe)
        .arg("console")
        .env("BUSCAULTRA_DATA", dir)
        .env("BUSCAULTRA_TEST_PIPE", pipe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("subir o serviço em modo console")
}

fn action_kind(resp: Response) -> Option<ActionErrorKind> {
    match resp {
        Response::Failed { error } => Some(error.kind),
        _ => None,
    }
}

#[test]
fn console_service_allows_owner_and_refuses_protected_targets() {
    let id = std::process::id();
    let dir = std::env::temp_dir().join(format!("buscaultra-e2e-{id}"));
    std::fs::create_dir_all(&dir).expect("pasta temporária");
    std::fs::write(dir.join("owner.sid"), current_sid()).expect("owner.sid de teste");
    let pipe = format!(r"\\.\pipe\buscaultra-e2e-{id}");
    std::env::set_var("BUSCAULTRA_TEST_PIPE", &pipe);

    let exe = PathBuf::from(env!("CARGO_BIN_EXE_buscaultra-service"));
    let service = start_service(&exe, &dir, &pipe);
    let child = Command::new("ping")
        .args(["-n", "120", "127.0.0.1"])
        .stdout(Stdio::null())
        .spawn()
        .expect("processo filho de teste");
    let _guard = Cleanup { service, child, dir };
    let child_pid = _guard.child.id();

    let mut client = connect_with_retry();
    let hello = client
        .call(&Request::Hello { proto: PROTOCOL_VERSION })
        .expect("hello");
    assert!(matches!(hello, Response::Hello { proto, .. } if proto == PROTOCOL_VERSION));

    let child_ref = ProcessRef { pid: child_pid, birth: birth_of(child_pid) };
    let level = PriorityLevel::BelowNormal;

    // Permitido: dono registrado altera a prioridade do filho de teste.
    let allowed = client
        .call(&Request::Priority { target: child_ref, level })
        .expect("priority permitido");
    assert!(matches!(allowed, Response::Ok), "esperava Ok, veio {allowed:?}");
    assert_eq!(priority_class_of(child_pid), BELOW_NORMAL_PRIORITY_CLASS);

    // Recusado: PID reutilizado (horário de criação diferente) não age sobre o alvo.
    let stale = ProcessRef { pid: child_pid, birth: child_ref.birth + 1 };
    let stale_resp = client
        .call(&Request::Priority { target: stale, level })
        .expect("priority com horário errado");
    assert_eq!(action_kind(stale_resp), Some(ActionErrorKind::Changed));

    // Recusado: processo crítico do sistema (csrss). Sem elevação o horário de criação
    // não é legível, então o alvo vai com horário zero e a recusa pode vir antes ou
    // depois da checagem de horário: qualquer erro, nunca Ok.
    let csrss = pid_of("csrss.exe");
    let critical = client
        .call(&Request::Priority {
            target: ProcessRef { pid: csrss, birth: 0 },
            level,
        })
        .expect("priority em csrss");
    let kind = action_kind(critical);
    eprintln!("csrss sem elevação: {kind:?}");
    assert!(kind.is_some(), "csrss não pode receber Ok");

    // Recusado: o próprio serviço.
    let own = client.server_pid().expect("pid do servidor");
    let own_resp = client
        .call(&Request::Priority {
            target: ProcessRef { pid: own, birth: birth_of(own) },
            level,
        })
        .expect("priority no próprio serviço");
    assert_eq!(action_kind(own_resp), Some(ActionErrorKind::Refused));
}
