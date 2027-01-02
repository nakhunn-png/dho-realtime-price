//! 시세 모듈의 상주 sidecar (DHO Navigator 2.2.1+, 표준 입출력 한 줄 = JSON 하나, `ndjson-v1`).
//!
//! 하는 일 (4단계: 읽기 + 게임 화면 HUD + 시험 서버에 올리기)
//! - Navigator 가 `target` 으로 알려 준 게임 창(hwnd)을 Windows Graphics Capture 로 복사한다
//!   (교역 창이 보이면 0.1초, 아니면 2.5초 간격 — 감지기와 같음). 대상이 없으면 복사를 멈춘다
//! - 교역 창 4줄·도시를 읽는다 (reader.rs)
//! - `target.pid` 의 연결 목록으로 서버를 정한다 (netaddr, 감지기와 같은 주소표). 모르는 주소면 서버 없음
//! - 바뀐 것만 `emit` 하고, 데이터 폴더의 side-log.txt 에 모두 적는다
//! - 감지기 exe 가 켜져 있으면(같은 mutex 이름) 화면을 읽지 않고 기다린다 — 같은 화면을 두 번 읽지 않게
//!
//! - 매각·시세 창 시세를 공유 서버에 올린다 (upload.rs, 지금은 시험 서버만). 등록자는 읽은 캐릭터 이름
//!
//! 게임에는 아무것도 하지 않는다: 화면에 그려진 결과와 Windows 연결 목록만 읽는다.

// 표준 출력은 Navigator 와 주고받는 줄(JSON)만 쓴다. 감지기 cloud.rs 의 println! 은 기록 파일로 보낸다
// (이 파일 안에서 println! 을 쓰는 점검 명령도 같이 기록·표준 오류로 간다)
macro_rules! println {
    ($($t:tt)*) => { $crate::say_out(&format!($($t)*)) };
}

mod ask;
mod cast;
#[path = "../../crates/gamji/src/cloud.rs"]
#[allow(dead_code)]
mod cloud;
#[path = "../../crates/gamji/src/config.rs"]
#[allow(dead_code)]
mod config;
mod hud;
/// 1.0.5: 웹 지도 네비 (감지기와 같은 /api/nav 서버)
#[path = "../../crates/gamji/src/nav.rs"]
#[allow(dead_code)]
mod nav;
#[path = "../../crates/gamji/src/nbhud.rs"]
mod nbhud;
mod reader;
mod upload;

/// cloud.rs 가 쓰는 `crate::collector::now()`
mod collector {
    pub fn now() -> f64 {
        crate::now()
    }
}

static HUD: OnceLock<Hud> = OnceLock::new();

/// 모듈 설정 '게임 화면 알림 끄기' (1.0.1) = 패널 'HUD 끄기' (1.0.4). 켜면 위 줄·알림을 숨긴다 (읽기·올리기는 그대로).
/// 1.0.4: 남만 그래프 틱 HUD 는 켜 두어도 보인다
static HUD_OFF: AtomicBool = AtomicBool::new(false);

/// 1.4.3 (2026-12-11 사용자 "시세모듈 자체의 on off"): 패널 맨 위 스위치 (storage ui.off). 끄면 감지기 exe 가 켜져 있을 때처럼
/// 게임 창을 읽지 않는다 → 캡처·도시/시세 읽기·올리기·HUD·남만 틱·네비 좌표 모두 멈춤. 웹 지도 열기·캐릭터 이름 저장은 그대로
static POWER_OFF: AtomicBool = AtomicBool::new(false);

fn set_power_off(v: &Value) {
    let off = v.as_bool().unwrap_or(false);
    if POWER_OFF.swap(off, Ordering::Relaxed) != off {
        log(if off { "[전원] 모듈 꺼짐 · 화면 읽기·올리기·HUD 멈춤" } else { "[전원] 모듈 켜짐" });
    }
}

/// 1.0.8: 새 모듈 버전 (service update.js 가 storage ui.update 를 보고 보냄). Navigator 알림은 켤 때 한 번이라 놓치기 쉬워,
/// 도시에서 게임 화면 HUD 가 보일 때 한 번 알린다
static UPDATE_V: Mutex<Option<String>> = Mutex::new(None);

/// 1.0.6: HUD 위치 {x, y} (0~1). 숫자가 아니면 기본 자리
fn pos_of(v: &Value) -> Option<(f64, f64)> {
    Some((v["x"].as_f64()?, v["y"].as_f64()?)).filter(|(x, y)| x.is_finite() && y.is_finite())
}

fn set_hud_off(v: &Value) {
    let off = v.as_bool().unwrap_or(false);
    if HUD_OFF.swap(off, Ordering::Relaxed) != off {
        log(if off {
            "[HUD] HUD 끔 (남만 틱은 보임)"
        } else {
            "[HUD] HUD 켬"
        });
    }
}

/// 모듈 설정 '캐릭터 이름' (0.5.1). 비어 있으면 화면에서 읽은 이름을 쓴다
static SET_NAME: Mutex<String> = Mutex::new(String::new());

fn set_name(v: &Value) {
    let n = v.as_str().unwrap_or("").trim().to_string();
    let ok = n.is_empty() || upload::by_ok(&n);
    let mut g = SET_NAME.lock().unwrap();
    if *g != n || !ok {
        log(&match (n.is_empty(), ok) {
            (true, _) => "[등록자] 설정 비어 있음 · 화면에서 읽은 캐릭터 이름을 씁니다".to_string(),
            (false, true) => format!("[등록자] 설정 이름 {n}"),
            (false, false) => {
                format!("[등록자] 설정 이름 '{n}'은 쓸 수 없는 글자가 있어 무시합니다")
            }
        });
    }
    *g = if ok { n } else { String::new() };
}

/// 데이터 폴더의 캐릭터 이름 파일 (0.5.2). Navigator 2.2.1-beta.1 모듈 카드에 설정 칸이 안 보여서 둔 예비 길.
/// 모듈 카드 '폴더 열기'로 열어 메모장으로 적는다. '#' 으로 시작하는 줄과 빈 줄은 건너뛴다
const NAME_FILE: &str = "캐릭터이름.txt";

fn name_file_init(data: &Option<PathBuf>) {
    let Some(d) = data else { return };
    let p = d.join(NAME_FILE);
    if !p.exists() {
        let _ = std::fs::write(&p, "# 캐릭터 이름을 한 줄에 하나씩 적습니다 (여러 캐릭터 가능). 시세를 올릴 때 등록자로 보입니다.
# 게임 화면의 이름과 맞는 줄을 골라 씁니다. 20자까지, . $ # [ ] / 는 쓸 수 없습니다.
");
    }
}

/// 입력 창에서 적은 이름을 파일에 더한다 (0.6.4, 2026-11-22 사용자 "한 번 입력했으면 알아서 저장, 접속할 때마다 묻는 것 치명적").
/// 0.5.4~0.6.3 은 이름 하나만 두고 덮어써서 캐릭터를 바꿀 때마다 다시 물었다. 이제 캐릭터마다 한 줄씩 쌓아 두고,
/// 화면 이름 칸이 그중 하나와 맞으면 그 이름으로 올린다
fn name_file_add(data: &Option<PathBuf>, name: &str) -> bool {
    let mut names = name_file_read(data);
    if !names.iter().any(|n| n == name) {
        names.push(name.to_string());
    }
    name_file_write(data, &names)
}

/// 이름 목록을 통째로 쓴다 (1.0.14: 패널 '캐릭터 이름 재지정'도 이것으로)
fn name_file_write(data: &Option<PathBuf>, names: &[String]) -> bool {
    let Some(d) = data else { return false };
    let txt = format!("# 캐릭터 이름을 한 줄에 하나씩 적습니다 (여러 캐릭터 가능). 시세를 올릴 때 등록자로 보입니다.
# 게임 화면의 이름과 맞는 줄을 골라 씁니다. 20자까지, . $ # [ ] / 는 쓸 수 없습니다.
{}
", names.join("\n"));
    std::fs::write(d.join(NAME_FILE), txt).is_ok()
}

/// 1.0.14 (2026-11-28 사용자 "캐릭터 이름 재지정 메뉴"): 패널에서 저장하면 worker 가 이름 확인을 처음부터 한다
static NAMES_RECHECK: AtomicBool = AtomicBool::new(false);
/// 지금 화면과 맞은 이름 (패널 목록에 '지금 캐릭터'로 표시)
static NAMES_CUR: Mutex<Option<String>> = Mutex::new(None);

/// 저장된 이름 목록과 지금 맞은 이름을 service 에 알린다 → storage ui.names → 패널
fn emit_names(data: &Option<PathBuf>) {
    let cur = NAMES_CUR.lock().unwrap().clone();
    emit(None, json!({ "kind": "names", "names": name_file_read(data), "current": cur }));
}

/// 패널에서 고친 이름 목록 (규칙에 안 맞는 이름·같은 이름은 뺀다, 30개까지)
fn names_from(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for n in v.as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
        let n = n.trim();
        if !n.is_empty() && upload::by_ok(n) && !out.iter().any(|o| o == n) && out.len() < 30 {
            out.push(n.to_string());
        }
    }
    out
}

/// 파일의 이름들 ('#' 줄·빈 줄·규칙에 안 맞는 줄은 건너뜀, 같은 이름은 한 번)
fn name_file_read(data: &Option<PathBuf>) -> Vec<String> {
    let Some(txt) = data
        .as_ref()
        .and_then(|d| std::fs::read_to_string(d.join(NAME_FILE)).ok())
    else {
        return vec![];
    };
    let mut out: Vec<String> = vec![];
    for l in txt.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if !l.is_empty() && !l.starts_with('#') && upload::by_ok(l) && !out.iter().any(|n| n == l) {
            out.push(l.to_string());
        }
    }
    out
}

/// println! 대신: 기록에 남기고, 올리기 실패는 HUD 에도 알린다
fn say_out(msg: &str) {
    log(msg);
    if msg.contains("올리기 실패") {
        if let Some(h) = HUD.get() {
            h.say(
                "upload",
                vec![p("공유 서버에 올리지 못함 · 잠시 뒤 다시 보냅니다", WARN)],
                5000,
            );
        }
    }
}

use hud::{Hud, MUTED, WARN, p, pb};
use reader::{Event, Reader};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const FAST_MS: u64 = 100;
const SLOW_MS: u64 = 2500;
/// 2027-01-01 (바다 렉, 사용자: 지도를 안 켜도 렉이 없어야 한다): 웹 지도가 없을 때 바다에서 읽는 간격.
/// 1초(SNAPSHOT_MIN_MS)보다 짧아야 화면 복사를 연결해 둔 채로 받는다. 전에는 2.5초마다 새로 연결하고 끊었다 (렉이 없는 스캐너는 연결해 둔다)
const SEA_MS: u64 = 900;
/// 2026-12-11: 육지에서 도시를 아직 모를 때
const CITY_MS: u64 = 500;
/// 남만무역정보 창이 열려 있을 때 (분류를 방향키로 넘기면 0.03초마다 바뀜, 감지기와 같음)
const NB_MS: u64 = 15;
// ---------- 1.0.5 웹 지도 네비 (2026-11-25 사용자: "모듈을 켜도 우리 웹 앱에서도 네비게이션 기능이 작동하도록") ----------
// 감지기(gamji collector.rs update_nav)와 같은 방법: 바다에서 측량 좌표가 보이면 0.25초마다 읽어 127.0.0.1:38765 /api/nav 로 보낸다.
// 공유 서버에는 올리지 않는다. 웹사이트 열기 링크에 ?nav=포트 를 붙여, 웹이 이 포트를 기억한다
const NAV_MS: u64 = 250;
const NAV_HD_STEP: f64 = 0.5;
const NAV_HD_JUMP: f64 = 20.0;
const NAV_LOST_SEC: f64 = 5.0;
/// 2027-01-01 (사용자, Navigator 제작자 안내): 바다 좌표는 Navigator 가 읽은 것을 받는다 (services/pipe.js 가 `navi` 로 보냄).
/// 그동안 이 프로그램은 좌표를 읽으려고 화면을 복사하지 않는다. 5초마다 전체 한 장은 그대로 (사용자)
static NAVI: Mutex<Option<Navi>> = Mutex::new(None);
/// 이만큼 소식이 없으면 Navigator 좌표가 끊긴 것으로 보고 다시 직접 읽는다 (pipe.js 는 1초마다 다시 보낸다)
const NAVI_LOST_SEC: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Navi {
    x: u32,
    y: u32,
    hd: Option<f64>,
    at: f64,
}

impl Navi {
    /// `{kind:"navi", x, y, hd}`. 좌표가 없거나 지도 밖이면 None (= 지금 못 읽음)
    fn parse(v: &Value, at: f64) -> Option<Navi> {
        let n = |k: &str, max: f64| v[k].as_f64().map(f64::round).filter(|n| (0.0..max).contains(n));
        Some(Navi {
            x: n("x", 16384.0)? as u32,
            y: n("y", 8192.0)? as u32,
            hd: v["hd"].as_f64().filter(|d| d.is_finite()).map(|d| d.rem_euclid(360.0)),
            at,
        })
    }

