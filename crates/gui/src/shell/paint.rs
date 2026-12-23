//! Desenho GDI dos monitores, com as cores do tema do BuscaUltra. Os textos e traços vêm de `stats`.

use eframe::egui;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DT_LEFT, DT_RIGHT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, HDC, HFONT, LineTo, MoveToEx,
    PAINTSTRUCT, PS_SOLID, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

use super::stats::{self, Model, SERIES_LEN};
use super::win::{data, wide, zero_rect};
use crate::theme::Palette;

/// Largura lógica (96 DPI) do monitor de área de trabalho.
pub const DESK_WIDTH: f32 = 240.0;
/// Altura lógica: quatro linhas com margem.
pub const DESK_HEIGHT: f32 = 124.0;
/// Largura lógica do texto da barra de tarefas.
pub const BAR_WIDTH: f32 = 340.0;

const DESK_PAD: f32 = 10.0;
const DESK_ROW: f32 = 26.0;
const LABEL_W: f32 = 64.0;
const VALUE_W: f32 = 64.0;
const BAR_PAD: f32 = 10.0;
const FONT_PT: f32 = 9.0;

/// Cores em formato COLORREF (0x00BBGGRR).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Colors {
    pub bg: u32,
    pub text: u32,
    pub text2: u32,
    pub accent: u32,
}

impl Colors {
    pub fn from_palette(palette: &Palette) -> Self {
        Self {
            bg: colorref(palette.surface),
            text: colorref(palette.text),
            text2: colorref(palette.text2),
            accent: colorref(palette.accent),
        }
    }
}

fn colorref(c: egui::Color32) -> u32 {
    u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16)
}

/// O que uma janela de monitor desenha: os dados e as cores, guardados na própria janela.
#[derive(Default)]
pub struct Canvas {
    pub model: Model,
    pub colors: Colors,
}

/// Escala lógica → pixels da janela (96 DPI = 1.0).
pub fn scale_of(hwnd: HWND) -> f32 {
    // SAFETY: consulta só; devolve 0 para uma janela inválida, tratado abaixo.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 }
}

/// Pintura padrão: abre o contexto, desenha o `Canvas` guardado na janela e fecha.
///
/// # Safety
/// `hwnd` precisa ser a janela de uma `WM_PAINT` cujo ponteiro foi guardado com `win::set_data::<Canvas>`.
pub unsafe fn paint_window(hwnd: HWND, draw: fn(HDC, RECT, f32, &Canvas)) {
    // SAFETY: zerar PAINTSTRUCT é o estado inicial esperado pelo BeginPaint.
    let mut ps: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    // SAFETY: `ps` é válido e a janela vem da mensagem WM_PAINT.
    let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
    let mut client = zero_rect();
    // SAFETY: `client` é um RECT válido de escrita.
    unsafe { GetClientRect(hwnd, &mut client) };
    // SAFETY: o ponteiro foi guardado por `win::set_data` e a janela não é mutada durante a pintura.
    if let Some(canvas) = unsafe { data::<Canvas>(hwnd) } {
        draw(hdc, client, scale_of(hwnd), canvas);
    }
    // SAFETY: fecha o BeginPaint acima com o mesmo `ps`.
    unsafe { EndPaint(hwnd, &ps) };
}

/// Fonte do sistema com tamanho lógico em pontos, escalada para o DPI da janela. Quem chama apaga.
pub fn font(scale: f32) -> HFONT {
    let face = wide("Segoe UI");
    let height = -((FONT_PT * 96.0 / 72.0) * scale).round() as i32;
    // SAFETY: `face` é UTF-16 terminado em zero e vive durante a chamada.
    unsafe { CreateFontW(height, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr()) }
}

fn fill(hdc: HDC, rect: &RECT, color: u32) {
    // SAFETY: o pincel criado é apagado logo após o uso.
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, rect, brush);
        DeleteObject(brush);
    }
}

