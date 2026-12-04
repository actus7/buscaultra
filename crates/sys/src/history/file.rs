//! Arquivos de um dia: cabeçalho, registros e índice de deslocamentos.
//! Resolução bruta (5 s): `AAAA-MM-DD.hist` com registros em claro e `AAAA-MM-DD.idx` (um u64 por registro).
//! Resolução de 1 min: `.hist` com o corpo comprimido (miniz_oxide), sem índice.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use super::calendar::file_name;
use super::frame::FRAME_SECS;
use super::sample::{self, Sample};

const MAGIC: [u8; 4] = *b"BUHS";
const VERSION: u32 = 1;
const HEADER_LEN: usize = 12;
/// Resolução (segundos por registro) de um dia bruto.
pub const RAW: u32 = FRAME_SECS as u32;
/// Resolução de um dia compactado.
pub const MINUTE: u32 = 60;
/// Teto do corpo descomprimido de um dia compactado (proteção contra arquivo malformado).
const MAX_DECOMPRESSED: usize = 64 << 20;
/// Nível de compressão do miniz (6 é o padrão do zlib).
const COMPRESSION_LEVEL: u8 = 6;
/// Leitura, escrita e remoção compartilhadas (FILE_SHARE_READ | WRITE | DELETE): a interface lê o dia
/// enquanto a gravação segue, e a manutenção pode trocar o arquivo.
#[cfg(windows)]
const SHARE_ALL: u32 = 0x7;

/// Estado de um dia bruto lido do disco: deslocamento de cada registro válido e fim do trecho válido.
pub struct Scan {
    pub offsets: Vec<u64>,
    pub valid_end: u64,
    pub last_unix: i64,
}

/// Gravador do dia bruto aberto. Anexa registros e mantém o índice em sincronia.
pub struct DayWriter {
    data: File,
    index: File,
    next_offset: u64,
    last_unix: i64,
}

impl DayWriter {
    /// Abre o dia para anexar. Corta a cauda corrompida (fica no último registro válido) e refaz o índice.
    /// Um arquivo com cabeçalho inválido (ou compactado) é recriado vazio.
    pub fn open(dir: &Path, day: i64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = day_path(dir, day);
        let scan = scan_raw(&path)?;
        if scan.is_none() {
            set_aside(&path)?;
        }
        let mut data = shared().read(true).write(true).create(true).open(&path)?;
        let (offsets, end, last_unix) = match scan {
            Some(scan) => {
                preserve_tail(&path, &mut data, scan.valid_end)?;
                data.set_len(scan.valid_end)?;
                (scan.offsets, scan.valid_end, scan.last_unix)
            }
            None => {
                data.write_all(&header(RAW))?;
                (Vec::new(), HEADER_LEN as u64, i64::MIN)
            }
        };
        data.seek(SeekFrom::Start(end))?;
        let mut index = shared()
            .write(true)
            .create(true)
            .truncate(true)
            .open(index_path(&path))?;
        let bytes: Vec<u8> = offsets
            .iter()
            .flat_map(|offset| offset.to_le_bytes())
            .collect();
        index.write_all(&bytes)?;
        Ok(Self {
            data,
            index,
            next_offset: end,
            last_unix,
        })
    }

    /// Grava a amostra no fim. Amostra fora de ordem (relógio recuado) não entra: devolve `Ok(false)`.
    pub fn append(&mut self, sample: &Sample) -> io::Result<bool> {
        if sample.unix_secs <= self.last_unix {
            return Ok(false);
        }
        let mut record = Vec::new();
        sample::write_record(&mut record, sample);
        // Dados antes do índice: a entrada nunca aponta para bytes que ainda não existem.
        self.data.write_all(&record)?;
        self.index.write_all(&self.next_offset.to_le_bytes())?;
        self.next_offset += record.len() as u64;
        self.last_unix = sample.unix_secs;
        Ok(true)
    }
}

/// Arquivo que não é um dia bruto válido (outra versão, lixo, downgrade) vai para `.bak`, nunca é apagado.
fn set_aside(path: &Path) -> io::Result<()> {
    if path.exists() {
        fs::rename(path, path.with_extension("bak"))?;
    }
    Ok(())
}

