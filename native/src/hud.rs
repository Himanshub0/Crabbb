#![allow(non_snake_case)]

use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::Instant;

use crate::win32::{
    wide, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdipCreateBitmapFromScan0,
    GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateSolidFill, GdipCreateStringFormat,
    GdipDeleteBrush, GdipDeleteFont, GdipDeleteFontFamily, GdipDeleteGraphics,
    GdipDeleteStringFormat, GdipDisposeImage, GdipDrawString, GdipGetImageGraphicsContext,
    GdipGraphicsClear, GdipSetSmoothingMode, GdipSetStringFormatAlign, GdipSetStringFormatFlags,
    GdipSetStringFormatLineAlign, GdipSetStringFormatTrimming, GdipSetTextRenderingHint, GetDC,
    RectF, ReleaseDC, SelectObject, UpdateLayeredWindow, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HWND, PIXEL_FORMAT_32BPP_PARGB,
    POINT, SIZE, ULW_ALPHA,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HudPhase {
    Idle,
    Listening,
    Transcribing,
    Done,
    Error,
}

pub struct HudState {
    pub phase: HudPhase,
    pub text: String,
    pub badge: String,
    pub mode_tag: &'static str,
    pub started_at: Instant,
    pub phase_started_at: Instant,
    pub last_type_at: Instant,
    pub revealed_chars: usize,
    pub led_levels: [f32; 7],
    pub scan_phase: f32,
}

impl HudState {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            phase: HudPhase::Idle,
            text: String::new(),
            badge: String::new(),
            mode_tag: "CLEAN",
            started_at: now,
            phase_started_at: now,
            last_type_at: now,
            revealed_chars: 0,
            led_levels: [0.10; 7],
            scan_phase: 0.0,
        }
    }

    pub fn set_phase(&mut self, phase: HudPhase, text: impl Into<String>, badge: impl Into<String>) {
        let now = Instant::now();
        let next_text = text.into();
        let same_prefix = common_char_prefix(&self.text, &next_text);
        self.phase = phase;
        self.text = next_text;
        self.badge = badge.into();
        self.phase_started_at = now;
        self.last_type_at = now;
        self.revealed_chars = if phase == HudPhase::Idle {
            0
        } else if phase == HudPhase::Done && same_prefix > 0 {
            same_prefix.min(self.revealed_chars)
        } else {
            0
        };
        if phase == HudPhase::Listening {
            self.started_at = now;
            self.led_levels = [0.10; 7];
        }
        if phase == HudPhase::Transcribing {
            self.scan_phase = 0.0;
        }
    }

    pub fn set_live_text(&mut self, next_text: &str) {
        if self.text == next_text {
            return;
        }
        let prefix = common_char_prefix(&self.text, next_text);
        self.text = next_text.to_string();
        self.revealed_chars = self.revealed_chars.min(prefix);
        self.last_type_at = Instant::now();
    }

    pub fn step(&mut self, live_rms: f32, has_live_mic: bool) {
        let t = self.phase_started_at.elapsed().as_secs_f32();
        let total_chars = self.text.chars().count();
        if self.revealed_chars < total_chars {
            let elapsed_ms = self.last_type_at.elapsed().as_millis();
            if elapsed_ms >= 14 {
                let remaining = total_chars - self.revealed_chars;
                let step_chars = if remaining > 16 {
                    3
                } else if remaining > 6 {
                    2
                } else {
                    1
                };
                self.revealed_chars = (self.revealed_chars + step_chars).min(total_chars);
                self.last_type_at = Instant::now();
            }
        }
        match self.phase {
            HudPhase::Listening => {
                let elapsed = self.started_at.elapsed().as_secs();
                self.badge = format!("{} · REC {:02}:{:02}", self.mode_tag, elapsed / 60, elapsed % 60);

                // Use real mic RMS when mic is available; otherwise show subtle tactile idle wave
                let energy = if has_live_mic {
                    live_rms.max(0.06)
                } else {
                    0.22 + 0.25 * (t * 4.2).sin().abs()
                };

                for i in 0..7 {
                    let wave = 0.65 + 0.35 * (t * 10.0 + i as f32 * 0.9).sin();
                    let target = (energy * wave * 1.35).clamp(0.10, 1.0);
                    self.led_levels[i] += (target - self.led_levels[i]) * 0.28;
                }
            }
            HudPhase::Transcribing => {
                self.scan_phase += 0.16;
            }
            _ => {}
        }
    }

    pub fn display_text(&self) -> String {
        let mut out: String = self.text.chars().take(self.revealed_chars).collect();
        let total_chars = self.text.chars().count();
        let show_caret = matches!(self.phase, HudPhase::Listening | HudPhase::Transcribing)
            || self.revealed_chars < total_chars;
        if show_caret {
            let blink_on = (self.phase_started_at.elapsed().as_millis() / 360) % 2 == 0;
            if blink_on || self.revealed_chars < total_chars {
                out.push('_');
            } else {
                out.push(' ');
            }
        }
        out
    }

    pub fn target_logical_width(&self) -> f32 {
        let chars = (self.revealed_chars.max(self.text.chars().count().min(12)) + 1) as f32;
        (60.0 + chars * 11.2).clamp(260.0, 760.0)
    }

    #[allow(dead_code)]
    pub fn border_bgr(&self) -> u32 {
        match self.phase {
            HudPhase::Listening => 0x00_33_33_3C,    // crisp subtle dark border
            HudPhase::Transcribing => 0x00_0B_9E_F5, // #F59E0B in BBGGRR
            HudPhase::Done => 0x00_81_B9_10,         // #10B981 in BBGGRR
            HudPhase::Error => 0x00_44_44_EF,        // #EF4444 in BBGGRR
            HudPhase::Idle => 0x00_2A_2A_30,
        }
    }
}