fn text(hdc: HDC, mut rect: RECT, value: &str, color: u32, align: u32) {
    let chars: Vec<u16> = value.encode_utf16().collect();
    // SAFETY: `chars` vive durante a chamada e o comprimento é o dele.
    unsafe {
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            chars.as_ptr(),
            chars.len() as i32,
            &mut rect,
            align | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

/// Traço das últimas `SERIES_LEN` leituras, com a mais recente à direita. `NaN` quebra o traço.
fn sparkline(hdc: HDC, area: RECT, values: &[f32], max: f32, color: u32, scale: f32) {
    let pen_width = (scale.round() as i32).max(1);
    let step = (area.right - area.left) as f32 / (SERIES_LEN - 1) as f32;
    let height = (area.bottom - area.top) as f32;
    let newest = values.len().saturating_sub(1);
    // SAFETY: a caneta é removida da DC antes de ser apagada.
    unsafe {
        let pen = CreatePen(PS_SOLID, pen_width, color);
        let old = SelectObject(hdc, pen);
        let mut connected = false;
        for (i, value) in values.iter().enumerate() {
            if !value.is_finite() {
                connected = false;
                continue;
            }
            let x = area.right - ((newest - i) as f32 * step) as i32;
            let y = area.bottom - (value.clamp(0.0, max) / max * height) as i32;
            if connected {
                LineTo(hdc, x, y);
            } else {
                MoveToEx(hdc, x, y, std::ptr::null_mut());
            }
            connected = true;
        }
        SelectObject(hdc, old);
        DeleteObject(pen);
    }
}

/// Maior valor finito da série, com mínimo 1 para não dividir por zero.
fn auto_max(values: &[f32]) -> f32 {
    values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(1.0, f32::max)
}

/// Uma linha do monitor de área de trabalho.
struct Row {
    label: &'static str,
    value: String,
    values: Vec<f32>,
    /// `None` = escala automática pela própria série (rede, em bytes).
    max: Option<f32>,
}

fn desk_rows(model: &Model) -> [Row; 4] {
    let reading = model.reading;
    [
        Row {
            label: "CPU",
            value: stats::percent_text(reading.map(|r| r.cpu)),
            values: model.cpu.values().collect(),
            max: Some(100.0),
        },
        Row {
            label: "Memória",
            value: stats::percent_text(reading.map(|r| r.memory)),
            values: model.memory.values().collect(),
            max: Some(100.0),
        },
        Row {
            label: "GPU",
            value: stats::percent_text(reading.and_then(|r| r.gpu)),
            values: model.gpu.values().collect(),
            max: Some(100.0),
        },
        Row {
            label: "Rede",
            value: stats::rate_text(reading.and_then(|r| r.net)),
            values: model.net.values().collect(),
            max: None,
        },
    ]
}

/// Monitor de área de trabalho: uma linha por métrica, com valor atual e traço.
pub fn draw_desk(hdc: HDC, client: RECT, scale: f32, canvas: &Canvas) {
    let s = |logical: f32| (logical * scale).round() as i32;
    let colors = canvas.colors;
    fill(hdc, &client, colors.bg);
    // SAFETY: a fonte criada é restaurada e apagada no fim.
    unsafe {
        let old_font = SelectObject(hdc, font(scale));
        SetBkMode(hdc, TRANSPARENT as i32);
        for (i, row) in desk_rows(&canvas.model).iter().enumerate() {
            let top = client.top + s(DESK_PAD) + s(DESK_ROW) * i as i32;
            let bottom = top + s(DESK_ROW);
            let left = client.left + s(DESK_PAD);
            let label = RECT {
                left,
                top,
                right: left + s(LABEL_W),
                bottom,
            };
            let value = RECT {
                left: left + s(LABEL_W),
                top,
                right: left + s(LABEL_W + VALUE_W),
                bottom,
            };
            text(hdc, label, row.label, colors.text2, DT_LEFT);
            text(hdc, value, &row.value, colors.text, DT_RIGHT);
            let area = RECT {
                left: left + s(LABEL_W + VALUE_W + 8.0),
                top: top + s(4.0),
                right: client.right - s(DESK_PAD),
                bottom: bottom - s(4.0),
            };
            let max = row.max.unwrap_or_else(|| auto_max(&row.values));
            sparkline(hdc, area, &row.values, max, colors.accent, scale);
        }
        let old = SelectObject(hdc, old_font);
        DeleteObject(old);
    }
}

/// Barra de tarefas: uma linha compacta, centralizada na altura da barra.
pub fn draw_bar(hdc: HDC, client: RECT, scale: f32, canvas: &Canvas) {
    let colors = canvas.colors;
    fill(hdc, &client, colors.bg);
    let line = match canvas.model.reading {
        Some(reading) => stats::compact_line(&reading),
        None => "Coletando dados…".into(),
    };
    let pad = (BAR_PAD * scale).round() as i32;
    let rect = RECT {
        left: client.left + pad,
        top: client.top,
        right: client.right - pad,
        bottom: client.bottom,
    };
    // SAFETY: a fonte criada é restaurada e apagada no fim.
    unsafe {
        let old_font = SelectObject(hdc, font(scale));
        SetBkMode(hdc, TRANSPARENT as i32);
        text(hdc, rect, &line, colors.text, DT_LEFT);
        let old = SelectObject(hdc, old_font);
        DeleteObject(old);
    }
}
