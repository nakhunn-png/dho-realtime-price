//! 무역 상인 창 안내 HUD (2026-12-31 사용자, 감지기 3.56 · 시세 모듈 1.5.2):
//! 창 왼쪽에 교역품 분류 20개를 게임 차례대로 두고 고른 도시에서 읽은 것과 「미인식」을 보여 준다.
//! 게임의 분류 목록에서는 아직 못 읽은 줄에 노란 네모를 두른다.
//!
//! 감지기와 시세 모듈이 이 파일을 함께 쓴다 (모듈은 `#[path]`). 화면은 게임 창만 복사하므로(WGC) 이 HUD 는 읽는 그림에 찍히지 않는다.
//! 클릭은 통과하고, 게임 창이 맨 앞이고 1초 안에 읽었을 때만 보인다.
use recog::Rgb;
use recog::nanban::{KINDS, LIST_X, ROW_H, ROWS};
use std::sync::Mutex;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

// 색은 모험 모듈의 안내(mohum-scan guide.rs)와 같다
const BG: u32 = 0x10202d;
const EDGE: u32 = 0xc9973a;
const TITLE: u32 = 0xfff4dc;
const DONE: u32 = 0x7fd18b;
const MISS: u32 = 0xf2c14e;
/// 게임 목록에 두르는 네모
const BOX: u32 = 0xffe11e;
const FRESH_SEC: f64 = 1.0;
/// 목록과 게임 창 사이
const SPACE: i32 = 10;

#[derive(Clone, PartialEq, Debug)]
pub struct Guide {
    pub win: capture::Hwnd,
    /// 무역 상인 창의 모서리 (캡처 좌표)
    pub corner: (i64, i64),
    pub city: String,
    /// KINDS 차례. true = 읽음
    pub seen: [bool; 20],
    /// 게임 분류 목록의 맨 윗줄에 보이는 분류 (모르면 네모를 긋지 않는다)
    pub first: Option<usize>,
    /// 분류 목록 첫 줄의 y (모서리 기준. 서안 창은 자리가 다르다)
    pub row0: i64,
}

static NOW: Mutex<Option<(Guide, f64)>> = Mutex::new(None);
static IMAGE: Mutex<Option<Rgb>> = Mutex::new(None);

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// 읽을 때마다 부른다. 1초 넘게 안 부르거나 None 이면 사라진다
pub fn set(g: Option<Guide>) {
    *NOW.lock().unwrap() = g.map(|g| (g, now()));
}

static OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 트레이 「게임 화면 알림」·패널 「HUD 끄기」
pub fn set_off(off: bool) {
    OFF.store(off, std::sync::atomic::Ordering::Relaxed);
}

/// 이 게임 창의 안내만 지운다 (다른 클라이언트의 것은 그대로)
#[allow(dead_code)]
pub fn clear(win: capture::Hwnd) {
    let mut g = NOW.lock().unwrap();
    if g.as_ref().is_some_and(|(g, _)| g.win == win) {
        *g = None;
    }
}