    fn now(t: f64) -> Option<Navi> {
        NAVI.lock().unwrap().filter(|n| t - n.at <= NAVI_LOST_SEC)
    }
}

/// 1.5.1 (2026-12-30 사용자): 배 위치는 스캐너·모험 모듈·시세 모듈 가운데 먼저 켠 쪽만 읽는다. 켤 때와 패널 「새로고침」을 누를 때만 확인한다
static TURN: OnceLock<Arc<nav::Turn>> = OnceLock::new();

/// 맡겨 둔 복사가 그 창(h)의 것이고 아직 살아 있으면 꺼내 준다. 아니면 그대로 둔다
fn take_spare(spare: &mut Option<capture::WindowCapture>, h: isize) -> Option<capture::WindowCapture> {
    if spare.as_ref().is_some_and(|c| c.hwnd == h && !c.closed()) {
        spare.take()
    } else {
        None
    }
}

/// 두 방향(도)의 차이 (-180~180)
fn ang_diff(a: f64, b: f64) -> f64 {
    (a - b + 180.0).rem_euclid(360.0) - 180.0
}

/// 한 게임 창의 네비 상태 (감지기 St 의 nav_* 칸)
#[derive(Default)]
struct NavSt {
    t_nav: f64,
    t_sent: f64,
    xy: Option<(u32, u32)>,
    hd: Option<f64>,
    bw: Option<f64>,
    hd_raw: Option<f64>,
    town: Option<(String, String)>,
}

impl NavSt {
    /// 측량 좌표 하나 → 지도. 좌표를 읽고 있는 중이면 true
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        hub: &nav::NavHub,
        h: isize,
        chr: &str,
        coords: Option<(u32, u32)>,
        t: f64,
        heading: Option<f64>,
        bow: Option<f64>,
    ) -> bool {
        let raw0 = std::mem::replace(&mut self.hd_raw, heading);
        let mut heading = heading;
        if let Some(r0) = raw0 {
            if heading.is_none_or(|hd| ang_diff(hd, r0).abs() > NAV_HD_JUMP) {
                heading = self.hd;
            }
        }
        if let Some(c) = coords {
            if self.t_nav == 0.0 {
                log(&format!(
                    "[네비] 측량 좌표를 읽기 시작함 {},{} · 웹 지도에 보냅니다",
                    c.0, c.1
                ));
            }
            self.t_nav = t;
            let moved = |a: Option<f64>, b: Option<f64>| match (a, b) {
                (Some(a), Some(b)) => ang_diff(a, b).abs() >= NAV_HD_STEP,
                (None, None) => false,
                _ => true,
            };
            let turned = moved(heading, self.hd) || moved(bow, self.bw);
            if Some(c) != self.xy || turned || t - self.t_sent > 5.0 {
                (self.xy, self.hd, self.bw, self.t_sent) = (Some(c), heading, bow, t);
                hub.update(h, chr, c.0, c.1, t, heading, bow);
            }
            true
        } else if self.t_nav > 0.0 && t - self.t_nav > NAV_LOST_SEC {
            log("[네비] 측량 좌표가 안 보임");
            (self.t_nav, self.xy, self.hd, self.bw) = (0.0, None, None, None);
            hub.drop_ship(h);
            false
        } else {
            self.t_nav > 0.0
        }
    }
}
/// 남만 도시·분류 이름 강조 색 (감지기 HL_COLOR)
const HL: u32 = 0xff9a2e;
const NET_EVERY: f64 = 2.0;
const EXE_MUTEX: &str = "Local\\dho-price-collector-A";

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ---------- 기록 ----------

static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

fn local_hms() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    format!(
        "{:02}-{:02} {:02}:{:02}:{:02}",
        t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// 데이터 폴더의 side-log.txt 에 한 줄 (2 MB 가 넘으면 side-log.old.txt 로 옮기고 새로 쓴다). 점검 명령은 표준 오류로
// 0.13.0 (2026-11-24 사용자: 모듈 안에 웹사이트 링크): 패널 '웹사이트 열기' → service → 여기서 기본 브라우저로 연다.
// Navigator SDK에는 외부 주소를 여는 API가 없어서 sidecar가 연다. 주소는 고정 (메시지로 받은 주소는 쓰지 않음), 2초에 한 번만
// 0.14.0: page "install" 이면 모듈 설치 페이지 (업데이트 띠의 버튼)
const SITE_URL: &str = "https://real-time-dho.web.app/";
/// 모듈 버전 (manifest.json version 과 같아야 함, tools/module-release.mjs 가 확인). 웹·등록 기록에 보냄 (1.4.6)
pub const MODULE_VERSION: &str = "1.5.9";
const INSTALL_URL: &str = "https://real-time-dho.web.app/module.html";
fn open_site(page: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, w};
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    {
        let mut l = LAST.lock().unwrap();
        if l.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            return;
        }
        *l = Some(std::time::Instant::now());
    }
    // 1.0.5: 웹 지도가 이 PC 의 네비 포트를 기억하게 ?nav=포트 (웹 app.js NAV_PORT)
    let url = match (page, TURN.get().map(|t| t.port())) {
        ("install", _) => INSTALL_URL.to_string(),
        // 방송용 HUD 안내 (2027-01-03 사용자)
        ("cast", _) => cast::HELP.to_string(),
        (_, Some(p)) => format!("{SITE_URL}?nav={p}"),
        (_, None) => SITE_URL.to_string(),
    };
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    log(&format!(
        "[웹사이트] 열기 {}",
        if r.0 as isize > 32 { "됨" } else { "실패" }
    ));
}

fn log(msg: &str) {
    match LOG_PATH.get().and_then(|p| p.as_ref()) {
        Some(p) => {
            if std::fs::metadata(p)
                .map(|m| m.len() > 2_000_000)
                .unwrap_or(false)
            {
                let _ = std::fs::rename(p, p.with_file_name("side-log.old.txt"));
            }
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
            {
                let _ = writeln!(f, "{} {msg}", local_hms());
            }
        }
        None => eprintln!("{msg}"),
    }
}

// ---------- Navigator 와 주고받기 ----------

static OUT: Mutex<()> = Mutex::new(());
static GONE: AtomicBool = AtomicBool::new(false);

fn write_line(v: &Value) {
    let _g = OUT.lock().unwrap();
    let mut o = io::stdout().lock();
    let ok =
        serde_json::to_writer(&mut o, v).is_ok() && o.write_all(b"\n").is_ok() && o.flush().is_ok();
    if !ok {
        GONE.store(true, Ordering::SeqCst); // Host 가 세션을 끝냄
    }
}

/// target: 화면에서 읽은 결과면 Some((역할, 세대)), 대상과 무관하면 None
fn emit(target: Option<(&str, u64)>, data: Value) {
    log(&format!("알림 {data}"));
    let t = target.map_or(
        Value::Null,
        |(role, g)| json!({ "role": role, "generation": g }),
    );
    write_line(&json!({ "t": "emit", "target": t, "data": data }));
}

/// 1.0.13(재) (2026-11-28 다른 PC: 직접 찾은 라이거냥이 창이 pid 0 → 서버를 못 정해 시세·남만이 안 올라감. 그 게임만 다른 권한으로 켜져
/// 창에 직접 물으면 0 이 나옴): 감지기 exe 와 같이 게임 프로세스의 스레드 창 목록에서 찾고 (netaddr::window_pid),
/// 그래도 0 이면 게임 프로세스 중 Navigator 가 알려 준 창(known)의 pid 를 뺀 것이 하나뿐일 때 그것
fn own_pid(h: isize, known: &[Option<&Target>]) -> u32 {
    let p = netaddr::window_pid(h);
    if p != 0 {
        return p;
    }
    let mut rest = netaddr::game_pids(Duration::from_secs(2));
    for t in known.iter().flatten() {
        rest.remove(&t.pid);
    }
    let p = if rest.len() == 1 { rest.into_iter().next().unwrap_or(0) } else { 0 };
    log(&format!("[게임 창] 창 {h:#X} 의 pid 를 창에서 못 얻음 · {}", if p != 0 { format!("게임 프로세스 목록에서 {p}") } else { "후보가 하나가 아니라 모름".into() }));
    p
}

/// 1.0.14: Navigator 목록에 없어 sidecar 가 직접 찾은 맨 앞 게임 창의 역할 이름
const OWN: &str = "own";

/// Navigator 가 알려 준 게임 창 중 활성인 것 (hud 우선)
#[derive(Clone, Debug, PartialEq)]
struct Target {
    role: String,
    generation: u64,
    pid: u32,
    hwnd: isize,
    width: i64,
    height: i64,
}

/// 1.0.11 (2026-11-27 사용자 결정): `active` 인 창만 읽는다. hud 먼저, 그다음 survey.
/// 1.0.12 (2026-11-27 사용자 "이전버전까지는 됐잖아?"): 게임 창이 하나도 활성이 아니면(브라우저로 웹 지도를 보는 중)
/// 멈추지 않고 마지막으로 활성이었던 게임 창(`prev`)을 계속 읽는다 → 웹 지도 네비가 끊기지 않음.
/// 그 창이 목록에 그대로 있으면 그 값으로, 목록이 비었으면 창이 살아 있는 동안(`alive`) 그대로. 창이 닫히면 대상 없음
fn parse_target(
    line: &Value,
    prev: Option<&Target>,
    alive: impl Fn(isize) -> bool,
) -> Option<Target> {
    let hw = |r: &str| {
        line[r]["hwnd"]
            .as_str()
            .and_then(|s| isize::from_str_radix(s.trim_start_matches("0x"), 16).ok())
    };
    let role = match ["hud", "survey"]
        .into_iter()
        .find(|r| line[*r]["active"].as_bool() == Some(true))
    {
        Some(r) => r.to_string(),
        None => {
            // 1.0.13: 마지막 활성 창이 살아 있고 최소화가 아니면 목록 내용과 상관없이 계속 읽는다.
            // (1.0.12 는 Navigator 가 HUD 를 잠깐 떼거나(해역 이동·측량 끊김) 다른 클라이언트만 survey 로 주면 '대상 없음' → 네비·올리기가 멈췄다)
            let p = prev?;
            if !alive(p.hwnd) {
                return None;
            }
            match ["hud", "survey"]
                .into_iter()
                .find(|r| hw(r) == Some(p.hwnd))
            {
                Some(r) => r.to_string(),
                None => return Some(p.clone()),
            }
        }
    };
    view_target(line, &role)
}

/// target 줄의 한 역할(hud·survey) 창. null 이면 None
fn view_target(line: &Value, role: &str) -> Option<Target> {
    let view = &line[role];
    let hwnd = isize::from_str_radix(view["hwnd"].as_str()?.trim_start_matches("0x"), 16).ok()?;
    Some(Target {
        generation: line[format!("{role}Generation")].as_u64().unwrap_or(0),
        pid: view["pid"].as_u64().unwrap_or(0) as u32,
        hwnd,
        width: view["clientWidth"].as_i64().unwrap_or(0),
        height: view["clientHeight"].as_i64().unwrap_or(0),
        role: role.to_string(),
    })
}

// ---------- 서버 (접속 주소) ----------

struct Net {
    book: netaddr::AddrBook,
    t: f64,
    server: Option<String>,
    miss: u32,
    addrs: BTreeSet<String>,
}

/// 에이레네 접속 주소 (모듈 전용. config.js 에 넣으면 헬폴 감지기 exe 동작도 바뀌므로 여기에만 둔다).
/// 2026-11-22 사용자가 에이레네 캐릭터(태아마트)로 접속해 side-log 에서 본 주소. 다른 주소가 보이면 더한다
/// 1.2.0 (2026-11-28 side-log 22:59:38): 에이레네가 203.242.208.208:9067 로 접속 → '?' 로 서버 모름.
/// 헬레네 216-219, 폴라리스 226-229 처럼 에이레네도 4개 대역(206-209)으로 본다
const EIRENE_RANGES: [(&str, &str); 1] = [("203.242.208.206-209", "에이레네")];

impl Net {
    fn new(data: Option<&PathBuf>) -> Self {
        let cfg = config::read_config();
        // 모듈은 한 프로그램이 세 서버를 모두 맡는다 → 감지기와 달리 단독 서버(에이레네)도 주소로 판별한다
        let servers: Vec<String> = cfg.as_ref().map(|c| c.servers.clone()).unwrap_or_default();
        let mut ranges = cfg.as_ref().map(|c| c.ranges.clone()).unwrap_or_default();
        ranges.extend(
            EIRENE_RANGES
                .iter()
                .map(|(a, s)| (a.to_string(), s.to_string())),
        );
        let book = netaddr::AddrBook::new(
            &cfg.as_ref().map(|c| c.addrs.clone()).unwrap_or_default(),
            &servers,
            data.map(|d| d.join("addrs.json")),
            &ranges,
        );
        Net {
            book,
            t: 0.0,
            server: None,
            miss: 0,
            addrs: BTreeSet::new(),
        }
    }

    fn reset(&mut self) {
        self.t = 0.0;
        self.server = None;
        self.miss = 0;
        self.addrs.clear();
    }