/// Bytes depois do último registro válido vão para `.corrupt` antes do corte, para não perder os seguintes.
fn preserve_tail(path: &Path, data: &mut File, valid_end: u64) -> io::Result<()> {
    let len = data.metadata()?.len();
    if len <= valid_end {
        return Ok(());
    }
    data.seek(SeekFrom::Start(valid_end))?;
    let mut tail = Vec::new();
    data.read_to_end(&mut tail)?;
    fs::write(path.with_extension("corrupt"), &tail)?;
    eprintln!("buscaultra: histórico com cauda corrompida: {} bytes guardados em .corrupt", tail.len());
    Ok(())
}

/// Confere cada registro de um dia bruto. `None` = arquivo ausente ou que não é bruto.
pub fn scan_raw(path: &Path) -> io::Result<Option<Scan>> {
    let Some(file) = open_read(path)? else {
        return Ok(None);
    };
    let mut input = BufReader::new(file);
    if read_resolution(&mut input) != Some(RAW) {
        return Ok(None);
    }
    let mut scan = Scan {
        offsets: Vec::new(),
        valid_end: HEADER_LEN as u64,
        last_unix: i64::MIN,
    };
    while let Some((sample, size)) = sample::read_record(&mut input) {
        if sample.unix_secs <= scan.last_unix {
            break;
        }
        scan.offsets.push(scan.valid_end);
        scan.valid_end += size as u64;
        scan.last_unix = sample.unix_secs;
    }
    Ok(Some(scan))
}

/// Todos os registros de um dia bruto (para compactar). Vazio se ausente ou não for bruto.
pub fn read_raw_samples(path: &Path) -> io::Result<Vec<Sample>> {
    let Some(file) = open_read(path)? else {
        return Ok(Vec::new());
    };
    let mut input = BufReader::new(file);
    if read_resolution(&mut input) != Some(RAW) {
        return Ok(Vec::new());
    }
    let mut samples = Vec::new();
    while let Some((sample, _)) = sample::read_record(&mut input) {
        samples.push(sample);
    }
    Ok(samples)
}

/// Grava um dia compactado: cabeçalho e os minutos comprimidos (sem índice).
pub fn write_minutes(path: &Path, minutes: &[Sample]) -> io::Result<()> {
    let mut records = Vec::new();
    for minute in minutes {
        sample::write_record(&mut records, minute);
    }
    let mut file = File::create(path)?;
    file.write_all(&header(MINUTE))?;
    file.write_all(&miniz_oxide::deflate::compress_to_vec(
        &records,
        COMPRESSION_LEVEL,
    ))
}

/// Registros de um dia compactado, já descomprimidos. Lê o corpo depois do cabeçalho.
pub fn read_minute_records(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    input.read_to_end(&mut body)?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(&body, MAX_DECOMPRESSED)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{error:?}")))
}

/// Resolução do dia em `path` (5 ou 60). `None` = ausente ou cabeçalho inválido.
pub fn resolution(path: &Path) -> io::Result<Option<u32>> {
    let Some(mut file) = open_read(path)? else {
        return Ok(None);
    };
    Ok(read_resolution(&mut file))
}

pub fn day_path(dir: &Path, day: i64) -> PathBuf {
    dir.join(file_name(day))
}

pub fn index_path(day_file: &Path) -> PathBuf {
    day_file.with_extension("idx")
}

/// Resumo por minuto de um dia fechado (`AAAA-MM-DD.min`), lido no lugar do bruto.
pub fn summary_path(day_file: &Path) -> PathBuf {
    day_file.with_extension("min")
}

