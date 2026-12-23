//! Ventoinhas dos Nuvoton NCT67xx pelo módulo LpcIO. Só seletores de banco e a trava de
//! acesso de E/S são escritos e restaurados; PWM e curvas de ventoinha não são tocados.
//!
//! Exceção documentada à regra de IOCTL só de leitura: ler o chip exige escrever o
//! endereço do registrador (seletor de índice) e entrar no modo de configuração do Super I/O.
//! Toda escrita é restaurada, e nenhuma escrita acontece sem o modo de configuração aberto.
//!
//! Alguns chips ITE são deixados pelo firmware já em modo de configuração, e entrar ou sair
//! desse modo neles trava a placa (documentado no driver `it87` do Linux). Por isso o ID é lido
//! antes de qualquer chave (`may_enter`), e uma marca em disco (`guard`) impede repetir a
//! sondagem numa máquina que não sobreviveu a ela.

use std::ptr;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

use super::{fans, guard};
use crate::driver::{Device, Module};

/// Portas de configuração Super I/O testadas, com o slot do módulo para cada uma.
const CONFIG_PORTS: [(u64, u16); 2] = [(0, 0x2e), (1, 0x4e)];
/// Endereços dos contadores de ventoinha (pares alto/baixo).
const FAN_REGISTERS: [u16; 7] = [0x4b0, 0x4b2, 0x4b4, 0x4b6, 0x4b8, 0x4ba, 0x4cc];
const REG_LDN: u8 = 0x07;
const REG_OPTIONS: u8 = 0x28;
const REG_CHIP_ID: u64 = 0x20;
const REG_HWM_BASE: u64 = 0x60;
const LDN_HARDWARE_MONITOR: u8 = 0x0b;
/// Bit de trava de E/S em REG_OPTIONS, limpo durante a leitura.
const OPTIONS_IO_LOCK: u8 = 0x10;
const ENTER_KEY: u8 = 0x87;
const EXIT_KEY: u8 = 0xaa;
/// Registrador de banco do monitor (base + 5 seleciona, base + 6 lê/escreve).
const BANK_SELECT: u8 = 0x4e;
/// Identificação do fabricante Nuvoton no monitor.
const VENDOR_ID: u16 = 0x5ca3;
const ISA_MUTEX: &str = r"Global\Access_ISABUS.HTP.Method";
const MUTEX_WAIT_MS: u32 = 20;

/// Número de ventoinhas de cada chip suportado.
fn chip_fans(id: u16) -> Option<usize> {
    Some(match id {
        0xc560..=0xc56f => 5,
        0xc803 | 0xc911 | 0xc913 | 0xd121 | 0xd352 | 0xd423 => 6,
        0xd42a | 0xd451 | 0xd42b | 0xd802 => 7,
        _ => return None,
    })
}

/// Pode enviar a chave de configuração, dado o ID lido antes dela? Barramento vazio (nada
/// respondeu) e Nuvoton conhecido, sim. Outro chip que já responde está em modo de
/// configuração: não é tocado. Sem leitura, também não.
fn may_enter(id: Option<u16>) -> bool {
    id.is_some_and(|id| matches!(id >> 8, 0x00 | 0xff) || id & 0xff == 0xff || chip_fans(id).is_some())
}

/// Base de E/S do monitor: duas leituras iguais, alinhada a 8, faixa comum e fora do PCI (0xCF8).
fn valid_base(base: u16, confirm: u16) -> bool {
    base == confirm
        && (0x100..=0xfff0).contains(&base)
        && base.is_multiple_of(8)
        && !(0xcf8..=0xcff).contains(&base)
}

fn pio_out(device: &Device, port: u16, value: u8) -> Option<()> {
    device
        .call("ioctl_pio_outb", &[u64::from(port), u64::from(value)], &mut [])
        .ok()
}

fn pio_in(device: &Device, port: u16) -> Option<u8> {
    device
        .read("ioctl_pio_inb", &[u64::from(port)])
        .and_then(|v| u8::try_from(v).ok())
}

fn sio_in(device: &Device, register: u8) -> Option<u8> {
    device
        .read("ioctl_superio_inb", &[u64::from(register)])
        .and_then(|v| u8::try_from(v).ok())
}

fn sio_out(device: &Device, register: u8, value: u8) -> Option<()> {
    device
        .call(
            "ioctl_superio_outb",
            &[u64::from(register), u64::from(value)],
            &mut [],
        )
        .ok()
}

/// Exclusão com outros monitores que usam o mesmo barramento ISA.
struct IsaGuard(HANDLE);

