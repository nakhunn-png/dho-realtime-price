//! 방송용 주소 (2027-01-02 사용자: 스트리머의 시청자도 HUD 를 보게). OBS 「브라우저」 소스에 http://127.0.0.1:38820/cast 를 넣는다.
//! 주소는 어느 프로그램이든 늘 이것 하나다 (2027-01-03 사용자). 먼저 켠 프로그램이 맡고, 그것이 꺼지면 켜져 있는 다른 프로그램이 이어받는다.
//! 지금 떠 있는 우리 HUD 창들을 그대로 복사해 보낸다. 요청이 올 때만 일하므로 방송을 안 하면 부하가 없다.
//! 어느 프로그램의 HUD 인지는 가리지 않는다: 여럿을 함께 켜도 주소 하나로 다 나온다.
//! 시세 모듈의 module-source/rust/modside/src/cast.rs 는 이 파일의 사본이다. 고치면 거기도 바꾼다
#![allow(dead_code)] // 프로그램마다 쓰는 것이 다르다
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// 스캐너·모험 모듈 / 감지기 / 시세 모듈의 HUD 창 (보이는 것만)
const CLASSES: [&str; 9] = ["MohumScanHud", "MohumScanGuide", "MohumQuestHud", "GamjiHud", "GamjiTick", "PriceNanbanList", "PriceNanbanBox", "PriceSideHud", "PriceSideTick"];
/// 「[스트리머용] HUD 시청자에게 보이게 하기」가 여는 안내 페이지 (모험웹의 cast.html). 시험판은 CAST_PAGE 를 주고 빌드한다
pub const HELP: &str = match option_env!("CAST_PAGE") {
    Some(u) => u,
    None => "https://mohum-dho.web.app/cast.html",
};
/// 방송용 주소의 자리. 네비(38765~)·스캐너(38790~) 자리와 겹치지 않는다. 바꾸면 cast.html 도 바꾼다
const PORT: u16 = 38820;
const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>HUD 방송</title><style>html,body{margin:0;background:transparent;overflow:hidden}canvas{display:block;width:100vw;height:100vh;object-fit:contain}</style><canvas id="c" width="1" height="1"></canvas><script>
const c=document.getElementById("c"),g=c.getContext("2d"),t=document.createElement("canvas"),q=t.getContext("2d");let v="";
function draw(b){const d=new DataView(b),n=d.getUint32(8,true);let w=d.getUint32(0,true)||1,h=d.getUint32(4,true)||1,o=12;
if(c.width!==w||c.height!==h){c.width=w;c.height=h}else g.clearRect(0,0,w,h);
for(let i=0;i<n;i++){const[x,y,a,e]=[0,4,8,12].map(k=>d.getInt32(o+k,true));o+=16;t.width=a;t.height=e;q.putImageData(new ImageData(new Uint8ClampedArray(b,o,a*e*4),a,e),0,0);g.drawImage(t,x,y);o+=a*e*4}}
async function go(){try{const a=new AbortController(),k=setTimeout(()=>a.abort(),3000),r=await fetch("/cast.bin?v="+v,{cache:"no-store",signal:a.signal});if(r.status===200){const b=await r.arrayBuffer();draw(b);v=r.headers.get("X-Cast")||""}else if(r.status!==204)throw 0;clearTimeout(k)}catch{v="";g.clearRect(0,0,c.width,c.height)}setTimeout(go,200)}go();
</script>"#;

struct Pic {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    rgba: Vec<u8>,
}

/// 방송용 주소를 묻는 것이면 답한다. 웹사이트가 부른 것(Origin 이 있음)과 다른 이름으로 들어온 것은 받지 않는다 → false
pub fn serve(s: &mut TcpStream, method: &str, target: &str, origin: &str, host: &str) -> std::io::Result<bool> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if method != "GET" || !matches!(path, "/cast" | "/cast.bin") || !origin.is_empty() || host != format!("127.0.0.1:{}", s.local_addr()?.port()) {
        return Ok(false);
    }
    let head = |code: &str, kind: &str, more: &str, n: usize| format!("HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\n{more}Content-Length: {n}\r\nConnection: close\r\n\r\n");
    if path == "/cast" {
        s.write_all(head("200 OK", "text/html; charset=utf-8", "", PAGE.len()).as_bytes())?;
        s.write_all(PAGE.as_bytes())?;
        return Ok(true);
    }
    let b = frame();
    let mut k = DefaultHasher::new();
    b.hash(&mut k);
    let v = format!("{:x}", k.finish());
    if query.split('&').any(|q| q.strip_prefix("v=") == Some(&v)) {
        s.write_all(b"HTTP/1.1 204 No Content\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n")?;
    } else {
        s.write_all(head("200 OK", "application/octet-stream", &format!("X-Cast: {v}\r\n"), b.len()).as_bytes())?;
        s.write_all(&b)?;
    }
    Ok(true)
}