fn rgb(c: u32) -> COLORREF {
    COLORREF(((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff))
}

/// 못 읽은 분류가 놓인 줄 (0~4)
pub fn missing_rows(g: &Guide) -> Vec<i64> {
    let Some(f) = g.first else { return vec![] };
    (0..ROWS).filter(|k| g.seen.get(f + *k as usize).is_some_and(|s| !s)).collect()
}

/// 왼쪽 목록 그림 (배율 s: 1.0 = 96dpi)
pub fn image(g: &Guide, s: f64) -> Rgb {
    let px = |v: f64| (v * s).round() as i32;
    let edge = (2.0 * s).ceil() as i32;
    let n = g.seen.iter().filter(|v| **v).count();
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = |v: f64| {
            CreateFontW(
                -px(v), 0, 0, 0, FW_BOLD.0 as i32, 0, 0, 0,
                DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32, CLIP_DEFAULT_PRECIS.0 as u32, ANTIALIASED_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32, w!("Malgun Gothic"),
            )
        };
        let (big, small) = (font(16.0), font(13.0));
        let width = |f: HFONT, t: &str| {
            let (t, mut z) = (t.encode_utf16().collect::<Vec<u16>>(), SIZE::default());
            let old = SelectObject(dc, f);
            let _ = GetTextExtentPoint32W(dc, &t, &mut z);
            SelectObject(dc, old);
            z.cx
        };
        let count = if n == KINDS.len() { "모두 인식".to_string() } else { format!("{n}/{}", KINDS.len()) };
        let (padx, pady, sign, gap, th, rh) = (px(11.0), px(7.0), px(17.0), px(14.0), px(25.0), px(18.0));
        let row = sign + width(small, "식료품") + gap + width(small, "미인식");
        let w = row.max(width(big, &g.city) + gap + width(small, &count)) + padx * 2;
        let h = pady * 2 + th + rh * KINDS.len() as i32;
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return Rgb::new(1, 1, vec![0; 3]) };
        let old = SelectObject(dc, bmp);
        for (r, c) in [(RECT { left: 0, top: 0, right: w, bottom: h }, EDGE), (RECT { left: edge, top: edge, right: w - edge, bottom: h - edge }, BG)] {
            let b = CreateSolidBrush(rgb(c));
            FillRect(dc, &r, b);
            let _ = DeleteObject(b);
        }
        SetBkMode(dc, TRANSPARENT);
        let put = |f: HFONT, t: &str, c: u32, x: i32, y: i32, rh: i32, right: bool| {
            if t.is_empty() {
                return; // 빈 글자로 DrawTextW 를 부르면 USER32 안에서 죽은 적이 있다
            }
            let was = SelectObject(dc, f);
            SetTextColor(dc, rgb(c));
            let mut v: Vec<u16> = t.encode_utf16().collect();
            let mut q = RECT { left: x, top: y, right: w - padx, bottom: y + rh };
            DrawTextW(dc, &mut v, &mut q, DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_NOCLIP | if right { DT_RIGHT } else { DT_LEFT });
            SelectObject(dc, was);
        };
        put(big, &g.city, TITLE, padx, pady, th, false);
        put(small, &count, if n == KINDS.len() { DONE } else { TITLE }, padx, pady, th, true);
        for (i, (k, seen)) in KINDS.iter().zip(g.seen).enumerate() {
            let (y, c) = (pady + th + rh * i as i32, if seen { DONE } else { MISS });
            put(small, if seen { "●" } else { "○" }, c, padx, y, rh, false);
            put(small, k, c, padx + sign, y, rh, false);
            if !seen {
                put(small, "미인식", c, padx, y, rh, true);
            }
        }
        let _ = GdiFlush();
        let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let im = Rgb::new(w as usize, h as usize, src.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect());
        SelectObject(dc, old);
        for o in [HGDIOBJ::from(bmp), big.into(), small.into()] {
            let _ = DeleteObject(o);
        }
        let _ = DeleteDC(dc);
        im
    }
}

unsafe extern "system" fn list_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                if let Some(im) = &*IMAGE.lock().unwrap() {
                    let mut bi = BITMAPINFO::default();
                    bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: im.w as i32, biHeight: -(im.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
                    let px: Vec<u8> = im.data.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 0]).collect();
                    SetDIBitsToDevice(dc, 0, 0, im.w as u32, im.h as u32, 0, 0, 0, im.h as u32, px.as_ptr() as *const _, &bi, DIB_RGB_COLORS);
                }
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

unsafe extern "system" fn box_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }
}

fn window(class: PCWSTR, proc_: WNDPROC, brush: HBRUSH, alpha: u8) -> Option<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: proc_, hInstance: inst, lpszClassName: class, hbrBackground: brush, ..Default::default() });
        let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        let h = CreateWindowExW(ex, class, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None).ok()?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA);
        Some(h)
    }
}

/// 네모들: 줄마다 속이 빈 테두리. 창은 다섯 줄 크기이고 못 읽은 줄만 남긴다
fn region(rows: &[i64], w: i32, line: i32) -> HRGN {
    unsafe {
        let all = CreateRectRgn(0, 0, 0, 0);
        for k in rows {
            let (a, b) = ((*k * ROW_H) as i32, ((*k + 1) * ROW_H) as i32);
            let (ring, hole) = (CreateRectRgn(0, a, w, b), CreateRectRgn(line, a + line, w - line, b - line));
            CombineRgn(ring, ring, hole, RGN_DIFF);
            CombineRgn(all, all, ring, RGN_OR);
            let _ = DeleteObject(hole);
            let _ = DeleteObject(ring);
        }
        all
    }
}