pub struct HudRenderer {
    ui_font: *mut c_void,
    ui_family: *mut c_void,
    fmt_left: *mut c_void,
}

impl HudRenderer {
    pub fn new(dpi_scale: f32) -> Self {
        unsafe {
            let ui_family = create_font_family(&["Courier New", "Consolas", "Cascadia Mono"]);

            let mut ui_font: *mut c_void = null_mut();
            GdipCreateFont(ui_family, 18.0 * dpi_scale, 1, 2, &mut ui_font);

            let mut fmt_left: *mut c_void = null_mut();
            GdipCreateStringFormat(0, 0, &mut fmt_left);
            GdipSetStringFormatAlign(fmt_left, 1); // Center
            GdipSetStringFormatLineAlign(fmt_left, 1);
            GdipSetStringFormatTrimming(fmt_left, 3);
            GdipSetStringFormatFlags(fmt_left, 0x0000_1000); // NoWrap

            Self {
                ui_font,
                ui_family,
                fmt_left,
            }
        }
    }

    pub fn paint(&self, hwnd: HWND, width: i32, height: i32, dpi_scale: f32, state: &HudState) {
        if width <= 0 || height <= 0 {
            return;
        }

        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [0],
            };

            let screen_dc = GetDC(0);
            if screen_dc == 0 {
                return;
            }
            let mut bits: *mut c_void = null_mut();
            let mem_dc = CreateCompatibleDC(screen_dc);
            let hbm = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if mem_dc == 0 || hbm == 0 || bits.is_null() {
                if hbm != 0 {
                    DeleteObject(hbm);
                }
                if mem_dc != 0 {
                    DeleteDC(mem_dc);
                }
                ReleaseDC(0, screen_dc);
                return;
            }

            let old_bm = SelectObject(mem_dc, hbm);