/// 방송용 주소를 연다. 다른 프로그램이 이미 맡고 있으면 그것이 꺼질 때까지 기다린다
pub fn open() {
    hold(PORT);
}

fn hold(port: u16) {
    go(Box::new(move || loop {
        if let Ok(l) = TcpListener::bind(std::net::SocketAddr::from(([127, 0, 0, 1], port))) {
            run(l);
        }
        std::thread::sleep(Duration::from_secs(1));
    }));
}

fn run(l: TcpListener) {
    for s in l.incoming().flatten() {
        go(Box::new(move || {
            let _ = answer(s);
        }));
    }
}

/// 스레드를 여는 코드가 한 벌만 들어가게 한다 (스캐너 exe 는 2MB 까지)
pub fn go(f: Box<dyn FnOnce() + Send>) {
    std::thread::spawn(f);
}

fn answer(mut s: TcpStream) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut r = BufReader::new(s.try_clone()?);
    let (mut first, mut origin, mut host) = (String::new(), String::new(), String::new());
    r.read_line(&mut first)?;
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() {
            break;
        }
        match l.split_once(':') {
            Some((k, v)) if k.eq_ignore_ascii_case("origin") => origin = v.trim().into(),
            Some((k, v)) if k.eq_ignore_ascii_case("host") => host = v.trim().into(),
            _ => {}
        }
    }
    let mut it = first.split_whitespace();
    if !serve(&mut s, it.next().unwrap_or(""), it.next().unwrap_or(""), &origin, &host)? {
        s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    }
    Ok(())
}

/// 게임 크기, 창 수, 창마다 x·y·w·h 와 RGBA. 게임이 없으면 모두 0
fn frame() -> Vec<u8> {
    let (size, l) = pics().unwrap_or_default();
    let mut b = Vec::with_capacity(12 + l.iter().map(|p| p.rgba.len() + 16).sum::<usize>());
    for n in [size.0, size.1, l.len() as i32] {
        b.extend(n.to_le_bytes());
    }
    for p in l {
        for n in [p.x, p.y, p.w, p.h] {
            b.extend(n.to_le_bytes());
        }
        b.extend(p.rgba);
    }
    b
}

fn pics() -> Option<((i32, i32), Vec<Pic>)> {
    let title = std::env::var("MOHUM_TEST_TITLE").unwrap_or_else(|_| capture::GAME_TITLE.into());
    // 맨 앞의 게임. 아니면 마지막에 쓴 게임 = 창이 쌓인 차례로 가장 위
    let games: Vec<_> = capture::find_windows(&title).into_iter().filter(|g| !capture::is_minimized(*g)).collect();
    let front = capture::foreground();
    let game = games.iter().copied().find(|g| *g == front).or(games.first().copied())?;
    let (l, t, r, b) = capture::client_rect_screen(game);
    let (gw, gh) = (r - l, b - t);
    if gw <= 0 || gh <= 0 {
        return None;
    }
    let mut v: Vec<HWND> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v.reverse(); // 아래 창부터 그린다
    let list = v.into_iter().filter_map(copy_window).map(|mut p| {
        // 게임 밖으로 나간 HUD 는 안쪽으로 민다
        p.x = (p.x - l).clamp(0, (gw - p.w).max(0));
        p.y = (p.y - t).clamp(0, (gh - p.h).max(0));
        p
    });
    Some(((gw, gh), list.collect()))
}

unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
    unsafe {
        if IsWindowVisible(h).as_bool() {
            let mut b = [0u16; 32];
            let n = GetClassNameW(h, &mut b).max(0) as usize;
            if CLASSES.contains(&String::from_utf16_lossy(&b[..n]).as_str()) {
                (*(l.0 as *mut Vec<HWND>)).push(h);
            }
        }
    }
    TRUE
}