/// 창을 만들고 따로 도는 스레드에서 0.05초마다 맞춘다. force: 점검용 (게임 창이 맨 앞이 아니어도 보인다)
pub fn start(force: bool) {
    std::thread::spawn(move || unsafe {
        let Some(list) = window(w!("PriceNanbanList"), Some(list_proc), HBRUSH::default(), 242) else { return };
        let Some(boxes) = window(w!("PriceNanbanBox"), Some(box_proc), CreateSolidBrush(rgb(BOX)), 235) else { return };
        SetTimer(list, 1, 50, None);
        // 지금 그려 둔 것: (안내, 게임 창 자리, dpi)
        let mut drawn: Option<(Guide, (i32, i32), u32)> = None;
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message != WM_TIMER || msg.hwnd != list {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                continue;
            }
            let g = NOW.lock().unwrap().clone().filter(|(g, at)| {
                !OFF.load(std::sync::atomic::Ordering::Relaxed) && now() - at <= FRESH_SEC && capture::is_window(g.win) && !capture::is_minimized(g.win) && (force || capture::foreground() == g.win)
            });
            let Some((g, _)) = g else {
                if drawn.take().is_some() {
                    let _ = ShowWindow(list, SW_HIDE);
                    let _ = ShowWindow(boxes, SW_HIDE);
                }
                continue;
            };
            let dpi = GetDpiForWindow(capture::hwnd(g.win)).max(96);
            let (l, t, _, _) = capture::frame_rect(g.win); // 캡처 화면 (0,0) = 바깥 테두리 왼쪽 위
            let cur = (g, (l, t), dpi);
            if drawn.as_ref() == Some(&cur) {
                continue;
            }
            show(&cur.0, (l, t), dpi, list, boxes);
            drawn = Some(cur);
        }
    });
}