    /// 2초마다 게임의 연결 목록 → 서버. 바뀌었으면 Some(새 서버). 아는 주소가 한 번 안 보인 것은 넘긴다 (감지기와 같음)
    fn update(&mut self, pid: u32, t: f64) -> Option<Option<String>> {
        if t - self.t < NET_EVERY {
            return None;
        }
        self.t = t;
        let addrs = if pid != 0 {
            netaddr::remote_addrs(pid)
        } else {
            BTreeSet::new()
        };
        let net = self.book.server_of(&addrs);
        if addrs != self.addrs {
            let known: Vec<String> = addrs
                .iter()
                .map(|a| format!("{a}={}", self.book.lookup(a).unwrap_or_else(|| "?".into())))
                .collect();
            log(&format!(
                "[서버] pid {pid} 연결 {}",
                if known.is_empty() {
                    "(없음)".into()
                } else {
                    known.join(", ")
                }
            ));
            self.addrs = addrs;
        }
        if net.is_some() {
            self.miss = 0;
        } else if self.server.is_some() {
            self.miss += 1;
            if self.miss < 2 {
                return None;
            }
        }
        if net != self.server {
            self.server = net.clone();
            return Some(net);
        }
        None
    }
}

// ---------- 감지기 exe 가 켜져 있나 ----------

fn exe_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
    let w: Vec<u16> = EXE_MUTEX.encode_utf16().chain(Some(0)).collect();
    match unsafe {
        OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            windows::core::PCWSTR(w.as_ptr()),
        )
    } {
        Ok(h) => {
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(_) => false,
    }
}

// ---------- 일꾼: 화면 복사 → 읽기 → 알림 ----------

fn recognizer(data: Option<&PathBuf>) -> recog::Recognizer {
    let (goods, cities) = config::load_names();
    recog::Recognizer::new(&goods, &cities, data.map(|d| d.join("icons")))
}

fn event_json(ev: &Event, server: &Option<String>) -> Value {
    match ev {
        Event::City(c) => json!({ "kind": "city", "city": c }),
        Event::Note(m) => json!({ "kind": "note", "text": m }),
        Event::Ally { city, kind, nation } => json!({ "kind": "ally", "server": server, "city": city, "type": kind, "nation": nation, "ready": server.is_some() }),
        Event::Share { city, rows } => json!({
            "kind": "share", "server": server, "city": city, "ready": server.is_some(),
            "rows": rows.iter().map(|(n, p)| json!([n, p])).collect::<Vec<_>>(),
        }),
        Event::News { city, texts } => {
            json!({ "kind": "news", "server": server, "city": city, "texts": texts, "ready": server.is_some() })
        }
        Event::Nanban {
            culture,
            city,
            kind,
            pts,
            states,
            seen,
            ..
        } => json!({
            "kind": "nanban", "server": server, "ready": server.is_some(), "culture": culture, "city": city, "cat": kind,
            "pts": pts, "states": states.iter().map(|(c, v)| json!([c, v])).collect::<Vec<_>>(), "seen": seen,
        }),
        // 0.9.0: 인근 도시 시세는 지금 도시를 몰라도 올린다 (서버만 알면 됨, 감지기와 같음)
        Event::Near { good, items } => json!({
            "kind": "near", "server": server, "good": good, "ready": server.is_some(),
            "items": items.iter().map(|n| n.json()).collect::<Vec<_>>(),
        }),
        Event::Trade { kind, city, rows } => {
            // 올릴 수 있는 상태인가 (3단계까지는 올리지 않는다. 판단만 같이 알린다)
            let why = if server.is_none() {
                Some("서버를 모름")
            } else if city.is_none() {
                Some("도시를 모름")
            } else {
                None
            };
            json!({
                "kind": "trade", "type": kind, "server": server, "city": city,
                "ready": why.is_none(), "why": why,
                "rows": rows.iter().map(|r| r.json()).collect::<Vec<_>>(),
            })
        }
    }
}

// ---------- 게임 화면 HUD (0.4.0: sidecar 가 직접 그린다) ----------

/// 위 줄: 헬레네 · 리스본 / 서버 확인 중 / 서버 모름
fn status_parts(server: &Option<String>, checked: bool, city: &Option<String>) -> Vec<hud::Part> {
    let mut v = match server {
        Some(s) => vec![hud::srv(s.clone())],
        None if checked => vec![p("서버 모름", WARN)],
        None => vec![p("시세 모듈 · 서버 확인 중", MUTED)],
    };
    if let Some(c) = city {
        v.push(p(" · ", hud::FG));
        v.push(hud::city(c.clone()));
    }
    v
}

/// 아래 줄: 읽은 것을 한 줄 알림으로 (3단계 service 문구 그대로)
fn hud_say(h: &Hud, data: &Value) {
    let fg = hud::FG;
    match data["kind"].as_str() {
        Some("server") => match data["server"].as_str() {
            Some(s) => h.say(
                "server",
                vec![hud::srv(s), p(" 서버 확인", fg)],
                2500,
            ),
            None => h.say(
                "server",
                vec![p("서버를 모름 · 시세를 올리지 않습니다", WARN)],
                4000,
            ),
        },
        Some("city") => {
            if let Some(c) = data["city"].as_str() {
                h.say(
                    "city",
                    vec![
                        hud::city(c),
                        p(" 도착 · ", fg),
                        p("교역소 창을 열면 시세를 읽습니다", MUTED),
                    ],
                    3000,
                );
            }
        }
        Some("note") => h.say(
            "note",
            vec![p(data["text"].as_str().unwrap_or(""), fg)],
            2500,
        ),
        // 1.4.0 마을 국적: 값이 바뀌어 올렸을 때만 ('카사블랑카 동맹국 잉글랜드 · 공유 서버에 등록')
        Some("ally") => {
            if data["changed"] == true {
                h.say(
                    "ally",
                    vec![
                        hud::city(data["city"].as_str().unwrap_or("")),
                        p(format!(" {} {}", data["type"].as_str().unwrap_or(""), data["nation"].as_str().unwrap_or("")), fg),
                        p(" · 공유 서버에 등록", MUTED),
                    ],
                    3000,
                );
            }
        }
        // 1.4.0 도시관리 투자 상황: 올릴 때마다 '카사블랑카 국가별 영향력 잉글랜드 39% · 포르투갈 24% … · 공유 서버에 등록'
        Some("share") => {
            let rows = data["rows"].as_array().cloned().unwrap_or_default();
            let top: Vec<String> = rows
                .iter()
                .take(3)
                .map(|r| format!("{} {}%", r[0].as_str().unwrap_or(""), r[1].as_i64().unwrap_or(0)))
                .collect();
            if data["ready"] != true {
                h.say("share", vec![p("서버를 몰라 국가별 영향력을 올리지 않습니다", WARN)], 4000);
            } else if data["uploaded"].is_string() {
                // 보인 줄의 합이 100% 가 안 되면 목록 아래에 국가가 더 있다 (2026-12-06 제노바: 위 6줄 합 48%)
                let sum: i64 = rows.iter().map(|r| r[1].as_i64().unwrap_or(0)).sum();
                let mut parts = vec![
                    hud::city(data["city"].as_str().unwrap_or("")),
                    p(" 국가별 영향력 ", fg),
                    p(top.join(" · "), hud::FG),
                    p(" · 공유 서버에 등록", MUTED),
                ];
                // 10개국을 다 읽었으면 합이 97% 여도 끝 (반올림, 2026-12-06 세우타 38+34+16+9 = 97 인데 안내가 계속 떴음)
                if rows.len() >= recog::ally::NATIONS.len() {
                    parts.push(p(" · 10개국 모두", hud::FG));
                } else if sum < 98 {
                    parts.push(p(" · 목록을 아래로 내리면 나머지 국가도 등록", WARN));
                }
                h.say("share", parts, 5000);
            }
        }
        // 0.10.0 교역소 대사: 올렸을 때만 짧게
        Some("news") => {
            let n = data["uploaded"].as_u64().unwrap_or(0);
            if n > 0 {
                let texts = data["texts"].as_array().cloned().unwrap_or_default();
                let last = texts.last().and_then(|v| v.as_str()).unwrap_or("");
                h.say(
                    "news",
                    vec![
                        p(
                            format!("{} 교역소 대사 · ", data["city"].as_str().unwrap_or("")),
                            fg,
                        ),
                        p(last, MUTED),
                    ],
                    3500,
                );
            }
        }
        // 0.10.0 남만무역: 도시·분류를 새로 읽을 때마다 '나가사키의 식료품 재고 인식' (감지기와 같은 글, 도시·분류는 주황)
        Some("nanban") => {
            if data["ready"] != true {
                if data["seen"] == true {
                    h.say(
                        "nanban",
                        vec![p("서버를 몰라 남만무역 정보를 올리지 않습니다", WARN)],
                        4000,
                    );
                }
                return;
            }
            if data["seen"] != true {
                return;
            }
            let (Some(c), Some(k)) = (data["city"].as_str(), data["cat"].as_str()) else {
                return;
            };
            h.say(
                "nanban",
                vec![pb(c, HL), p("의 ", fg), pb(k, HL), p(" 재고 인식", fg)],
                2500,
            );
        }
        Some("near") => {
            if data["ready"] != true {
                h.say(
                    "trade",
                    vec![p("서버를 몰라 인근 시세를 올리지 않습니다", WARN)],
                    4000,
                );
                return;
            }
            let items = data["items"].as_array().cloned().unwrap_or_default();
            let first = items.first().map_or(String::new(), |r| {
                format!(
                    "{} {}%{}",
                    r["city"].as_str().unwrap_or(""),
                    r["pct"],
                    r["tr"].as_str().unwrap_or("")
                )
            });
            let more = if items.len() > 1 {
                format!(" 외 {}곳", items.len() - 1)
            } else {
                String::new()
            };
            let srv = data["server"].as_str().unwrap_or("");
            let tail = match data["uploaded"].as_str() {
                Some(to) if Some(to) == upload::TEST_SERVER => p(
                    format!(
                        "· {} 캐릭터로 시험 서버에 올림",
                        data["by"].as_str().unwrap_or("미확인")
                    ),
                    MUTED,
                ),
                Some(_) => p(
                    format!(
                        "· {} 캐릭터로 올림",
                        data["by"].as_str().unwrap_or("미확인")
                    ),
                    fg,
                ),
                None => p("· 올리지 못함 (공유 서버 설정 없음)", WARN),
            };
            h.say(
                "trade",
                vec![
                    hud::srv(srv),
                    p(
                        format!(
                            " 인근 시세 {} · {first}{more} ",
                            data["good"].as_str().unwrap_or("")
                        ),
                        fg,
                    ),
                    tail,
                ],
                6000,
            );
        }
        Some("trade") => {
            if data["ready"] != true {
                let why = match data["why"].as_str() {
                    Some("서버를 모름") => "서버를 몰라",
                    Some("도시를 모름") => "도시를 몰라",
                    Some(w) => w,
                    None => "",
                };
                h.say(
                    "trade",
                    vec![p(format!("{why} 시세를 올리지 않습니다"), WARN)],
                    4000,
                );
                return;
            }
            let rows = data["rows"].as_array().cloned().unwrap_or_default();
            let first = rows.first().map_or(String::new(), |r| {
                let pct = match &r["pct"] {
                    Value::Number(n) => format!("{n}%"),
                    v => v.as_str().unwrap_or("").to_string(),
                };
                format!(
                    "{} {}두캇 / {}{}", // 1.1.1 사용자: 가격과 % 를 나눠 보이게
                    r["name"].as_str().unwrap_or(""),
                    r["price"],
                    pct,
                    r["tr"].as_str().unwrap_or("")
                )
            });
            let more = if rows.len() > 1 {
                format!(" 외 {}종", rows.len() - 1)
            } else {
                String::new()
            };
            let srv = data["server"].as_str().unwrap_or("");
            let kind = if data["type"] == "market" {
                "시세 창"
            } else {
                "매각"
            };
            // 4단계: 올린 곳과 등록자. 시험 서버면 그렇다고 흐리게 붙인다
            let tail = match data["uploaded"].as_str() {
                Some(to) if Some(to) == upload::TEST_SERVER => p(
                    format!(
                        "· {} 캐릭터로 시험 서버에 올림",
                        data["by"].as_str().unwrap_or("미확인")
                    ),
                    MUTED,
                ),
                Some(_) => p(
                    format!(
                        "· {} 캐릭터로 올림",
                        data["by"].as_str().unwrap_or("미확인")
                    ),
                    fg,
                ),
                None => p("· 올리지 못함 (공유 서버 설정 없음)", WARN),
            };
            h.say(
                "trade",
                vec![
                    hud::srv(srv),
                    p(" ", fg),
                    hud::city(data["city"].as_str().unwrap_or("")),
                    p(format!(" {kind} {first}{more} "), fg),
                    tail,
                ],
                6000,
            );
        }
        _ => {}
    }
}

/// 읽힌 글자가 캐릭터 이름 같은가 (감지기 collector.rs `plausible` 과 같음)
fn plausible(name: &str) -> bool {
    let n = name.chars().count();
    let hangul = name.chars().any(|c| ('가'..='힣').contains(&c));
    let latin = name.chars().any(|c| c.is_ascii_alphanumeric());
    (2..=12).contains(&n) && !(hangul && latin)
}