            let mut bitmap: *mut c_void = null_mut();
            let stride = width * 4;
            if GdipCreateBitmapFromScan0(
                width,
                height,
                stride,
                PIXEL_FORMAT_32BPP_PARGB,
                bits as *mut u8,
                &mut bitmap,
            ) == 0
            {
                let mut g: *mut c_void = null_mut();
                if GdipGetImageGraphicsContext(bitmap, &mut g) == 0 {
                    GdipSetSmoothingMode(g, 4); // AntiAlias
                    GdipSetTextRenderingHint(g, 4); // AntiAlias
                    GdipGraphicsClear(g, 0x00_00_00_00);

                    self.draw_hud_contents(g, width as f32, height as f32, dpi_scale, state);
                    GdipDeleteGraphics(g);
                }
                GdipDisposeImage(bitmap);
            }

            let sz = SIZE {
                cx: width,
                cy: height,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA,
            };
            UpdateLayeredWindow(
                hwnd,
                screen_dc,
                null_mut(),
                &sz,
                mem_dc,
                &pt_src,
                0,
                &blend,
                ULW_ALPHA,
            );

            SelectObject(mem_dc, old_bm);
            DeleteObject(hbm);
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
        }
    }

    unsafe fn draw_hud_contents(
        &self,
        g: *mut c_void,
        w: f32,
        h: f32,
        s: f32,
        state: &HudState,
    ) {
        let visible = state.display_text();
        if visible.is_empty() {
            return;
        }
        let pad = 12.0 * s;
        let text_w = (w - pad * 2.0).max(40.0);

        // Soft dark shadow for crisp legibility over any blurred background
        draw_text(
            g,
            &visible,
            self.ui_font,
            self.fmt_left,
            0x70_00_00_00,
            RectF {
                X: pad + 1.5 * s,
                Y: 2.0 * s,
                Width: text_w,
                Height: h,
            },
        );
        draw_text(
            g,
            &visible,
            self.ui_font,
            self.fmt_left,
            0xB0_00_00_00,
            RectF {
                X: pad + 0.8 * s,
                Y: 1.0 * s,
                Width: text_w,
                Height: h,
            },
        );

        let text_color = if state.phase == HudPhase::Error {
            0xFF_FC_A5_A5
        } else {
            0xFF_FF_FF_FF
        };
        draw_text(
            g,
            &visible,
            self.ui_font,
            self.fmt_left,
            text_color,
            RectF {
                X: pad,
                Y: 0.0,
                Width: text_w,
                Height: h,
            },
        );
    }
}

impl Drop for HudRenderer {
    fn drop(&mut self) {
        unsafe {
            if !self.fmt_left.is_null() {
                GdipDeleteStringFormat(self.fmt_left);
            }
            if !self.ui_font.is_null() {
                GdipDeleteFont(self.ui_font);
            }
            if !self.ui_family.is_null() {
                GdipDeleteFontFamily(self.ui_family);
            }
        }
    }
}

fn common_char_prefix(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(ca, cb)| ca == cb)
        .count()
}

unsafe fn create_font_family(names: &[&str]) -> *mut c_void {
    for name in names {
        let w = wide(name);
        let mut family: *mut c_void = null_mut();
        if GdipCreateFontFamilyFromName(w.as_ptr(), null_mut(), &mut family) == 0 && !family.is_null() {
            return family;
        }
    }
    null_mut()
}

unsafe fn draw_text(
    g: *mut c_void,
    text: &str,
    font: *mut c_void,
    fmt: *mut c_void,
    argb: u32,
    rect: RectF,
) {
    if font.is_null() || fmt.is_null() || text.is_empty() {
        return;
    }
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut brush: *mut c_void = null_mut();
    if GdipCreateSolidFill(argb, &mut brush) == 0 && !brush.is_null() {
        GdipDrawString(
            g,
            w.as_ptr(),
            w.len() as i32,
            font,
            &rect,
            fmt,
            brush,
        );
        GdipDeleteBrush(brush);
    }
}