impl IsaGuard {
    fn acquire() -> Option<Self> {
        let name: Vec<u16> = ISA_MUTEX.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: nome UTF-16 terminado em nulo, vivo durante a chamada; sem atributos.
        let handle = unsafe { CreateMutexW(ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: `handle` é um mutex válido criado acima.
        let state = unsafe { WaitForSingleObject(handle, MUTEX_WAIT_MS) };
        if state == WAIT_OBJECT_0 || state == WAIT_ABANDONED {
            return Some(Self(handle));
        }
        // SAFETY: handle válido que esta thread não adquiriu; pode ser fechado.
        unsafe { CloseHandle(handle) };
        None
    }
}

impl Drop for IsaGuard {
    fn drop(&mut self) {
        // SAFETY: esta thread detém o mutex desde `acquire`.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Modo de configuração Super I/O. Ao sair de escopo, restaura LDN (se foi lido) e a opção alterada.
struct Session<'a> {
    device: &'a Device,
    port: u16,
    ldn: Option<u8>,
    options: Option<u8>,
    done: bool,
}

impl<'a> Session<'a> {
    fn enter(device: &'a Device, port: u16) -> Option<Self> {
        let mut session = Self {
            device,
            port,
            ldn: None,
            options: None,
            done: false,
        };
        if session.key().is_none() {
            // Sem modo de configuração não há o que restaurar nem o que escrever.
            session.done = true;
            return None;
        }
        match sio_in(device, REG_LDN) {
            Some(ldn) => {
                session.ldn = Some(ldn);
                Some(session)
            }
            None => {
                // LDN desconhecido: não há o que restaurar, só sair do modo de configuração.
                session.done = true;
                session.exit();
                None
            }
        }
    }

    fn key(&self) -> Option<()> {
        pio_out(self.device, self.port, ENTER_KEY)?;
        pio_out(self.device, self.port, ENTER_KEY)
    }

    fn exit(&self) -> Option<()> {
        pio_out(self.device, self.port, EXIT_KEY)
    }

    /// Seleciona o monitor e libera a E/S, guardando a opção original para restaurar.
    fn unlock(&mut self) -> Option<()> {
        sio_out(self.device, REG_LDN, LDN_HARDWARE_MONITOR)?;
        let options = sio_in(self.device, REG_OPTIONS)?;
        self.options = Some(options);
        if options & OPTIONS_IO_LOCK != 0 {
            sio_out(self.device, REG_OPTIONS, options & !OPTIONS_IO_LOCK)?;
        }
        Some(())
    }

    /// Volta ao modo de configuração, restaura opção e LDN, e sai. `true` se tudo voltou.
    /// Se o modo de configuração não reabre, não escreve nada: sem ele, a escrita iria
    /// para um registrador qualquer.
    fn finish(&mut self) -> bool {
        if self.done {
            return true;
        }
        self.done = true;
        if self.key().is_none() {
            return false;
        }
        let mut ok = true;
        if let Some(options) = self.options {
            ok &= sio_out(self.device, REG_LDN, LDN_HARDWARE_MONITOR).is_some();
            ok &= sio_out(self.device, REG_OPTIONS, options).is_some();
        }
        if let Some(ldn) = self.ldn {
            ok &= sio_out(self.device, REG_LDN, ldn).is_some();
        }
        ok && self.exit().is_some()
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Chip do monitor já localizado: porta de configuração, base de E/S e número de ventoinhas.
pub struct Chip {
    device: Device,
    port: u16,
    base: u16,
    fans: usize,
}

/// Resultado da procura pelo chip.
pub enum Probe {
    Found(Chip),
    /// Barramento ou driver ocupado: nada foi sondado, vale tentar depois.
    Busy,
    /// Sondado sem chip suportado (ou sondagem vetada): não repetir neste processo.
    Absent,
}

impl Chip {
    /// Procura o chip nas portas padrão, com a marca em disco armada durante a sondagem.
    pub fn open() -> Probe {
        let Some(_isa) = IsaGuard::acquire() else {
            return Probe::Busy;
        };
        let Ok(device) = Device::open(Module::LpcIo) else {
            return Probe::Busy;
        };
        let Some(_armed) = guard::arm() else {
            return Probe::Absent;
        };
        Self::probe(device).map_or(Probe::Absent, Probe::Found)
    }

    fn probe(device: Device) -> Option<Self> {
        for (slot, port) in CONFIG_PORTS {
            if device.call("ioctl_select_slot", &[slot], &mut []).is_err() {
                continue;
            }
            if let Some((base, fans)) = locate(&device, port) {
                return Some(Self {
                    device,
                    port,
                    base,
                    fans,
                });
            }
        }
        None
    }

    /// RPM das ventoinhas que giram. `None` se a leitura ou a restauração do chip falhar.
    pub fn running_fans(&self) -> Option<Vec<u32>> {
        let _isa = IsaGuard::acquire()?;
        let mut session = Session::enter(&self.device, self.port)?;
        session.unlock()?;
        session.exit()?;
        let fans = self.read_fans();
        let restored = session.finish();
        fans.filter(|_| restored)
    }

    fn read_fans(&self) -> Option<Vec<u32>> {
        pio_out(&self.device, self.base + 5, BANK_SELECT)?;
        let bank = pio_in(&self.device, self.base + 6)?;
        let pairs = self.counter_pairs();
        // Restaura o banco que outro programa tinha selecionado.
        pio_out(&self.device, self.base + 5, BANK_SELECT)?;
        pio_out(&self.device, self.base + 6, bank)?;
        Some(fans::running_fans(&pairs?))
    }

    fn counter_pairs(&self) -> Option<Vec<(u8, u8)>> {
        if u16::from_be_bytes([self.byte(0x804f)?, self.byte(0x004f)?]) != VENDOR_ID {
            return None;
        }
        FAN_REGISTERS[..self.fans]
            .iter()
            .map(|&register| Some((self.byte(register)?, self.byte(register + 1)?)))
            .collect()
    }

    /// Lê um registrador de 16 bits do monitor (endereço por banco e índice).
    fn byte(&self, register: u16) -> Option<u8> {
        pio_out(&self.device, self.base + 5, BANK_SELECT)?;
        pio_out(&self.device, self.base + 6, (register >> 8) as u8)?;
        pio_out(&self.device, self.base + 5, register as u8)?;
        pio_in(&self.device, self.base + 6)
    }
}

/// Lê o ID do chip e a base do monitor. Devolve (base, número de ventoinhas).
fn locate(device: &Device, port: u16) -> Option<(u16, usize)> {
    let id = device
        .read("ioctl_superio_inw", &[REG_CHIP_ID])
        .and_then(|v| u16::try_from(v).ok());
    if !may_enter(id) {
        return None;
    }
    let mut session = Session::enter(device, port)?;
    let found = (|| {
        let id = u16::try_from(device.read("ioctl_superio_inw", &[REG_CHIP_ID])?).ok()?;
        let fans = chip_fans(id)?;
        device.call("ioctl_find_bars", &[], &mut []).ok()?;
        sio_out(device, REG_LDN, LDN_HARDWARE_MONITOR)?;
        let base = u16::try_from(device.read("ioctl_superio_inw", &[REG_HWM_BASE])?).ok()?;
        let confirm = u16::try_from(device.read("ioctl_superio_inw", &[REG_HWM_BASE])?).ok()?;
        valid_base(base, confirm).then_some((base, fans))
    })();
    let restored = session.finish();
    found.filter(|_| restored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_nuvoton_ids_map_to_their_fan_counts() {
        assert_eq!(chip_fans(0xc560), Some(5));
        assert_eq!(chip_fans(0xd802), Some(7));
        assert_eq!(chip_fans(0x1234), None);
    }

    #[test]
    fn a_chip_already_answering_is_left_alone_unless_it_is_a_known_nuvoton() {
        // IT8790E, IT8792E e IT87952E: travam a placa ao entrar ou sair da configuração.
        for ite in [0x8790, 0x8733, 0x8695, 0x8792] {
            assert!(!may_enter(Some(ite)), "{ite:#x}");
        }
        assert!(!may_enter(None), "sem leitura não escreve");
        assert!(may_enter(Some(0xffff)), "barramento vazio");
        assert!(may_enter(Some(0x0000)));
        assert!(may_enter(Some(0xd423)), "Nuvoton conhecido");
    }

    #[test]
    fn base_needs_matching_reads_alignment_and_avoids_pci_ports() {
        assert!(valid_base(0x0a20, 0x0a20));
        assert!(!valid_base(0x0a20, 0x0a28));
        assert!(!valid_base(0x0a21, 0x0a21));
        assert!(!valid_base(0x0cf8, 0x0cf8));
        assert!(!valid_base(0x0080, 0x0080));
    }

    #[test]
    fn fan_register_table_covers_the_largest_chip() {
        assert_eq!(FAN_REGISTERS.len(), 7);
        assert_eq!(FAN_REGISTERS[6], 0x4cc);
    }
}