fn worker(
    target: Arc<Mutex<Option<Target>>>,
    survey: Arc<Mutex<Option<Target>>>,
    data: Option<PathBuf>,
    stop: Arc<AtomicBool>,
) {
    let hud = HUD
        .get_or_init(|| {
            nbhud::start(false);
            Hud::start(false)
        })
        .clone();
    let mut up = upload::Uploader::new(data.as_ref());
    log(&format!(
        "[올리기] {}",
        match (up.ready(), upload::TEST_SERVER) {
            (false, _) => "공유 서버 설정이 없어 올리지 않습니다".to_string(),
            (true, Some(s)) => format!("시험 서버 '{s}' 경로에만 올립니다"),
            (true, None) => "읽은 서버에 올립니다".to_string(),
        }
    ));
    let (mut checked, mut city): (bool, Option<String>) = (false, None);
    // 2026-12-11 (사용자 "마을을 인식하는데 너무 오래 걸림"): 클라이언트를 바꿀 때마다 도시를 버리고 다시 읽어서,
    // 바꾼 창에 교역 창이 이미 열려 있으면(지명 칸이 도움말로 가려짐) 창을 닫을 때까지 도시를 몰랐다.
    // 창(hwnd)마다 마지막으로 읽은 도시를 기억해 두고 돌아오면 이어 쓴다. 지명이 보이면 바로 다시 읽어 고치고, 바다·접속 바뀜이면 지운다
    let mut city_mem: HashMap<isize, String> = HashMap::new();
    // 등록자: 왼쪽 위 함대 목록의 자기 이름 (교역 창이 없을 때 5초마다 읽는다)
    let (mut chr, mut t_chr): (Option<String>, f64) = (None, 0.0);
    name_file_init(&data);
    let (mut file_names, mut t_file): (Vec<String>, f64) = (vec![], -9.0);
    // 적힌 이름들(설정 + 파일)과 화면 확인 결과 (None = 아직 못 봄), 맞은 이름
    let (mut declared, mut verified, mut miss): (Vec<String>, Option<bool>, u32) =
        (vec![], None, 0);
    let mut matched: Option<String> = None;
    // 이름 입력 창 (0.5.4): 이름이 없을 때 한 번, 파일 이름이 화면과 다를 때 한 번. '나중에'면 이번 실행 동안 다시 안 묻는다
    let (mut ask, mut asked_missing, mut asked_mismatch): (Option<ask::Handle>, bool, bool) =
        (None, false, false);
    // 입력 창에서 '나중에'를 눌렀으면 이번 실행 동안 다시 묻지 않는다 (캐릭터를 바꿔도)
    let mut said_later = false;
    // 1.0.4: 게임 창(pid)마다 HUD 로 알린 캐릭터 이름. 다시 붙어도(해역 이동·창 바꾸기) 지우지 않는다 → 같은 이름이면 다시 안 알림
    let mut announced: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
    let mut t_game0 = 0.0;
    // 화면 이름 칸에서 마지막으로 읽힌 글자 (입력 창에 미리 채운다)
    let mut seen_name: Option<String> = None;
    let t0 = std::time::Instant::now();
    let mut rd = Reader::with_icons(
        recognizer(data.as_ref()),
        data.as_ref().map(|d| d.join("nanban_icons")),
    );
    log(&format!("[준비] 이름 목록·글자 그림 {:?}", t0.elapsed()));
    let mut net = Net::new(data.as_ref());
    let mut cur: Option<Target> = None;
    let mut cap: Option<capture::WindowCapture> = None;
    let mut seen_at = 0.0;
    let mut t_part = 0.0f64; // 1.4.7: 구석만 복사하기 시작한 때 (바다). 5초마다 전체를 한 장 받는다
    let mut paused: Option<bool> = None;
    let mut t_exe = 0.0;
    // 1.0.5: 웹 지도 네비. 1.5.1: 읽을 차례일 때만 자리를 연다 (nav::Turn). 자리가 없으면 웹 지도가 붙지 못해 여기서는 읽지 않는다
    let nav_hub = Arc::new(nav::NavHub::default());
    nav_hub.set_app("모듈", MODULE_VERSION); // 1.4.6: 웹이 구버전 안내를 띄울지 정한다
    let turn = nav::Turn::new(nav_hub.clone(), "시세 모듈", log);
    let _ = TURN.set(turn.clone());
    cast::open(); // OBS 로 HUD 를 내보내는 주소
    let mut nav_said = Value::Null;
    let mut navs: HashMap<isize, NavSt> = HashMap::new();
    // 1.0.13: 측량 클라이언트가 지금 읽는 창과 다르면 그 창을 따로 복사해 좌표만 읽는다 (창 번호, 복사, 마지막 장 시각)
    let mut nav_cap: Option<(isize, capture::WindowCapture, f64)> = None;
    // 지난 바퀴에 웹 지도가 연결돼 있었는지 (1.2.1)
    let mut map_was = false;
    // Navigator 좌표를 쓰고 있는 창, 그 좌표를 마지막으로 지도에 넘긴 시각, 나침반과 견준 때
    let (mut navi_was, mut navi_at, mut t_cmp): (Option<isize>, f64, f64) = (None, 0.0, 0.0);
    let mut update_told: Option<String> = None;
    // 1.0.14: 마지막으로 맨 앞에 있던 게임 창 (Navigator 목록에 없어도 읽는다), 확인 시각
    let (mut last_fg, mut t_fg): (Option<isize>, f64) = (None, 0.0);
    // 1.0.13(재): 직접 찾은 창의 pid 를 마지막으로 찾은 시각
    let mut t_pid = 0.0;
    // 1.0.14: 같은 창이 다시 붙어 전에 확인한 이름을 이어 왔는지 (첫 서버 읽기에서 지우지 않게)
    let mut carried = false;
    while !stop.load(Ordering::SeqCst) && !GONE.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
        let t = now();
        // 이 바퀴에서 활성에서 물러난 창의 복사 (측량 창으로 넘겨 쓰지 않으면 바퀴 끝에서 꺼진다: Drop = stop)
        let mut spare: Option<capture::WindowCapture> = None;
        // 2026-11-30 (1.2.1, 바다 렉): 바다에서 0.25초마다 읽는 건 웹 지도 네비 때문 → 웹 지도가 /api/nav 에 붙어 있을 때만.
        // 지도가 없으면 바다에서도 2.5초 (바다 판단·HUD 숨기기는 그걸로 충분)
        let map_on = nav_hub.viewers() > 0;
        // 감지기 exe 와 같이 켜져 있으면 쉰다 (5초마다 확인)
        if t - t_exe >= 5.0 {
            t_exe = t;
            let run = exe_running();
            if paused != Some(run) {
                paused = Some(run);
                emit(None, json!({ "kind": "exe", "running": run }));
                if run {
                    log("[감지기] 감지기 exe 가 켜져 있음 · 모듈은 화면을 읽지 않고 기다립니다");
                }
            }
        }
        // 1.4.3: 모듈을 꺼 둔 것도 쉬는 것과 같이 (게임 창을 주지 않음)
        let idle = paused == Some(true) || POWER_OFF.load(Ordering::Relaxed);
        // 1.5.1: 모듈을 끄거나 감지기 때문에 쉬면 네비 자리도 비운다
        turn.set(!idle);
        let say = json!({ "kind": "nav", "on": !idle, "busy": turn.busy(), "reads": turn.reads(), "other": turn.other() });
        if say != nav_said {
            emit(None, say.clone());
            nav_said = say;
        }
        let mut want = if idle {
            None
        } else {
            target.lock().unwrap().clone()
        };
        // 1.0.14 (2026-11-28 다른 PC: Navigator 가 라이거냥이 클라이언트를 hud·survey 어디에도 주지 않아 그 창은 아예 안 읽혔다):
        // 맨 앞에 띄운 게임 창(제목 '대항해시대 온라인')을 기억해 두고, Navigator 가 준 창과 다르면 그 창을 직접 읽는다.
        // 브라우저 등 다른 창이 앞에 와도 그 게임 창이 살아 있고 최소화가 아니면 계속 읽는다
        if idle {
            last_fg = None;
        } else {
            if t - t_fg >= 0.3 {
                t_fg = t;
                let f = capture::foreground();
                if f != 0 && capture::window_title(f) == capture::GAME_TITLE {
                    last_fg = Some(f);
                }
            }
            if last_fg.is_some_and(|f| !capture::is_window(f) || capture::is_minimized(f)) {
                last_fg = None;
            }
            if let Some(f) = last_fg.filter(|f| want.as_ref().map(|w| w.hwnd) != Some(*f)) {
                let (width, height) = capture::client_size(f);
                // 같은 창을 이미 직접 읽는 중이면 그 값 그대로 (매번 새로 만들면 복사가 다시 시작됨)
                // pid 를 못 얻었으면 2초마다 다시 찾는다 (1.0.13(재))
                want = match &cur {
                    Some(c) if c.role == OWN && c.hwnd == f && (c.pid != 0 || t - t_pid < 2.0) => Some(c.clone()),
                    _ => Some(Target {
                        role: OWN.into(),
                        generation: 0,
                        pid: {
                            t_pid = t;
                            let svk = survey.lock().unwrap().clone();
                            own_pid(f, &[want.as_ref(), svk.as_ref()])
                        },
                        hwnd: f,
                        width,
                        height,
                    }),
                };
            }
        }
        // HUD 는 감지기 exe 가 켜져 있으면 숨는다 (감지기 HUD 와 같은 자리라 겹치지 않게)
        // 1.0.4: 'HUD 끄기'는 위 줄·알림만 숨긴다 (남만 틱 HUD 는 보이게 게임 창은 그대로 준다)
        hud.set_game(want.as_ref().map(|w| w.hwnd));
        hud.set_off(HUD_OFF.load(Ordering::Relaxed));
        nbhud::set_off(HUD_OFF.load(Ordering::Relaxed));
        // 대상 창이 바뀜: 복사를 새로 시작하고 읽던 것을 버린다 (같은 창의 크기 변화는 그대로, 활성이 아니면 대상 없음)
        let same = match (&cur, &want) {
            (Some(a), Some(b)) => {
                a.hwnd == b.hwnd && a.pid == b.pid && a.generation == b.generation
            }
            (None, None) => true,
            _ => false,
        };
        // 1.0.8: 해역 이동·창 바꾸기 때 Navigator 는 같은 창(같은 hwnd·pid)을 세대만 바꿔 다시 준다 (기록에 하루 수백 번).
        // 그때마다 복사·도시·이름 확인을 처음부터 하면 잠깐 도시를 모르고 등록자가 '미확인'이 되므로, 같은 창이면 이어서 읽는다
        let same_window = cap.is_some()
            && matches!((&cur, &want), (Some(a), Some(b)) if a.hwnd == b.hwnd && a.pid == b.pid);
        if !same && same_window {
            cur = want.clone();
        } else if !same {
            // 2026-11-30 (바다 렉, 기록에 창 바꾸기마다 복사 2~3개 새로 시작): 바로 끄지 않고 이 바퀴 동안 맡겨 둔다.
            // 측량 창 따로 읽기가 이 창으로 오면 그대로 넘겨 쓴다 (새 복사 = 스레드·그래픽 장치·캡처를 처음부터 만들어 게임이 잠깐 끊김)
            spare = cap.take();
            rd.reset();
            net.reset();
            seen_at = 0.0;
            (checked, city) = (false, None);
            (chr, t_chr) = (None, 0.0);
            (verified, miss, matched) = (None, 0, None);
            (t_game0, seen_name) = (now(), None);
            // 1.0.14: 같은 게임 창(pid)이 다시 붙으면 전에 확인한 이름을 그대로 쓴다 (00:07:24 다시 붙은 직후 남만이 '미확인'으로 올라감).
            // 접속이 바뀌면(캐릭터 바꾸기) 아래 net.update 에서 다시 처음부터 확인한다
            if let Some(n) = want
                .as_ref()
                .and_then(|w| announced.get(&w.pid))
                .filter(|n| declared.contains(n))
            {
                (verified, matched) = (Some(true), Some(n.clone()));
                carried = true;
            }
            hud.set_status(status_parts(&None, false, &None));
            match &want {
                Some(w) => {
                    log(&format!(
                        "[게임 창] 연결 · {} 세대 {} · {}×{} · pid {}",
                        w.role, w.generation, w.width, w.height, w.pid
                    ));
                    if let Some(c) = city_mem.get(&w.hwnd).cloned() {
                        rd.restore_city(&c);
                        city = Some(c.clone());
                        emit(None, json!({ "kind": "city", "city": c }));
                    }
                    // 측량 창으로 따로 읽던 창이 이제 활성 창이면 그 복사를 이어 쓴다
                    let reuse = if nav_cap.as_ref().is_some_and(|n| n.0 == w.hwnd) {
                        log("[네비] 측량 창 따로 읽기를 본 복사로 이어 씀");
                        nav_cap.take().map(|n| n.1)
                    } else {
                        take_spare(&mut spare, w.hwnd)
                    }
                    .filter(|c| !c.closed());
                    cap = Some(reuse.unwrap_or_else(|| capture::WindowCapture::new(w.hwnd, SLOW_MS)));
                }
                None => log("[게임 창] 없음 · 화면 복사를 멈춥니다"),
            }
            cur = want;
        }
        // 1.0.13 (사용자 "네비 좌표는 측량을 켠 클라이언트에서"): 시세·도시·이름은 활성 창(cur)에서, 웹 지도 네비 좌표는
        // Navigator 가 알려 준 측량 원본 클라이언트(survey)에서 읽는다. 둘이 같은 창이면 아래 본 복사에서 같이 읽는다
        let sv = if idle {
            None
        } else {
            survey.lock().unwrap().clone()
        };
        // Navigator 좌표는 측량 원본 창의 것이다. 그 창을 모르면 쓰지 않는다
        let navi = Navi::now(t).filter(|_| sv.is_some());
        let navi_h = navi.and(sv.as_ref()).map(|s| s.hwnd);
        if let (Some(n), Some(s)) = (navi, sv.as_ref()) {
            if n.at != navi_at {
                navi_at = n.at;
                let who = if cur.as_ref().is_some_and(|c| c.hwnd == s.hwnd) {
                    matched.clone().or_else(|| chr.clone())
                } else {
                    announced.get(&s.pid).cloned()
                }
                .unwrap_or_default();
                navs.entry(s.hwnd).or_default().step(&nav_hub, s.hwnd, &who, Some((n.x, n.y)), t, n.hd, None);
            }
        }
        if navi_h != navi_was {
            log(match navi_h {
                Some(_) => "[네비] Navigator 가 읽은 좌표를 씁니다 · 좌표를 읽으려고 화면을 복사하지 않습니다",
                None => "[네비] Navigator 좌표가 끊김 · 직접 읽습니다",
            });
            // 입항·상륙: 5초를 기다리지 않고 바로 화면을 본다
            if let Some(c) = cap.as_ref().filter(|c| c.interval_ms() == capture::HOLD_MS) {
                c.set_interval(if map_on { NAV_MS } else { SEA_MS });
            }
            navi_was = navi_h;
        }
        let nav_h = sv
            .as_ref()
            .filter(|_| navi_h.is_none())
            .map(|s| s.hwnd)
            .filter(|h| cur.as_ref().map(|c| c.hwnd) != Some(*h));
        if nav_cap.as_ref().map(|n| n.0) != nav_h {
            if let Some((h, c, _)) = nav_cap.take() {
                c.stop();
                log("[네비] 측량 창 따로 읽기를 멈춤");
                // 그 창을 이제 본 복사에서 읽으면 배를 지우지 않고 이어 간다
                if let Some(s) = navs
                    .get_mut(&h)
                    .filter(|_| cur.as_ref().map(|c| c.hwnd) != Some(h) && navi_h != Some(h))
                {
                    if s.t_nav > 0.0 {
                        nav_hub.drop_ship(h);
                    }
                    (s.t_nav, s.xy, s.hd, s.bw) = (0.0, None, None, None);
                }
            }
            if let Some(h) = nav_h {
                log(&format!(
                    "[네비] 측량 클라이언트(창 {h:#X})를 따로 읽어 좌표를 웹 지도에 보냅니다"
                ));
                // 방금 활성에서 물러난 창이면 그 복사를 이어 쓴다 (2026-11-30)
                let c = take_spare(&mut spare, h)
                    .unwrap_or_else(|| capture::WindowCapture::new(h, SLOW_MS));
                nav_cap = Some((h, c, 0.0));
            }
        }
        if let (Some((h, nc, seen)), Some(s)) = (nav_cap.as_mut(), sv.as_ref()) {
            if let Some(f) = nc.latest() {
                if f.at != *seen && t - f.at <= 5.0 {
                    *seen = f.at;
                    // 1.4.7 (바다 렉): 다른 창의 네비는 측량 좌표만 읽으므로 늘 오른쪽 아래 구석만 복사한다
                    nc.set_part(true);
                    let off = if f.part { (0, 0) } else { nc.client_offset() };
                    let co = recog::nav::read_coords(&f.rgb, off);
                    let (hd, bw) = match co {
                        Some(_) => (
                            recog::nav::read_heading(&f.rgb, off),
                            recog::nav::read_bow(&f.rgb, off),
                        ),
                        None => (None, None),
                    };
                    // 그 클라이언트의 캐릭터 이름: 전에 활성 창으로 읽었을 때 확인한 이름
                    let who = announced.get(&s.pid).cloned().unwrap_or_default();
                    let on = navs
                        .entry(*h)
                        .or_default()
                        .step(&nav_hub, *h, &who, co, t, hd, bw);
                    nc.set_interval(match (on, map_on) {
                        (true, true) => NAV_MS,
                        (true, false) => SEA_MS,
                        _ => SLOW_MS,
                    });
                }
            }
        }
        // 웹 지도를 켜거나 끔 → 바다에 있는 창은 다음 장을 기다리지 않고 바로 간격을 바꾼다 (켜면 배가 곧바로 보이게)
        if map_on != map_was {
            map_was = map_on;
            log(if map_on {
                "[네비] 웹 지도가 연결됨 · 바다에서 0.25초마다 좌표를 읽습니다"
            } else {
                "[네비] 웹 지도 연결 없음 · 바다에서 0.9초마다 읽습니다"
            });
            let iv = if map_on { NAV_MS } else { SEA_MS };
            if let Some((h, nc, _)) = nav_cap.as_ref() {
                if navs.get(h).is_some_and(|s| s.t_nav > 0.0) {
                    nc.set_interval(iv);
                }
            }
            if let (Some(tg), Some(c)) = (&cur, &cap) {
                let now_iv = c.interval_ms();
                if navs.get(&tg.hwnd).is_some_and(|s| s.t_nav > 0.0)
                    && (now_iv == NAV_MS || now_iv == SEA_MS || now_iv == SLOW_MS)
                {
                    c.set_interval(iv);
                }
            }
        }
        let (Some(tg), Some(c)) = (&cur, &cap) else {
            continue;
        };
        // 직접 찾은 창(OWN)은 Navigator 세대가 없으니 대상 없는 알림으로 보낸다 (세대가 틀리면 Navigator 가 버림)
        let role = if tg.role == OWN {
            None
        } else {
            Some((tg.role.as_str(), tg.generation))
        };
        let before = net.server.clone();
        if let Some(srv) = net.update(tg.pid, t) {
            // 1.0.14: 다시 붙은 직후 서버를 처음 읽은 것은 접속이 바뀐 게 아니다 → 이어 온 이름 확인을 지우지 않는다
            let keep_name = std::mem::take(&mut carried) && before.is_none();
            if !keep_name {
                city_mem.remove(&tg.hwnd);
                // 접속이 바뀌면(캐릭터 바꾸기·서버 이동) 이름 확인을 처음부터 (0.6.3, 2026-11-22: 에이레네 티아마트 → 헬레네 캐릭터로 바꾼 뒤
                // 첫 시세가 이름 칸을 다시 보기 전에 '티아마트'로 올라갔음). 다시 맞춰 볼 때까지 등록자는 '미확인'
                if verified.is_some() || chr.is_some() {
                    log("[등록자] 접속이 바뀌어 캐릭터 이름을 다시 확인합니다");
                }
                (verified, miss, t_chr, matched) = (None, 0, 0.0, None);
                chr = None;
                // 다른 캐릭터면 이름 창을 다시 띄울 수 있게 ('나중에'를 눌렀으면 그대로)
                asked_mismatch = said_later;
            }
            rd.forget_nanban();
            let d = json!({ "kind": "server", "server": srv });
            emit(role, d.clone());
            checked = true;
            hud.set_status(status_parts(&net.server, checked, &city));
            // 1.0.1: 알던 서버에서 접속이 끊기거나 바뀜 = 캐릭터를 바꿈 (감지기 '캐릭터가 바뀜 · 서버 확인 중'과 같은 뜻)
            if before.is_some() && srv.is_none() {
                hud.say(
                    "server",
                    vec![p("캐릭터가 바뀜. 서버 재인식", hud::FG)],
                    3000,
                );
            } else {
                hud_say(&hud, &d);
            }
        }
        let Some(frame) = c.latest() else { continue };
        if frame.at == seen_at || t - frame.at > 5.0 {
            continue;
        }
        seen_at = frame.at;
        rd.news_on = net.server.is_some();
        let off = if frame.part { (0, 0) } else { c.client_offset() };
        // 1.4.7 (2026-12-21 제보: 바다에서 렉): 바다에서는 오른쪽 아래 구석만 복사한다 (전체 화면 복사 안 함, 그림이 약 1/25).
        // 좌표가 안 보이면(입항 등) 이 장은 버리고 다음 장부터 전체를 받는다. 5초마다 한 장은 전체를 받는다
        if frame.part {
            let co = recog::nav::read_coords(&frame.rgb, off);
            if co.is_none() || t - t_part > 5.0 {
                c.set_part(false);
            }
            if co.is_none() {
                continue;
            }
        }
        // 2026-11-30 (바다 렉): 바다에서는 0.25초마다 화면을 받는데, 교역 창 찾기(화면 전체 틀 맞추기)가 장마다 40ms 넘게 든다.
        // 사용자: 측량이 켜져 있으면(바다) 교역 창은 절대 열리지 않는다 → 이 창에 측량 좌표가 보이면 교역 창·지명 읽기를 아예 안 한다
        // (도시는 아래 at_sea 가 지운다). 좌표가 안 보이면(도착 등) 바로 원래대로 장마다 읽는다.
        // 창마다 따로 본다: 한 캐릭터는 바다, 다른 캐릭터는 항구에서 시세를 볼 수 있다 (그 창은 좌표가 없어 그대로 읽음)
        let sea_pre = if frame.part
            || rd.nb_corner.is_none() && navs.get(&tg.hwnd).is_some_and(|s| s.t_nav > 0.0)
        {
            recog::nav::read_coords(&frame.rgb, off)
        } else {
            None
        };
        if sea_pre.is_some() && !frame.part && rd.nb_corner.is_none() {
            t_part = t;
            c.set_part(true);
        }
        let (open, mut events) = if sea_pre.is_some() {
            (false, vec![])
        } else {
            rd.frame(&frame.rgb, off, t)
        };
        for l in rd.take_log() {
            log(&l);
        }
        hud.set_tick(rd.tick);
        nbhud::set(rd.guide.clone().map(|g| nbhud::Guide { win: tg.hwnd, corner: g.corner, city: g.city, seen: g.seen, first: g.first, row0: g.row0 }));
        // 1.0.2: 바다에서는 게임 화면 HUD 를 숨긴다 (도착하면 City 이벤트보다 먼저 풀려 '도착' 알림은 보인다)
        // 1.0.5: 바다 지명을 읽었을 때가 아니라 '도시를 읽은 상태가 아닐 때' 숨긴다. 바다에서 모듈을 켜거나 게임 창에 다시 붙으면
        // 바다 지명을 못 읽는 동안 sea 가 false 로 남아 '헬레네' 같은 HUD 가 바다에서 떴다. 도시 HUD 는 도시를 읽은 뒤에만
        // (이 프레임에서 도시를 새로 읽었으면 rd.city 가 이미 채워져 있어 '도착' 알림은 보인다)
        // 1.0.5: 웹 지도 네비. 교역 창이 열려 있지 않으면 측량 좌표를 읽는다 (감지기와 같음)
        let coords = if open {
            None
        } else if sea_pre.is_some() {
            sea_pre
        } else {
            recog::nav::read_coords(&frame.rgb, off)
        };
        // 1.0.8: 측량 좌표는 바다에서만 보인다 → 지명을 못 읽어도 앞 도시를 지우고 HUD 를 숨긴다
        if coords.is_some() {
            if let Some(ev) = rd.at_sea() {
                log("[도시] 측량 좌표가 보여 바다로 봅니다 · 앞 도시를 지웁니다");
                events.push(ev);
            }
        }
        hud.set_sea(rd.hud_hidden());
        match &rd.city {
            Some(c) => {
                if city_mem.get(&tg.hwnd) != Some(c) {
                    city_mem.insert(tg.hwnd, c.clone());
                }
            }
            None if rd.sea => {
                city_mem.remove(&tg.hwnd);
            }
            None => {}
        }
        // 1.0.8: 새 버전 알림 (도시에서 HUD 가 보일 때, 버전마다 이 실행에서 한 번)
        if !rd.hud_hidden() && !HUD_OFF.load(Ordering::Relaxed) {
            let v = UPDATE_V.lock().unwrap().clone();
            if v.is_some() && v != update_told {
                update_told = v.clone();
                let v = v.unwrap();
                log(&format!("[업데이트] 새 버전 {v} 알림"));
                hud.say(
                    "update",
                    vec![
                        p(format!("시세 모듈 새 버전 {v} · "), hud::FG),
                        p("Navigator 패널 맨 위 '업데이트' 버튼으로 설치", MUTED),
                    ],
                    8000,
                );
            }
        }
        let (hd, bw) = match coords {
            Some(_) => (
                recog::nav::read_heading(&frame.rgb, off),
                recog::nav::read_bow(&frame.rgb, off),
            ),
            None => (None, None),
        };
        let who = matched.clone().or_else(|| chr.clone()).unwrap_or_default();
        // 이 창의 좌표를 Navigator 에서 받는 중이면 위에서 이미 지도에 넘겼다. 화면에서도 좌표가 보일 때만(바다) 복사를 줄인다
        let by_navi = navi.filter(|_| navi_h == Some(tg.hwnd));
        let sailing = if by_navi.is_some() {
            coords.is_some()
        } else {
            navs.entry(tg.hwnd)
                .or_default()
                .step(&nav_hub, tg.hwnd, &who, coords, t, hd, bw)
        };
        if let (Some(n), Some(co), true) = (by_navi, coords, t - t_cmp > 60.0) {
            t_cmp = t;
            log(&format!("[네비 점검] Navigator {},{} 방향 {:?} · 화면 {},{} 나침반 {hd:?} 뱃머리 {bw:?}", n.x, n.y, n.hd, co.0, co.1));
        }
        // 지금 안 보는 창(다른 클라이언트로 바뀜)의 배는 좌표가 끊긴 것처럼 지운다
        navs.retain(|h, s| {
            let gone = *h != tg.hwnd && Some(*h) != nav_h && Some(*h) != navi_h && t - s.t_nav > NAV_LOST_SEC;
            if gone && s.t_nav > 0.0 {
                nav_hub.drop_ship(*h);
                (s.t_nav, s.xy, s.hd, s.bw) = (0.0, None, None, None);
            }
            !gone || s.town.is_some()
        });
        // 복사 간격: 남만 창 0.015초, 교역 창이 보이면 0.1초, 닫힌 지 1.5초가 지나면 2.5초
        if rd.nb_corner.is_some() {
            c.set_interval(NB_MS);
        } else if open {
            c.set_interval(FAST_MS);
        } else if sailing && by_navi.is_some() {
            c.set_part(false);
            c.set_interval(capture::HOLD_MS);
        } else if sailing {
            c.set_interval(if map_on { NAV_MS } else { SEA_MS });
        } else if rd.city.is_none() && !rd.sea && net.server.is_some() {
            // 2026-12-11: 육지에서 도시를 아직 모르면 0.5초마다 (입항 직후 교역소로 바로 들어가도 지명을 놓치지 않게)
            c.set_interval(CITY_MS);
        } else if t - rd.t_trade > 1.5 {
            c.set_interval(SLOW_MS);
        }
        // 1.0.14: 패널에서 이름 목록을 저장함 → 확인을 처음부터 (화면 이름이 목록에 없으면 입력 창도 다시 묻는다)
        if NAMES_RECHECK.swap(false, Ordering::SeqCst) {
            (verified, miss, t_chr, matched) = (None, 0, 0.0, None);
            (asked_missing, asked_mismatch, said_later) = (false, false, false);
            announced.clear();
            t_file = -9.0;
            log("[등록자] 패널에서 이름 목록을 고침 · 화면 이름과 다시 맞춰 봅니다");
        }
        if t - t_file >= 5.0 {
            t_file = t;
            let n = name_file_read(&data);
            if n != file_names {
                emit_names(&data);
                log(&format!(
                    "[등록자] {NAME_FILE} 이름 {}",
                    if n.is_empty() {
                        "(없음)".into()
                    } else {
                        n.join(", ")
                    }
                ));
                file_names = n;
            }
        }
        // 설정 칸 이름이 있으면 맨 앞, 그다음 파일의 이름들
        let mut setting: Vec<String> = vec![];
        let set = SET_NAME.lock().unwrap().clone();
        if !set.is_empty() {
            setting.push(set);
        }
        for n in &file_names {
            if !setting.contains(n) {
                setting.push(n.clone());
            }
        }
        // 적힌 이름이 바뀌면 그 이름들을 게임 글꼴 그림으로 만들어 두고 화면과 다시 맞춰 본다 (0.5.3, 감지기와 같은 방법)
        if setting != declared {
            // 이름이 더해지기만 했고 지금 맞은 이름이 그대로 있으면 확인 결과는 그대로
            let keep = matched.as_ref().is_some_and(|m| setting.contains(m));
            declared = setting;
            rd.r.chars.set_names(&declared);
            if !keep {
                (verified, miss, t_chr, matched) = (None, 0, 0.0, None);
            } else {
                t_chr = 0.0;
            }
            if !declared.is_empty() {
                log(&format!(
                    "[등록자] 적힌 이름 {} · 화면 이름과 맞춰 봅니다",
                    declared.join(", ")
                ));
            }
        }
        if !open && t - t_chr >= 5.0 {
            t_chr = t;
            let (raw, sure) = rd.r.read_character(&frame.rgb, c.client_offset());
            for l in rd.take_log() {
                log(&l);
            }
            // 입력 창에 미리 채울 글자: 이름답지 않아도(숫자 섞임 등) 읽힌 대로. 한두 글자만 고치면 되게
            if let Some(n) = raw
                .clone()
                .map(|n| n.trim().to_string())
                .filter(|n| upload::by_ok(n))
            {
                seen_name = Some(n);
            }
            if !declared.is_empty() {
                match &raw {
                    // 글자 그림이 화면 이름 칸과 90% 넘게 같다 = 적힌 이름이 맞다
                    Some(n) if sure && declared.contains(n) => {
                        if verified != Some(true) || matched.as_ref() != Some(n) {
                            log(&format!("[등록자] {n} · 화면 이름과 맞음"));
                            if announced.get(&tg.pid) != Some(n) {
                                announced.insert(tg.pid, n.clone());
                                hud.say(
                                    "name",
                                    vec![p(
                                        format!("{n} 캐릭터 확인 · 이 이름으로 올립니다"),
                                        hud::FG,
                                    )],
                                    3000,
                                );
                            }
                        }
                        (verified, miss, matched) = (Some(true), 0, Some(n.clone()));
                    }
                    // 1.0.14 (2026-11-28 사용자 "미확인으로 너무 쉽게 뜸"): 이름 칸이 가려지거나 배경 때문에 '합크님5이'처럼 깨져 읽히면
                    // 2~3분마다 '미확인'이 됐다. 이름답지 않은 글자(한글+영숫자 섞임 등)는 다른 캐릭터로 치지 않고 마지막 결과 그대로
                    Some(n) if !plausible(n) => {
                        capture::say_once(&format!("[등록자] 이름 칸 글자가 깨져 읽힘 ({n}) · 마지막 확인 결과 그대로"));
                    }
                    // 이름다운 다른 글자: 처음 확인 중이면 두 번, 이미 맞은 이름이 있으면 세 번 연속일 때 다른 캐릭터로 본다
                    // (캐릭터를 바꾸면 접속이 바뀌어 위 net.update 에서 처음부터 다시 확인한다)
                    Some(n) => {
                        miss += 1;
                        let need = if verified == Some(true) { 3 } else { 2 };
                        if miss >= need && verified != Some(false) {
                            (verified, matched) = (Some(false), None);
                            log(&format!(
                                "[등록자] 화면 이름이 적힌 이름({})과 다름 (읽힌 글자 {n}) · 등록자는 '미확인'",
                                declared.join(", ")
                            ));
                            hud.say("name", vec![p("화면의 캐릭터 이름이 저장된 이름과 달라 등록자를 '미확인'으로 올립니다", WARN)], 6000);
                        }
                    }
                    // 이름 칸이 안 보임 (바다·메뉴 등): 마지막 결과 그대로
                    None => {}
                }
            } else {
                let n = raw.clone().filter(|n| plausible(n) && upload::by_ok(n));
                if n.is_none() && chr.is_none() {
                    capture::say_once(&format!(
                        "[캐릭터] 이름을 못 읽음 (읽힌 글자 {raw:?}) · 등록자는 '미확인'"
                    ));
                }
                if let Some(n) = n {
                    if chr.as_ref() != Some(&n) {
                        log(&format!("[캐릭터] {n}"));
                        if chr.is_some() {
                            hud.say("name", vec![p("캐릭터가 바뀜. 서버 재인식", hud::FG)], 3000);
                        }
                        chr = Some(n);
                    }
                }
            }
        }
        // 1.0.14: 지금 맞은 이름이 바뀌면 패널에 알린다
        let cur_name = matched.clone().filter(|_| verified == Some(true));
        if *NAMES_CUR.lock().unwrap() != cur_name {
            *NAMES_CUR.lock().unwrap() = cur_name;
            emit_names(&data);
        }
        // 이름 입력 창: 교역 창이 닫혀 있고 게임 창이 맨 앞일 때만 (교역 중에 가리지 않게)
        let from_file = SET_NAME.lock().unwrap().is_empty();
        if ask.is_none() && !open && capture::foreground() == tg.hwnd {
            let why = if declared.is_empty()
                && !asked_missing
                && (seen_name.is_some() || t - t_game0 > 30.0)
            {
                asked_missing = true;
                Some(match &seen_name {
                    Some(_) => "화면에서 읽은 이름을 채워 두었습니다. 맞으면 Enter, 틀린 글자가 있으면 고쳐 주세요.".to_string(),
                    None => "화면에서 이름을 읽지 못했습니다. 직접 적어 주세요.".to_string(),
                })
            } else if verified == Some(false) && from_file && !asked_mismatch {
                asked_mismatch = true;
                Some("처음 보는 캐릭터입니다. 이 캐릭터 이름을 적어 주세요. 한 번 적으면 기억합니다.".to_string())
            } else {
                None
            };
            if let Some(why) = why {
                let pre = seen_name
                    .clone()
                    .filter(|n| !declared.contains(n))
                    .unwrap_or_default();
                log(&format!(
                    "[등록자] 이름 입력 창 · 미리 채운 이름 {}",
                    if pre.is_empty() { "(없음)" } else { &pre }
                ));
                ask = Some(ask::open(tg.hwnd, pre, why));
                hud.say(
                    "name",
                    vec![p(
                        "캐릭터 이름 입력 창이 떴습니다 · 창을 눌러 확인해 주세요",
                        WARN,
                    )],
                    8000,
                );
            }
        }
        if let Some(a) = ask.as_ref().and_then(|h| h.lock().unwrap().clone()) {
            ask = None;
            match a {
                ask::Answer::Name(n) => {
                    let ok = name_file_add(&data, &n);
                    log(&format!(
                        "[등록자] 입력 창에서 {n} · {NAME_FILE}에 {}",
                        if ok { "더함" } else { "저장 못 함" }
                    ));
                    if ok {
                        t_file = -9.0; // 바로 다시 읽는다
                        // 이미 있던 이름을 다시 적었으면 확인을 처음부터
                        if declared.contains(&n) {
                            (verified, miss, t_chr, matched) = (None, 0, 0.0, None);
                        }
                    }
                    hud.say(
                        "name",
                        vec![p(
                            format!("캐릭터 이름 {n} 저장 · 화면 이름과 맞춰 봅니다"),
                            hud::FG,
                        )],
                        4000,
                    );
                }
                ask::Answer::Later => {
                    said_later = true;
                    log("[등록자] 입력 창 · 나중에");
                    hud.say("name", vec![p(format!("캐릭터 이름은 나중에 · 모듈 폴더의 {NAME_FILE}에도 적을 수 있습니다"), MUTED)], 5000);
                }
            }
        }
        for ev in &events {
            let mut d = event_json(ev, &net.server);
            // 적힌 이름은 화면과 맞을 때만 쓴다. 적힌 이름이 없으면 화면에서 읽은 이름 (확인 안 된 이름)
            let by = if !declared.is_empty() {
                matched
                    .clone()
                    .filter(|_| verified == Some(true))
                    .unwrap_or_else(|| "미확인".into())
            } else {
                chr.clone().unwrap_or_else(|| "미확인".into())
            };
            if let (Event::Near { good, items }, Some(srv), true) =
                (ev, &net.server, d["ready"] == true)
            {
                let to = up.near(srv, items, &by);
                let list: Vec<String> = items
                    .iter()
                    .map(|n| format!("{} {}%{}", n.city, n.pct, n.tr))
                    .collect();
                log(&format!(
                    "[올리기] {srv} 인근 {good}: {} · 등록자 {by} → {}",
                    list.join(", "),
                    to.as_deref().unwrap_or("못 올림")
                ));
                d["by"] = json!(by);
                d["uploaded"] = json!(to);
            }
            // 1.4.0 도시 국적: 마을 지명 '(동맹국 🚩)' · 도시관리 '투자 상황' 영향력
            if let (Event::Ally { city: ac, kind, nation }, Some(srv)) = (ev, &net.server) {
                if let Some((to, changed)) = up.ally(srv, ac, kind, nation, &by) {
                    log(&format!("[국적] {to} {ac} {kind} {nation} · 등록자 {by}"));
                    d["uploaded"] = json!(to);
                    d["changed"] = json!(changed);
                }
            }
            if let (Event::Share { city: sc, rows }, Some(srv)) = (ev, &net.server) {
                let to = up.share(srv, sc, rows, &by);
                let txt: Vec<String> = rows.iter().map(|(n, p)| format!("{n} {p}%")).collect();
                log(&format!("[영향력] {srv} {sc} {} · 등록자 {by} → {}", txt.join(", "), to.as_deref().unwrap_or("못 올림")));
                d["uploaded"] = json!(to);
            }
            if let (Event::News { city: nc, texts }, Some(srv)) = (ev, &net.server) {
                let n = up.news(srv, nc, texts, &by);
                log(&format!(
                    "[소식] {srv} {nc}: {} · {}",
                    texts.join(" / "),
                    if n > 0 {
                        format!("{n}건 올림")
                    } else {
                        "이미 올린 대사".into()
                    }
                ));
                d["uploaded"] = json!(n);
            }
            if let (
                Event::Nanban {
                    culture,
                    city: nc,
                    kind,
                    pts,
                    raw,
                    states,
                    ..
                },
                Some(srv),
            ) = (ev, &net.server)
            {
                // 반올림 전 틱 (교환비 연구용): "소수 11.3 10.9 …"
                let raw_txt = raw
                    .map(|r| {
                        format!(
                            " · 소수 {}",
                            r.iter()
                                .map(|x| format!("{x:.1}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    })
                    .unwrap_or_default();
                // 1.0.10: 공유 서버에는 소수 틱 (못 읽었으면 정수)
                let vals: Option<Vec<f32>> = pts.map(|p| match raw {
                    Some(r) => r.iter().map(|x| x.clamp(0.0, 100.0)).collect(),
                    None => p.iter().map(|x| *x as f32).collect(),
                });
                let cat = match (nc, kind, &vals) {
                    (Some(c), Some(k), Some(v)) => Some((c.as_str(), k.as_str(), &v[..])),
                    _ => None,
                };
                if let Some((to, sent, cat_sent)) = up.nanban(srv, states, cat, &by) {
                    let st_txt: Vec<String> =
                        sent.iter().map(|(c, v)| format!("{c} {v}")).collect();
                    let st_txt = if st_txt.is_empty() {
                        String::new()
                    } else {
                        format!(" · 상태 {}", st_txt.join(", "))
                    };
                    match (cat_sent, cat) {
                        (true, Some((c, k, _))) => {
                            let p = pts.unwrap_or_default();
                            let pts: Vec<String> = p.iter().map(|x| x.to_string()).collect();
                            log(&format!(
                                "[남만] {to} {culture} {c} {k} {}틱 · {}{raw_txt}{st_txt} · 등록자 {by}",
                                p[p.len() - 1],
                                pts.join(" ")
                            ));
                        }
                        _ => log(&format!("[남만] {to} {culture}{st_txt} · 등록자 {by}")),
                    }
                    d["uploaded"] = json!(to);
                    d["by"] = json!(by);
                }
            }
            if let (
                Event::Trade {
                    city: Some(tc),
                    rows,
                    ..
                },
                Some(srv),
                true,
            ) = (ev, &net.server, d["ready"] == true)
            {
                let to = up.trade(srv, tc, rows, &by);
                log(&format!(
                    "[올리기] {} {tc} {}종 · 등록자 {by} → {}",
                    srv,
                    rows.len(),
                    to.as_deref().unwrap_or("못 올림")
                ));
                d["by"] = json!(by);
                d["uploaded"] = json!(to);
            }
            // 남만 화면은 방향키로 분류를 넘기면 1초에 30번도 바뀌어서 Navigator 에는 보내지 않는다 (emit 은 초당 평균 20개까지, 모듈 JS 는 안 씀)
            if d["kind"] != "nanban" {
                emit(role, d.clone());
            }
            if let Event::City(c) = ev {
                city = c.clone();
                // 1.0.5: 웹 지도 항해일지가 입항을 바로 마감하도록 (감지기 towns)
                if let Some(cn) = c {
                    let who = matched.clone().or_else(|| chr.clone()).unwrap_or_default();
                    let k = (cn.clone(), who);
                    let st = navs.entry(tg.hwnd).or_default();
                    if st.town.as_ref() != Some(&k) {
                        nav_hub.set_town(tg.hwnd, &k.1, &k.0, t);
                        st.town = Some(k);
                    }
                }
                hud.set_status(status_parts(&net.server, checked, &city));
            }
            hud_say(&hud, &d);
        }
    }
    if let Some(c) = cap {
        c.stop();
    }
    if let Some((_, c, _)) = nav_cap {
        c.stop();
    }
}

// ---------- 점검: 그림 파일로 읽어 보기 ----------

/// `price-side --file 그림.png ...` : 그림마다 두 번 읽어(연속 2번 규칙) 결과를 찍는다. 게임 화면 시작점은 (2,39)
fn file_test(paths: &[String]) {
    let mut rd = Reader::new(recognizer(None));
    let mut t = now();
    for p in paths {
        let Some(rgb) = std::fs::read(p)
            .ok()
            .and_then(|b| recog::pngio::load_rgb(&b))
        else {
            println!("{p}: 읽기 실패 (PNG만)");
            continue;
        };
        // KEEP=1: 그림 사이에 읽던 것을 버리지 않는다 (마을 그림 → 투자 상황 그림처럼 이어서 볼 때)
        if std::env::var("KEEP").is_err() {
            rd.reset();
        }
        if let Ok(c) = std::env::var("CITY") {
            rd.set_city_for_test(&c);
        }
        for _ in 0..2 {
            t += 2.0;
            let (open, evs) = rd.frame(&rgb, (2, 39), t);
            for l in rd.take_log() {
                println!("  {l}");
            }
            for e in &evs {
                println!(
                    "{p}: 교역창 {open} · {}",
                    event_json(e, &Some("시험".into()))
                );
            }
        }
    }
}

/// `price-side --hud-test` : 열린 게임 창 위에 HUD 를 맨 앞 여부와 상관없이 20초 동안 띄워 본다 (문구 차례대로)
fn hud_test() {
    let Some(&g) = capture::find_game_windows().first() else {
        println!("게임 창이 없습니다");
        return;
    };
    // 1.2.0: HUD_STYLE 환경 변수 = 패널 ui.hudStyle 과 같은 JSON (색·크기 확인용)
    if let Some(v) = std::env::var("HUD_STYLE")
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
    {
        hud::set_style(hud::Style::from_json(&v), false);
    }
    let h = Hud::start(true);
    nbhud::start(true);
    h.set_game(Some(g));
    h.set_sea(false); // 1.0.2 부터 처음은 바다(숨김)라 시험에서는 끈다
    h.set_status(status_parts(&None, false, &None));
    let steps: Vec<(u64, Value)> = vec![
        (1500, json!({ "kind": "server", "server": "헬레네" })),
        (3000, json!({ "kind": "city", "city": "리스본" })),
        (
            3500,
            json!({ "kind": "trade", "type": "sell", "server": "헬레네", "city": "리스본", "ready": true, "why": null,
            "rows": [{"name":"브랜디","price":360,"pct":110,"tr":"↘"},{"name":"수정","price":731,"pct":108,"tr":"↗"}] }),
        ),
        (
            7000,
            json!({ "kind": "trade", "type": "market", "server": null, "city": "리스본", "ready": false, "why": "서버를 모름", "rows": [] }),
        ),
    ];
    let mut city = None;
    for (wait, d) in steps {
        std::thread::sleep(Duration::from_millis(wait));
        if d["kind"] == "city" {
            city = d["city"].as_str().map(String::from);
        }
        let srv = if d["kind"] == "trade" && d["server"].is_null() {
            None
        } else {
            Some("헬레네".to_string())
        };
        h.set_status(status_parts(&srv, true, &city));
        hud_say(&h, &d);
        println!("{d}");
    }
    // 0.10.0 남만: '재고 인식' 알림 + 틱 HUD (남만 창이 (300,150)에 있다고 치고 98틱 → 19틱)
    hud_say(
        &h,
        &json!({ "kind": "nanban", "ready": true, "seen": true, "city": "안평", "cat": "식료품" }),
    );
    for i in 0..50 {
        let v: u8 = if i < 25 { 98 } else { 19 };
        h.set_tick(Some((
            300 + recog::nanban::WIN_W + 10,
            150 + recog::nanban::tick_y(v),
            v as f32 + 0.3,
        )));
        // 1.5.2 왼쪽 안내: 0.25초마다 하나씩 읽히는 모습
        let n = i / 2;
        nbhud::set(Some(nbhud::Guide { win: g, corner: (300, 150), city: "안평".into(), seen: std::array::from_fn(|k| k < n && k != 6), first: Some(n.saturating_sub(4).min(15)), row0: recog::nanban::KIND_ROW0 }));
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(2000));
}

/// `price-side --upload-test [폴더]` : 시험 서버 리스본에 브랜디 한 줄을 올리고 다시 읽어 본다 (등록자 '모듈시험')
fn upload_test(dir: Option<PathBuf>) {
    let Some(test) = upload::TEST_SERVER else {
        eprintln!("시험 서버가 꺼져 있어 하지 않습니다");
        return;
    };
    let mut up = upload::Uploader::new(dir.as_ref());
    let row = reader::Row {
        name: "브랜디".into(),
        price: 360,
        pct: recog::Pct::Num(110),
        tr: "↘",
        arrow: None,
    };
    let to = up.trade("헬레네", "리스본", &[row], "모듈시험");
    eprintln!("보냄 → {to:?}");
    std::thread::sleep(Duration::from_secs(6));
    let Some(cfg) = config::read_config() else {
        return;
    };
    let auth = dir.unwrap_or_else(std::env::temp_dir).join("fb_auth.json");
    let cl = cloud::Cloud::start(&cfg.api_key, &cfg.database_url, auth);
    match cl.get(&format!(
        "servers/{}/cities/{}/prices/{}/sell",
        cloud::fkey(test),
        cloud::fkey("리스본"),
        cloud::fkey("브랜디")
    )) {
        Ok(v) => eprintln!("다시 읽음: {v}"),
        Err(e) => eprintln!("다시 읽기 실패: {e}"),
    }
}

/// 게임이 CPU·GPU를 먼저 쓰도록 우선순위를 낮춘다 (감지기 shadow.rs 의 lower_priority 와 같음. 2027-01-01 바다 렉)
fn lower_priority() {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Threading::*;
    unsafe {
        let me = GetCurrentProcess();
        let _ = SetPriorityClass(me, BELOW_NORMAL_PRIORITY_CLASS);
        // 효율 모드(EcoQoS): 게임과 CPU 코어·클럭을 덜 다툰다
        let st = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetProcessInformation(me, ProcessPowerThrottling, &st as *const _ as *const _, size_of_val(&st) as u32);
        // 화면 복사(GPU 작업)도 게임보다 뒤로: GPU 우선순위 '낮음'
        if let Ok(g) = LoadLibraryW(windows::core::w!("gdi32.dll")) {
            if let Some(f) = GetProcAddress(g, windows::core::s!("D3DKMTSetProcessSchedulingPriorityClass")) {
                let f: unsafe extern "system" fn(isize, i32) -> i32 = std::mem::transmute(f);
                f(-1, 1);
            }
        }
    }
}

fn main() {
    capture::set_dpi_aware();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--upload-test") {
        upload_test(args.get(2).map(PathBuf::from));
        return;
    }
    // `price-side --ask-test [미리 채울 이름]` : 이름 입력 창만 띄워 보고 답을 적는다 (게임 창이 있으면 그 가운데)
    if args.get(1).map(String::as_str) == Some("--ask-test") {
        let g = capture::find_game_windows().first().copied().unwrap_or(0);
        let h = ask::open(
            g,
            args.get(2).cloned().unwrap_or_default(),
            "화면에서 읽은 이름을 채워 두었습니다. 맞으면 Enter 를 누르세요.".into(),
        );
        while h.lock().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(100));
        }
        eprintln!("답: {:?}", h.lock().unwrap());
        return;
    }
    if args.get(1).map(String::as_str) == Some("--hud-test") {
        hud_test();
        return;
    }
    if args.get(1).map(String::as_str) == Some("--file") {
        let _ = LOG_PATH.set(None);
        file_test(&args[2..]);
        return;
    }
    let data = std::env::var_os("DHO_SIDECAR_DATA_DIR").map(PathBuf::from);
    let _ = LOG_PATH.set(data.as_ref().map(|d| d.join("side-log.txt")));
    // 1.0.14: panic = abort 라 오류가 나면 기록 없이 꺼졌다 (다른 PC 00:17:34). 꺼지기 전에 어디서 났는지 남긴다
    std::panic::set_hook(Box::new(|i| log(&format!("[오류] 모듈이 멈춤 · {i}"))));
    capture::set_log(log);
    netaddr::set_log(log);
    lower_priority();

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let next = |lines: &mut dyn Iterator<Item = io::Result<String>>| -> Option<Value> {
        for l in lines {
            let l = l.ok()?;
            let l = l.trim_end_matches('\r');
            if !l.is_empty() {
                if let Ok(v) = serde_json::from_str::<Value>(l) {
                    return Some(v);
                }
            }
        }
        None
    };
    let Some(hello) = next(&mut lines) else {
        return;
    };
    if hello["t"] != "hello" {
        std::process::exit(2);
    }
    log(&format!(
        "[시작] 시세 sidecar {} · Navigator {}",
        env!("CARGO_PKG_VERSION"),
        hello["navigatorVersion"].as_str().unwrap_or("?")
    ));
    set_name(&hello["input"]["character"]);
    set_hud_off(&hello["input"]["hudOff"]);
    set_power_off(&hello["input"]["off"]);
    hud::set_pos(pos_of(&hello["input"]["hudPos"]), false);
    hud::set_style(hud::Style::from_json(&hello["input"]["hudStyle"]), false);
    write_line(&json!({ "t": "ready" }));
    emit(
        None,
        json!({ "kind": "ready", "version": env!("CARGO_PKG_VERSION") }),
    );
    name_file_init(&data);
    emit_names(&data);

    let target: Arc<Mutex<Option<Target>>> = Arc::new(Mutex::new(None));
    // 1.0.13: 측량 원본 클라이언트 (웹 지도 네비 좌표는 이 창에서 따로 읽는다)
    let survey: Arc<Mutex<Option<Target>>> = Arc::new(Mutex::new(None));
    let stop = Arc::new(AtomicBool::new(false));
    let w = {
        let (target, survey, stop, data) =
            (target.clone(), survey.clone(), stop.clone(), data.clone());
        std::thread::spawn(move || worker(target, survey, data, stop))
    };
    while let Some(line) = next(&mut lines) {
        match line["t"].as_str() {
            Some("target") => {
                let mut g = target.lock().unwrap();
                // 1.0.13: 최소화된 창은 복사가 안 되므로 살아 있지 않은 것으로 본다
                let tg = parse_target(&line, g.as_ref(), |h| unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
                    let w = windows::Win32::Foundation::HWND(h as _);
                    IsWindow(w).as_bool() && !IsIconic(w).as_bool()
                });
                if tg.as_ref().map(|t| (t.hwnd, t.pid, t.generation))
                    != g.as_ref().map(|t| (t.hwnd, t.pid, t.generation))
                {
                    // 1.0.13: Navigator 가 준 목록도 짧게 남긴다 (다른 PC 문제를 기록으로 볼 수 있게)
                    let v = |r: &str| match line[r]["hwnd"].as_str() {
                        Some(h) => format!(
                            "{r} {h}{}",
                            if line[r]["active"].as_bool() == Some(true) {
                                " 활성"
                            } else {
                                ""
                            }
                        ),
                        None => format!("{r} 없음"),
                    };
                    let msg = match &tg {
                        Some(t) => format!(
                            "[대상] {} 세대 {} · 창 {:#X} · pid {}",
                            t.role,
                            t.generation,
                            t.hwnd,
                            if t.pid != 0 { "있음" } else { "없음" }
                        ),
                        None => "[대상] 없음".into(),
                    };
                    log(&format!("{msg} ({}, {})", v("hud"), v("survey")));
                }
                *g = tg;
                *survey.lock().unwrap() = view_target(&line, "survey");
            }
            Some("message") => {
                if line["data"]["kind"] == "character" {
                    set_name(&line["data"]["character"]);
                } else if line["data"]["kind"] == "hud" {
                    set_hud_off(&line["data"]["off"]);
                } else if line["data"]["kind"] == "power" {
                    set_power_off(&line["data"]["off"]);
                } else if line["data"]["kind"] == "hudpos" {
                    hud::set_pos(pos_of(&line["data"]), true);
                } else if line["data"]["kind"] == "hudstyle" {
                    // 1.2.0: 패널 'HUD 설정' 색·크기
                    hud::set_style(hud::Style::from_json(&line["data"]["style"]), true);
                } else if line["data"]["kind"] == "update" {
                    *UPDATE_V.lock().unwrap() = line["data"]["v"].as_str().map(String::from);
                } else if line["data"]["kind"] == "open-site" {
                    open_site(line["data"]["page"].as_str().unwrap_or(""));
                } else if line["data"]["kind"] == "names-set" {
                    // 1.0.14: 패널 '캐릭터 이름 재지정' → 캐릭터이름.txt 를 그 목록으로 바꾸고 다시 확인
                    let names = names_from(&line["data"]["names"]);
                    let ok = name_file_write(&data, &names);
                    log(&format!(
                        "[등록자] 패널에서 이름 목록 저장 {} · {}",
                        if names.is_empty() { "(없음)".into() } else { names.join(", ") },
                        if ok { "저장함" } else { "저장 못 함" }
                    ));
                    NAMES_RECHECK.store(true, Ordering::SeqCst);
                    emit_names(&data);
                } else if line["data"]["kind"] == "navi" {
                    *NAVI.lock().unwrap() = Navi::parse(&line["data"], now());
                } else if line["data"]["kind"] == "nav" {
                    // 1.5.1: 패널 네비 「새로고침」
                    if let Some(t) = TURN.get() {
                        t.refresh();
                    }
                } else if line["data"]["kind"] == "names-get" {
                    emit_names(&data);
                }
            }
            Some("stop") => {
                log(&format!(
                    "[종료] {}",
                    line["reason"].as_str().unwrap_or("?")
                ));
                break;
            }
            _ => {}
        }
        if GONE.load(Ordering::SeqCst) {
            break;
        }
    }
    stop.store(true, Ordering::SeqCst);
    let _ = w.join();
}