/// 창에 그려진 그대로. 영역이 있는 창(빨간 네모)은 영역 밖이 투명하다. 자리는 화면 좌표
fn copy_window(wnd: HWND) -> Option<Pic> {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(wnd, &mut r).ok()?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 2 || h < 2 || w > 8192 || h > 8192 {
            return None;
        }
        let from = GetWindowDC(wnd);
        if from.is_invalid() {
            return None;
        }
        let px = paint(w, h, |dc| BitBlt(dc, 0, 0, w, h, from, 0, 0, SRCCOPY).is_ok());
        ReleaseDC(wnd, from);
        let mut px = px?;
        let rgn = CreateRectRgn(0, 0, 0, 0);
        let mask = if GetWindowRgn(wnd, rgn) == RGN_ERROR {
            None
        } else {
            paint(w, h, |dc| {
                let b = CreateSolidBrush(COLORREF(0xff_ffff));
                let ok = FillRgn(dc, rgn, b).as_bool();
                let _ = DeleteObject(b);
                ok
            })
        };
        let _ = DeleteObject(rgn);
        // 게임에서는 윈도우가 지워 주는 색(시세 HUD 바탕의 분홍)은 여기서도 투명하게 (2027-01-03 사용자)
        let (mut key, mut how) = (COLORREF(0), LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
        let key = (GetLayeredWindowAttributes(wnd, Some(&mut key), None, Some(&mut how)).is_ok() && how.contains(LWA_COLORKEY)).then(|| key.0.to_le_bytes());
        for (i, p) in px.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2);
            match &mask {
                _ if key.is_some_and(|k| p[..3] == k[..3]) => p.fill(0),
                Some(m) if m[i * 4] == 0 => p.fill(0),
                _ => p[3] = 255,
            }
        }
        Some(Pic { x: r.left, y: r.top, w, h, rgba: px })
    }
}

/// w×h 그림판에 그린 것 (BGRA). 처음은 모두 0
unsafe fn paint(w: i32, h: i32, f: impl FnOnce(HDC) -> bool) -> Option<Vec<u8>> {
    unsafe {
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bmp) = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bmp);
            if f(dc) {
                let _ = GdiFlush();
                out = Some(std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec());
            }
            SelectObject(dc, old);
            let _ = DeleteObject(bmp);
        }
        let _ = DeleteDC(dc);
        out
    }
}

#[cfg(test)]
pub mod module_tests {
    use super::*;
    use std::io::Read;
    use windows::core::{PCWSTR, w};

    /// 시험이 켠 다른 프로그램은 그때 열려 있던 연결도 물려받아 붙들고 있다. 연결을 보는 시험(link.rs)과 겹치지 않게
    pub static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn ask(port: u16, path: &str, more: &str) -> (String, Vec<u8>) {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(format!("GET {path} HTTP/1.1\r\n{more}\r\n").as_bytes()).unwrap();
        let mut b = vec![];
        c.read_to_end(&mut b).unwrap();
        let i = b.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        (String::from_utf8(b[..i].to_vec()).unwrap(), b[i..].to_vec())
    }

    unsafe extern "system" fn show(h: HWND, m: u32, wp: windows::Win32::Foundation::WPARAM, lp: LPARAM) -> windows::Win32::Foundation::LRESULT {
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }

    /// 아래 시험이 따로 켜는 프로그램: 가짜 게임 창, HUD 하나(게임 밖), 빨간 네모 하나
    #[test]
    #[ignore]
    fn cast_windows() {
        unsafe {
            let make = |class: PCWSTR, title: PCWSTR, c: u32, r: (i32, i32, i32, i32)| {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(show), lpszClassName: class, hbrBackground: CreateSolidBrush(COLORREF(c)), ..Default::default() });
                let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT, class, title, WS_POPUP, r.0, r.1, r.2, r.3, None, None, None, None).unwrap();
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 242, LWA_ALPHA);
                h
            };
            let g = make(w!("CastTestGame"), w!("방송 시험 게임"), 0x202020, (100, 100, 300, 200));
            let a = make(w!("MohumQuestHud"), w!(""), 0x112233, (350, 120, 120, 40)); // 오른쪽으로 70 나감
            let k = make(w!("PriceSideHud"), w!(""), 0xff00ff, (120, 120, 40, 20)); // 통째로 지우는 색
            let _ = SetLayeredWindowAttributes(k, COLORREF(0xff00ff), 242, LWA_ALPHA | LWA_COLORKEY);
            let b = make(w!("MohumScanGuide"), w!(""), 0x4466ff, (150, 200, 50, 30));
            let (all, hole) = (CreateRectRgn(0, 0, 50, 30), CreateRectRgn(3, 3, 47, 27));
            CombineRgn(all, all, hole, RGN_DIFF);
            SetWindowRgn(b, all, true);
            for h in [g, a, k, b] {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = UpdateWindow(h);
            }
            // CAST_SECS 를 주면 그동안 방송용 주소도 연다 (브라우저로 볼 때)
            let secs = std::env::var("CAST_SECS").ok().and_then(|s| s.parse().ok());
            if secs.is_some() {
                std::env::set_var("MOHUM_TEST_TITLE", "방송 시험 게임");
                open();
            }
            let t = std::time::Instant::now();
            while t.elapsed() < Duration::from_secs(secs.unwrap_or(4)) {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn casts_other_programs_windows() {
        let _one = ONE.lock();
        unsafe { std::env::set_var("MOHUM_TEST_TITLE", "방송 시험 게임") };
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(|| run(l));
        let host = format!("Host: 127.0.0.1:{port}\r\n");
        // 웹사이트, 다른 이름, 다른 주소는 막는다
        for (p, m) in [("/cast", format!("{host}Origin: https://mohum-dho.web.app\r\n")), ("/cast.bin", "Host: evil.test\r\n".into()), ("/cast.bin", String::new()), ("/found", host.clone())] {
            assert!(ask(port, p, &m).0.starts_with("HTTP/1.1 403"), "{p} {m}");
        }
        let (h, b) = ask(port, "/cast", &host);
        assert!(h.starts_with("HTTP/1.1 200") && b == PAGE.as_bytes());
        assert_eq!(ask(port, "/cast.bin", &host).1, [0; 12]); // 게임이 없다
        let name = format!("{}::cast_windows", module_path!().split_once("::").unwrap().1);
        let mut p = std::process::Command::new(std::env::current_exe().unwrap()).args(["--ignored", "--exact", &name]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let (h, b) = ask(port, "/cast.bin?v=0", &host);
        let v = h.lines().find_map(|l| l.strip_prefix("X-Cast: ")).unwrap().to_string();
        let again = ask(port, &format!("/cast.bin?v={v}"), &host);
        let _ = p.wait();
        let n = |i: usize| i32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((n(0), n(4)), (300, 200));
        let (mut o, mut l) = (12, vec![]);
        for _ in 0..n(8) {
            let (w, h) = (n(o + 8), n(o + 12));
            l.push(((n(o), n(o + 4), w, h), &b[o + 16..][..(w * h * 4) as usize]));
            o += 16 + (w * h * 4) as usize;
        }
        assert_eq!(o, b.len());
        let hud = l.iter().find(|p| p.0 == (180, 20, 120, 40)).expect("안쪽으로 민 HUD").1;
        assert!(hud.chunks(4).all(|p| p == [0x33, 0x22, 0x11, 255]), "{:?}", &hud[..8]);
        let red = l.iter().find(|p| p.0 == (50, 100, 50, 30)).expect("네모").1;
        assert!(red[..4] == [0xff, 0x66, 0x44, 255] && red[(15 * 50 + 25) * 4..][..4] == [0; 4]);
        let pink = l.iter().find(|p| p.0 == (20, 20, 40, 20)).expect("시세 HUD").1;
        assert!(pink.iter().all(|v| *v == 0), "지우는 색이 남았다 {:?}", &pink[..4]);
        assert!(again.0.starts_with("HTTP/1.1 204") && again.1.is_empty());
    }

    /// 주소는 하나: 맡던 프로그램이 꺼지면 기다리던 쪽이 이어받는다
    #[test]
    fn takes_over() {
        let _one = ONE.lock();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        hold(port);
        std::thread::sleep(Duration::from_millis(300));
        drop(l);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(ask(port, "/cast", &format!("Host: 127.0.0.1:{port}\r\n")).0.starts_with("HTTP/1.1 200"));
    }
}