/// Abre para leitura. `None` se o arquivo não existe.
pub fn open_read(path: &Path) -> io::Result<Option<File>> {
    match shared().read(true).open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn header(resolution: u32) -> [u8; HEADER_LEN] {
    let mut bytes = [0; HEADER_LEN];
    bytes[..4].copy_from_slice(&MAGIC);
    bytes[4..8].copy_from_slice(&VERSION.to_le_bytes());
    bytes[8..].copy_from_slice(&resolution.to_le_bytes());
    bytes
}

/// Lê o cabeçalho e devolve a resolução (5 ou 60). `None` se for inválido. Deixa o cursor no corpo.
pub fn read_resolution(input: &mut impl Read) -> Option<u32> {
    let mut bytes = [0; HEADER_LEN];
    input.read_exact(&mut bytes).ok()?;
    let version = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if bytes[..4] != MAGIC || version != VERSION {
        return None;
    }
    Some(u32::from_le_bytes(bytes[8..].try_into().ok()?))
}

fn shared() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(SHARE_ALL);
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::testing::{TempDir, sample_at};

    fn raw_samples(dir: &Path, day: i64, unix: &[i64]) -> PathBuf {
        let mut writer = DayWriter::open(dir, day).expect("abre o dia");
        for &at in unix {
            assert!(writer.append(&sample_at(at, 1.0)).expect("grava"));
        }
        day_path(dir, day)
    }

    #[test]
    fn writes_records_and_one_index_entry_each() {
        let dir = TempDir::new();
        let path = raw_samples(dir.path(), 0, &[10, 15, 20]);
        let scan = scan_raw(&path).expect("lê").expect("é bruto");
        assert_eq!(scan.offsets.len(), 3);
        assert_eq!(scan.last_unix, 20);
        let index = fs::read(index_path(&path)).expect("índice");
        assert_eq!(index.len(), 3 * 8);
        assert_eq!(read_raw_samples(&path).expect("lê").len(), 3);
    }

    #[test]
    fn out_of_order_samples_are_skipped() {
        let dir = TempDir::new();
        let mut writer = DayWriter::open(dir.path(), 0).expect("abre");
        assert!(writer.append(&sample_at(30, 1.0)).expect("grava"));
        assert!(!writer.append(&sample_at(25, 1.0)).expect("ignora"));
    }

    #[test]
    fn reopening_cuts_a_torn_tail_and_keeps_the_intact_records() {
        let dir = TempDir::new();
        let path = raw_samples(dir.path(), 0, &[10, 15]);
        let intact = fs::metadata(&path).expect("tamanho").len();
        let mut file = OpenOptions::new().append(true).open(&path).expect("abre");
        file.write_all(&[6, 99, 0, 0]).expect("corrompe a cauda");
        drop(file);

        let writer = DayWriter::open(dir.path(), 0).expect("reabre");
        drop(writer);
        assert_eq!(fs::metadata(&path).expect("tamanho").len(), intact);
        assert_eq!(fs::read(path.with_extension("corrupt")).expect("cauda").len(), 4);
        assert_eq!(read_raw_samples(&path).expect("lê").len(), 2);
        assert_eq!(fs::read(index_path(&path)).expect("índice").len(), 2 * 8);
    }

    #[test]
    fn invalid_header_is_replaced_by_an_empty_day() {
        let dir = TempDir::new();
        fs::create_dir_all(dir.path()).expect("pasta");
        fs::write(day_path(dir.path(), 0), b"lixo").expect("grava lixo");
        let writer = DayWriter::open(dir.path(), 0);
        assert!(writer.is_ok());
        drop(writer);
        assert_eq!(resolution(&day_path(dir.path(), 0)).expect("lê"), Some(RAW));
        assert_eq!(fs::read(dir.path().join("1970-01-01.bak")).expect("guarda o original"), b"lixo");
    }

    /// Custo por gravação com 30 processos por amostra. Rodar: cargo test -p buscaultra-sys append_cost -- --ignored --nocapture
    #[test]
    #[ignore = "mede o disco real; rodar manualmente"]
    fn append_cost_per_sample_stays_under_budget() {
        let dir = TempDir::new();
        let mut writer = DayWriter::open(dir.path(), 0).expect("abre");
        let mut sample = sample_at(0, 1.0);
        sample.top = (0..30).map(|key| crate::history::testing::process(key, "processo-de-nome-longo.exe", 1.5)).collect();
        let start = std::time::Instant::now();
        for step in 1..=1000_i64 {
            sample.unix_secs = step * 5;
            writer.append(&sample).expect("grava");
        }
        let per_sample = start.elapsed() / 1000;
        let bytes = fs::metadata(day_path(dir.path(), 0)).expect("tamanho").len();
        println!("gravação: {per_sample:?} por amostra; {} bytes por amostra", bytes / 1000);
        assert!(per_sample.as_millis() < 3);
    }

    #[test]
    fn minute_file_round_trips_compressed() {
        let dir = TempDir::new();
        let path = dir.path().join("minutos.hist");
        fs::create_dir_all(dir.path()).expect("pasta");
        write_minutes(&path, &[sample_at(60, 5.0)]).expect("grava");
        assert_eq!(resolution(&path).expect("lê"), Some(MINUTE));
        let mut file = open_read(&path).expect("abre").expect("existe");
        read_resolution(&mut file);
        let bytes = read_minute_records(&mut file).expect("descomprime");
        let (back, _) = sample::read_record(&mut bytes.as_slice()).expect("registro");
        assert_eq!(back.unix_secs, 60);
    }
}