#[cfg(test)]
mod navi_tests {
    use super::{NavSt, Navi, nav};
    use serde_json::json;

    #[test]
    fn reads_navigator_position() {
        let n = Navi::parse(&json!({ "kind": "navi", "x": 16031.6, "y": 3216.2, "hd": -10.0 }), 5.0).unwrap();
        assert_eq!((n.x, n.y, n.hd, n.at), (16032, 3216, Some(350.0), 5.0));
        // 방향을 못 읽어도 좌표는 쓴다
        assert_eq!(Navi::parse(&json!({ "x": 1, "y": 2, "hd": null }), 0.0).unwrap().hd, None);
        // 끊김 · 지도 밖 · 엉뚱한 값
        for v in [json!({ "kind": "navi" }), json!({ "x": null, "y": 2 }), json!({ "x": 20000, "y": 2 }), json!({ "x": 1, "y": -5 }), json!({ "x": "1", "y": 2 })] {
            assert_eq!(Navi::parse(&v, 0.0), None, "{v}");
        }
    }

    #[test]
    fn sends_navigator_position_to_map() {
        let (hub, mut s) = (nav::NavHub::default(), NavSt::default());
        assert!(s.step(&hub, 7, "", Some((100, 200)), 1.0, Some(90.0), None));
        let v = hub.ship().unwrap();
        assert_eq!((v["x"].as_u64(), v["y"].as_u64(), v["hd"].as_f64()), (Some(100), Some(200), Some(90.0)));
        // 5초 넘게 끊기면 배를 지운다
        assert!(!s.step(&hub, 7, "", None, 7.0, None, None));
        assert!(hub.ship().is_none());
    }
}