unsafe fn show(g: &Guide, (l, t): (i32, i32), dpi: u32, list: HWND, boxes: HWND) {
    unsafe {
        let im = image(g, dpi as f64 / 96.0);
        let (w, h) = (im.w as i32, im.h as i32);
        *IMAGE.lock().unwrap() = Some(im);
        // 창 왼쪽, 세로는 창 가운데에 맞춘다. 게임 화면 위아래와 모니터 왼쪽 밖으로는 나가지 않는다
        let (_, top, _, bottom) = capture::client_rect_screen(g.win);
        let mid = t + g.corner.1 as i32 + 170;
        let x = (l + g.corner.0 as i32 - SPACE - w).max(GetSystemMetrics(SM_XVIRTUALSCREEN));
        let y = (mid - h / 2).min(bottom - h).max(top);
        let _ = SetWindowPos(list, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(list, None, false);
        let rows = missing_rows(g);
        if rows.is_empty() {
            let _ = ShowWindow(boxes, SW_HIDE);
            return;
        }
        let bw = (LIST_X.1 - LIST_X.0) as i32;
        SetWindowRgn(boxes, region(&rows, bw, 2), true); // 영역은 이제 창의 것
        let _ = SetWindowPos(boxes, HWND_TOPMOST, l + (g.corner.0 + LIST_X.0) as i32, t + (g.corner.1 + g.row0) as i32, bw, (ROWS * ROW_H) as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = InvalidateRect(boxes, None, true);
    }
}

/// 게임 그림 위에 안내를 겹쳐 그린다 (점검·시험)
#[allow(dead_code)]
pub fn mock(game: &Rgb, g: &Guide, left: usize) -> Rgb {
    let im = image(g, 1.0);
    let (w, h) = (game.w + left, game.h.max(im.h));
    let mut o = Rgb::new(w, h, vec![40; w * h * 3]);
    let mut blit = |s: &Rgb, x0: i64, y0: i64| {
        for y in 0..s.h {
            for x in 0..s.w {
                let (a, b) = (x0 + x as i64, y0 + y as i64);
                if a >= 0 && b >= 0 && (a as usize) < w && (b as usize) < h {
                    let (i, j) = ((b as usize * w + a as usize) * 3, (y * s.w + x) * 3);
                    o.data[i..i + 3].copy_from_slice(&s.data[j..j + 3]);
                }
            }
        }
    };
    blit(game, left as i64, 0);
    let x = left as i64 + g.corner.0;
    blit(&im, x - SPACE as i64 - im.w as i64, (g.corner.1 + 170 - im.h as i64 / 2).max(0));
    let line = |n: i64| Rgb::new(n as usize, 2, [255, 225, 30].repeat(n as usize * 2));
    let (bw, side) = (LIST_X.1 - LIST_X.0, Rgb::new(2, ROW_H as usize, [255, 225, 30].repeat(2 * ROW_H as usize)));
    for k in missing_rows(g) {
        let y = g.corner.1 + g.row0 + k * ROW_H;
        blit(&line(bw), x + LIST_X.0, y);
        blit(&line(bw), x + LIST_X.0, y + ROW_H - 2);
        blit(&side, x + LIST_X.0, y);
        blit(&side, x + LIST_X.1 - 2, y);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_only_on_missing_rows() {
        let mut seen = [false; 20];
        (seen[11], seen[13]) = (true, true);
        let mut g = Guide { win: 0, corner: (0, 0), city: "단수이".into(), seen, first: Some(11), row0: 241 };
        assert_eq!(missing_rows(&g), [1, 3, 4]); // 보석, 무기류, 총포류
        g.first = None;
        assert!(missing_rows(&g).is_empty());
        g.first = Some(15);
        g.seen = [true; 20];
        assert!(missing_rows(&g).is_empty());
        let a = image(&g, 1.0);
        g.seen[0] = false;
        let b = image(&g, 1.0);
        assert_eq!(a.w.abs_diff(b.w) < 60, true);
        assert_ne!(a.data, b.data);
    }

    /// 진짜 게임 그림에서: 밀린 목록의 맨 윗줄, 네모 자리. NBHUD_OUT 을 주면 겹친 그림을 저장한다
    #[test]
    fn on_game_pictures() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../recog/tests/nanban");
        if !dir.exists() {
            return; // 다른 유저의 이름이 보여 저장소에 없는 그림
        }
        let mut r = recog::Recognizer::new::<&str>(&[], &[], None);
        let mut n = recog::nanban::NanbanReader::new(None);
        // 07: 고른 줄(잡화)이 밀려서 안 보임, 12: 문화권 목록을 펼침 (도시를 몰라 띄우지 않음)
        for (f, want, city) in [("01", 0, true), ("02", 0, true), ("03", 11, true), ("06", 15, true), ("07", 99, true), ("08", 0, true), ("11", 99, true), ("13", 2, true), ("39", 0, true), ("12", 99, false)] {
            let im = recog::pngio::load_rgb(&std::fs::read(dir.join(format!("{f}.png"))).unwrap()).unwrap();
            let c = r.find_dialog(&im).unwrap();
            let s = n.read(&im, c.0, c.1).unwrap();
            let first = n.first_kind(&im, c.0, c.1, recog::nanban::KIND_ROW0, s.kind.as_deref());
            println!("{f}: {:?} {:?} 맨 윗줄 {:?}", s.city, s.kind, first.map(|i| KINDS[i]));
            assert_eq!(s.city.is_some(), city, "{f}");
            if want != 99 {
                assert_eq!(first, Some(want), "{f}");
            }
            // 고른 줄 없이 다섯 줄 글자만으로도 같은 답
            if let (Some(a), Some(b)) = (first, n.first_kind(&im, c.0, c.1, recog::nanban::KIND_ROW0, None)) {
                assert_eq!(a, b, "{f}");
            }
            if let (Ok(out), Some(city)) = (std::env::var("NBHUD_OUT"), s.city) {
                let top = first.unwrap_or(0);
                let g = Guide { win: 0, corner: c, city, seen: std::array::from_fn(|i| i < top + 4 && i != top + 1), first, row0: recog::nanban::KIND_ROW0 };
                recog::pngio::save_rgb(&std::path::Path::new(&out).join(format!("nb{f}.png")), &mock(&im, &g, 130)).unwrap();
            }
        }
    }
}