#[cfg(test)]
mod target_tests {
    use super::parse_target;
    use serde_json::json;

    fn view(hwnd: &str, active: bool) -> serde_json::Value {
        json!({ "pid": 1, "hwnd": hwnd, "clientWidth": 1920, "clientHeight": 1080, "active": active })
    }

    #[test]
    fn only_active_window() {
        // hud 활성 → hud
        let yes = |_| true;
        let l = json!({ "t": "target", "hud": view("0x10", true), "hudGeneration": 3, "survey": view("0x20", true), "surveyGeneration": 5, "preferred": "hud" });
        assert_eq!(
            parse_target(&l, None, yes).map(|t| (t.role, t.hwnd, t.generation)),
            Some(("hud".into(), 0x10, 3))
        );
        // hud 비활성, survey 활성 → survey
        let l = json!({ "t": "target", "hud": view("0x10", false), "hudGeneration": 3, "survey": view("0x20", true), "surveyGeneration": 5, "preferred": "hud" });
        let sv = parse_target(&l, None, yes);
        assert_eq!(
            sv.clone().map(|t| (t.role, t.hwnd)),
            Some(("survey".into(), 0x20))
        );
        // 처음부터 둘 다 비활성 → 없음 (preferred 가 있어도)
        let l = json!({ "t": "target", "hud": view("0x10", false), "hudGeneration": 3, "survey": null, "surveyGeneration": 5, "preferred": "hud" });
        assert!(parse_target(&l, None, yes).is_none());
        // 둘 다 없음
        assert!(
            parse_target(
                &json!({ "t": "target", "hud": null, "survey": null, "preferred": null }),
                None,
                yes
            )
            .is_none()
        );
    }

    #[test]
    fn keep_last_active_when_none_active() {
        let yes = |_| true;
        let l = json!({ "t": "target", "hud": view("0x10", true), "hudGeneration": 3, "survey": view("0x20", false), "surveyGeneration": 5 });
        let a = parse_target(&l, None, yes).unwrap();
        // 브라우저가 앞에 옴: 둘 다 비활성 → 마지막 활성 창(0x10) 그대로, 새 세대 반영
        let l = json!({ "t": "target", "hud": view("0x10", false), "hudGeneration": 4, "survey": view("0x20", false), "surveyGeneration": 5 });
        let b = parse_target(&l, Some(&a), yes).unwrap();
        assert_eq!((b.role.as_str(), b.hwnd, b.generation), ("hud", 0x10, 4));
        // 목록이 비었지만 창은 살아 있음 → 그대로
        let e = json!({ "t": "target", "hud": null, "survey": null });
        assert_eq!(parse_target(&e, Some(&b), yes), Some(b.clone()));
        // 창이 닫힘 → 없음
        assert!(parse_target(&e, Some(&b), |_| false).is_none());
        // 1.0.13: 마지막 창이 목록에서 빠지고 다른 비활성 창만 있어도, 창이 살아 있으면 그대로 (HUD 잠깐 떨어짐·다른 클라이언트 survey)
        let l = json!({ "t": "target", "hud": view("0x30", false), "hudGeneration": 6, "survey": null });
        assert_eq!(parse_target(&l, Some(&b), yes), Some(b.clone()));
        // 최소화·닫힘이면 없음
        assert!(parse_target(&l, Some(&b), |_| false).is_none());
        // 다른 창이 활성이 되면 그 창으로
        let l = json!({ "t": "target", "hud": view("0x10", false), "hudGeneration": 4, "survey": view("0x20", true), "surveyGeneration": 5 });
        assert_eq!(parse_target(&l, Some(&b), yes).map(|t| t.hwnd), Some(0x20));
    }
}

#[cfg(test)]
mod name_tests {
    use super::{names_from, plausible};
    use serde_json::json;

    #[test]
    fn garbled_name_is_not_plausible() {
        // 1.0.14: 이름 칸이 깨져 읽힌 글자는 다른 캐릭터로 치지 않는다
        assert!(!plausible("합크님5이"));
        assert!(!plausible("까h닙f이"));
        assert!(plausible("다크냥이"));
        assert!(plausible("타이거낭이"));
    }

    #[test]
    fn panel_names_are_cleaned() {
        let v = json!(["다크냥이", " 암흑냥이 ", "다크냥이", "", "a/b", 3]);
        assert_eq!(names_from(&v), vec!["다크냥이", "암흑냥이"]);
        assert!(names_from(&json!(null)).is_empty());
    }
}

#[cfg(test)]
mod eirene_tests {
    #[test]
    fn eirene_addrs_by_range() {
        let ranges: Vec<(String, String)> = super::EIRENE_RANGES
            .iter()
            .map(|(a, s)| (a.to_string(), s.to_string()))
            .collect();
        let servers = vec!["헬레네".to_string(), "폴라리스".to_string(), "에이레네".to_string()];
        let b = netaddr::AddrBook::new(&[], &servers, None, &ranges);
        // 11-22 은 .207, 11-28 은 .208 로 접속함
        assert_eq!(b.lookup("203.242.208.207:9067").as_deref(), Some("에이레네"));
        assert_eq!(b.lookup("203.242.208.208:9067").as_deref(), Some("에이레네"));
        assert_eq!(b.lookup("203.242.208.216:9067"), None);
    }

    #[test]
    fn hud_style_from_panel() {
        use super::hud::Style;
        let s = Style::from_json(&serde_json::json!({
            "size": 150, "server": {"size": 120, "c": {"에이레네": "#00ff00"}},
            "city": {"size": 80, "c": "#112233"}, "general": {"size": 100, "c": null}
        }));
        assert_eq!(s.scale, 1.5);
        assert_eq!(s.server, 1.2);
        assert_eq!(s.city, 0.8);
        assert_eq!(s.city_color, Some(0x112233));
        assert_eq!(s.general_color, None);
        assert_eq!(s.server_colors, vec![("에이레네".to_string(), 0x00ff00)]);
        assert_eq!(Style::from_json(&serde_json::Value::Null), Style::default());
    }
}

#[cfg(test)]
mod priority_tests {
    /// 게임에 양보하기: 부르면 이 프로그램의 CPU 우선순위가 '보통 아래'가 된다
    #[test]
    fn gives_way_to_the_game() {
        use windows::Win32::System::Threading::*;
        super::lower_priority();
        assert_eq!(unsafe { GetPriorityClass(GetCurrentProcess()) }, BELOW_NORMAL_PRIORITY_CLASS.0);
    }
}
