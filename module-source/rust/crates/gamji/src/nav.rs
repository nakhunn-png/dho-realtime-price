//! 네비: 측량 좌표(내 배 위치)를 이 PC에서만 지도에 보낸다 (collector/server.py 의 NavHub · /api/nav 부분).
//!
//! GET /api/nav → 실시간 갱신 (Server-Sent Events). 공개 지도(real-time-dho.web.app)가 `&nav=포트` 로 이 주소에 붙는다.
//! 공유 서버에는 올리지 않는다.
use capture::Hwnd;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// /api/nav 를 읽어도 되는 웹 주소 (공개 지도)
const NAV_ORIGINS: [&str; 2] = [
    "https://real-time-dho.web.app",
    "https://real-time-dho.firebaseapp.com",
];
pub const NAV_PORT: u16 = 38765;

/// 게임 창별 배 위치와 마지막으로 읽은 도시. 바뀌면 /api/nav 를 보고 있는 지도에 바로 보낸다.
/// 보내는 값: {"ships": [...], "towns": [{id, char, city, at}]}. towns 는 배가 없을 때(입항)도 보낸다:
/// 지도 항해일지가 좌표 규칙(도시 근처에서 10초 끊김)을 기다리지 않고 그 도시로 바로 마감하고, 다음 출항의 출발 도시로 쓴다
#[derive(Default)]
pub struct NavHub {
    m: Mutex<(u64, BTreeMap<Hwnd, Value>)>,
    towns: Mutex<BTreeMap<Hwnd, Value>>,
    cv: Condvar,
    /// 지금 /api/nav 를 받고 있는 지도 수 (2026-11-30: 지도가 없으면 바다에서 좌표를 천천히 읽는다)
    viewers: AtomicUsize,
    /// 이 프로그램 이름·버전 (감지기 3.53 · 모듈 1.4.6 부터). 웹은 이 칸이 없으면 구버전으로 보고 업데이트 안내를 띄운다 (2026-12-14)
    app: Mutex<Option<(String, String)>>,
    /// Turn 을 쓰는 프로그램만: 부르는 이름과 자리를 연 때(1970년부터 마이크로초). 이 칸이 있으면 "자리가 열려 있다 = 배 위치를 읽고 있다"
    turn: Mutex<Option<(String, u64)>>,
}

/// 지도 연결 하나 (끊기면 수를 줄인다)
struct Viewer<'a>(&'a AtomicUsize);
impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl NavHub {
    /// 이 프로그램 이름(감지기·에이레네·모듈)과 버전. 웹 지도에 보내는 값마다 같이 보낸다
    pub fn set_app(&self, app: &str, ver: &str) {
        *self.app.lock().unwrap() = Some((app.to_string(), ver.to_string()));
    }

    /// 지금 연결된 웹 지도 수. 지도를 닫으면 다음 보내기(좌표가 바뀔 때, 늦어도 15초 연결 유지) 때 줄어든다
    #[allow(dead_code)] // 모듈만 쓴다
    pub fn viewers(&self) -> usize {
        self.viewers.load(Ordering::SeqCst)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        wid: Hwnd,
        chr: &str,
        x: u32,
        y: u32,
        at: f64,
        hd: Option<f64>,
        bw: Option<f64>,
    ) {
        let mut o = Map::new();
        o.insert("id".into(), json!(wid));
        o.insert("char".into(), json!(chr));
        o.insert("x".into(), json!(x));
        o.insert("y".into(), json!(y));
        o.insert("at".into(), json!(at));
        o.insert("hd".into(), json!(hd));
        o.insert("bw".into(), json!(bw));
        let mut g = self.m.lock().unwrap();
        g.1.insert(wid, Value::Object(o));
        g.0 += 1;
        self.cv.notify_all();
    }

    /// 지금 좌표를 읽고 있는 배 하나
    #[allow(dead_code)] // 모험냥이 모듈만 쓴다
    pub fn ship(&self) -> Option<Value> {
        self.m.lock().unwrap().1.values().next().cloned()
    }

    /// 이 창의 측량 좌표를 지금 읽고 있나 = 바다에 있나
    #[allow(dead_code)] // 모험냥이 모듈만 쓴다
    pub fn at_sea(&self, wid: Hwnd) -> bool {
        self.m.lock().unwrap().1.contains_key(&wid)
    }

    pub fn drop_ship(&self, wid: Hwnd) {
        let mut g = self.m.lock().unwrap();
        if g.1.remove(&wid).is_some() {
            g.0 += 1;
            self.cv.notify_all();
        }
    }

    /// 이 창에서 도시에 들어옴 (도시 이름을 새로 읽었을 때만 부른다. 같은 도시로 돌아온 것도 새로 부른다)
    pub fn set_town(&self, wid: Hwnd, chr: &str, city: &str, at: f64) {
        let mut g = self.m.lock().unwrap();
        self.towns
            .lock()
            .unwrap()
            .insert(wid, json!({"id": wid, "char": chr, "city": city, "at": at}));
        g.0 += 1;
        self.cv.notify_all();
    }

    /// 게임 창이 없어짐
    pub fn drop_town(&self, wid: Hwnd) {
        let mut g = self.m.lock().unwrap();
        if self.towns.lock().unwrap().remove(&wid).is_some() {
            g.0 += 1;
            self.cv.notify_all();
        }
    }

    /// 판(ver)이 바뀔 때까지 최대 timeout 기다린다 → (지금 판, 배 목록, 도시 목록)
    fn wait(&self, ver: u64, timeout: Duration) -> (u64, Vec<Value>, Vec<Value>) {
        let g = self.m.lock().unwrap();
        let (g, _) = self
            .cv
            .wait_timeout_while(g, timeout, |g| g.0 == ver)
            .unwrap();
        let towns = self.towns.lock().unwrap().values().cloned().collect();
        (g.0, g.1.values().cloned().collect(), towns)
    }
}

/// 127.0.0.1 의 38765(사용 중이면 다음 번호, 38784까지)에 서버를 연다 → 포트
#[allow(dead_code)] // 통합 스캐너는 open_door 를 쓴다
pub fn start_server(hub: Arc<NavHub>) -> Option<u16> {
    open_door(hub, NAV_PORT, None).map(|d| d.port)
}

/// 열어 둔 자리. 닫을 수 있다: 다른 프로그램은 자리가 열려 있으면 배 위치를 읽고 있다고 본다
pub struct Door {
    pub port: u16,
    live: Arc<AtomicBool>,
}

impl Door {
    /// 자리를 닫고 붙어 있던 지도도 끊는다
    #[allow(dead_code)] // 통합 스캐너만 쓴다
    pub fn close(self, hub: &NavHub) {
        self.live.store(false, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port)); // 기다리던 accept 를 깨운다
        hub.m.lock().unwrap().0 += 1;
        hub.cv.notify_all();
    }
}

/// base 부터 스무 자리 안에서 서버를 연다. first = 먼저 써 볼 번호 (웹이 기억하는 번호가 바뀌지 않게)
fn open_door(hub: Arc<NavHub>, base: u16, first: Option<u16>) -> Option<Door> {
    let l = first.into_iter().chain(base..base + 20).find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok())?;
    let port = l.local_addr().ok()?.port();
    let live = Arc::new(AtomicBool::new(true));
    let on = live.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            if !on.load(Ordering::SeqCst) {
                return;
            }
            let Ok(s) = s else { continue };
            let (hub, on) = (hub.clone(), on.clone());
            std::thread::spawn(move || {
                let _ = handle(s, &hub, &on);
            });
        }
    });
    Some(Door { port, live })
}

// ---- 누가 읽나 (2026-12-30 사용자: 켤 때 한 번만 확인하고 「새로고침」으로 다시. 둘이 같이 읽는 일이 없게)
// 스캐너, 모험 모듈, 시세 모듈이 같은 규칙을 쓴다: 먼저 켠 쪽이 읽고 나머지는 쉰다. 읽는 동안만 자리를 열어 두고, 자리가 열려 있으면 읽고 있는 것이다.
// 동시에 켜지면 자리를 연 뒤 서로 다시 보고, 먼저 연 쪽만 남는다. 읽던 쪽이 꺼져도 저절로 이어받지 않는다

/// 다른 프로그램이 읽는지
#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
struct Other {
    name: String,
    port: u16,
    since: u64,
    /// 읽는 것이 확실하다. 예전 시세 모듈(1.5.0 까지)은 꺼 두어도 자리가 열려 있고, 바다에서 배를 읽을 때만 티가 난다
    sure: bool,
}

/// 그 자리에서 배 위치를 읽고 있는 프로그램. 네비가 아니거나 스스로 쉬는 예전 모험 모듈이면 None
#[allow(dead_code)]
fn reading_at(port: u16) -> Option<Other> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(200)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    s.write_all(b"GET /api/nav HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
    let (mut b, mut got) = ([0u8; 4096], vec![]);
    let data = loop {
        let n = s.read(&mut b).unwrap_or(0);
        got.extend_from_slice(&b[..n]);
        let t = String::from_utf8_lossy(&got).into_owned();
        if n == 0 && !t.contains("text/event-stream") {
            return None;
        }
        if let Some(d) = t.split_once("data: ").and_then(|d| d.1.split_once("\n\n")) {
            break serde_json::from_str::<Value>(d.0).unwrap_or(Value::Null);
        }
        if n == 0 || got.len() > 60_000 {
            break Value::Null;
        }
    };
    if let Some(p) = data["prog"].as_str() {
        return Some(Other { name: p.into(), port, since: data["since"].as_u64().unwrap_or(0), sure: true });
    }
    // 예전 판은 자리를 늘 열어 둔다. 감지기와 네비는 켜 두면 읽으니 읽는 것으로 본다. 모험 모듈(1.1.6 까지)만은 이쪽 자리를 보고 스스로 쉰다
    let n = match data["app"].as_str() {
        Some("모험냥이") => return None,
        Some("모듈") => "시세 모듈",
        Some("감지기" | "에이레네") => "감지기",
        Some("네비") => "모험냥이 네비",
        _ => "다른 네비",
    };
    // 예전 시세 모듈은 읽는 동안 늦어도 7.5초마다 배를 새로 적는다. 오래된 배는 끄기 전에 적은 것이다
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let ship = data["ships"].as_array().into_iter().flatten().any(|s| s["at"].as_f64().is_some_and(|t| (now - t).abs() < 12.0));
    Some(Other { name: n.into(), port, since: 0, sure: n != "시세 모듈" || ship })
}

#[derive(Default)]
#[allow(dead_code)]
struct Seat {
    door: Option<Door>,
    /// 마지막으로 보았을 때 읽고 있던 다른 프로그램
    other: Option<Other>,
    last: Option<u16>,
}

/// 이 프로그램이 배 위치를 읽을 차례인가
#[allow(dead_code)]
pub struct Turn {
    hub: Arc<NavHub>,
    name: String,
    log: fn(&str),
    /// 자리를 찾는 첫 번호. 시험만 다르다
    base: u16,
    want: AtomicBool,
    busy: AtomicBool,
    seat: Mutex<Seat>,
}

#[allow(dead_code)]
impl Turn {
    /// name = 다른 프로그램의 창에 보일 이름
    pub fn new(hub: Arc<NavHub>, name: &str, log: fn(&str)) -> Arc<Self> {
        Arc::new(Turn { hub, name: name.into(), log, base: NAV_PORT, want: AtomicBool::new(false), busy: AtomicBool::new(false), seat: Default::default() })
    }

    /// 네비를 켜거나 끈다. 켤 때 한 번 확인한다
    pub fn set(self: &Arc<Self>, on: bool) {
        if self.want.swap(on, Ordering::SeqCst) == on {
            return;
        }
        if on {
            self.refresh();
        } else {
            self.leave(None);
        }
    }

    /// 「새로고침」: 다른 네비를 다시 본다
    pub fn refresh(self: &Arc<Self>) {
        self.go(false);
    }

    /// 「여기서 읽기」: 읽는지 알 수 없는 예전 시세 모듈이 있어도 여기서 읽는다. 배를 읽고 있는 것이 보이면 그래도 쉰다
    pub fn take(self: &Arc<Self>) {
        self.go(true);
    }

    fn go(self: &Arc<Self>, take: bool) {
        if self.want.load(Ordering::SeqCst) && !self.busy.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            std::thread::spawn(move || {
                me.look(take);
                me.busy.store(false, Ordering::SeqCst);
                // 보는 동안 껐다 켠 것
                if me.want.load(Ordering::SeqCst) && !me.reads() && me.other().is_none() {
                    me.refresh();
                }
            });
        }
    }

    pub fn reads(&self) -> bool {
        self.want.load(Ordering::SeqCst) && self.seat.lock().unwrap().door.is_some()
    }

    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn other(&self) -> Option<String> {
        self.seat.lock().unwrap().other.as_ref().map(|o| o.name.clone())
    }

    /// 그 프로그램이 읽는지 알 수 없다 → 「여기서 읽기」를 보인다
    pub fn unsure(&self) -> bool {
        self.seat.lock().unwrap().other.as_ref().is_some_and(|o| !o.sure)
    }

    /// 지도가 붙을 자리: 여기서 읽으면 이 프로그램, 쉬는 중이면 읽고 있는 프로그램
    pub fn port(&self) -> u16 {
        let s = self.seat.lock().unwrap();
        s.door.as_ref().map(|d| d.port).or(s.other.as_ref().map(|o| o.port)).or(s.last).unwrap_or(self.base)
    }

    fn leave(&self, other: Option<Other>) {
        let mut s = self.seat.lock().unwrap();
        s.other = other;
        if let Some(d) = s.door.take() {
            (self.log)(&format!("[네비] 자리 {} 닫음", d.port));
            d.close(&self.hub);
        }
    }

    /// 이쪽보다 먼저 읽고 있는 프로그램. take 이거나 이미 읽는 중이면 확실한 것만
    fn before(&self, mine: Option<(u16, u64)>, take: bool) -> Option<Other> {
        let l: Vec<_> = (self.base..self.base + 8)
            .filter(|p| mine.is_none_or(|m| m.0 != *p))
            .map(|p| std::thread::spawn(move || reading_at(p)))
            .collect();
        let l: Vec<_> = l.into_iter().filter_map(|t| t.join().ok().flatten()).collect();
        l.into_iter().filter(|o| (o.sure || !take && mine.is_none()) && mine.is_none_or(|(mp, mt)| (o.since, o.port) < (mt, mp))).min_by_key(|o| (!o.sure, o.since, o.port))
    }

    fn look(&self, take: bool) {
        let mut mine = self.seat.lock().unwrap().door.as_ref().map(|d| d.port).zip(self.hub.turn.lock().unwrap().as_ref().map(|t| t.1));
        let mut o = self.before(mine, take);
        if o.is_none() && mine.is_none() && self.want.load(Ordering::SeqCst) {
            let mut s = self.seat.lock().unwrap();
            // 연 때를 먼저 적고 연다: 자리가 보이면 때도 보인다
            let t = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
            *self.hub.turn.lock().unwrap() = Some((self.name.clone(), t));
            s.door = open_door(self.hub.clone(), self.base, s.last);
            s.other = None;
            let Some(p) = s.door.as_ref().map(|d| d.port) else {
                (self.log)("[네비] 자리를 열지 못함");
                return;
            };
            s.last = Some(p);
            drop(s);
            mine = Some((p, t));
            // 거의 동시에 켠 프로그램이 있었나: 서로 자리를 연 뒤 다시 본다
            std::thread::sleep(Duration::from_millis(400));
            o = self.before(mine, take);
        }
        if !self.want.load(Ordering::SeqCst) {
            return self.leave(None);
        }
        match o {
            Some(o) => {
                (self.log)(&format!("[네비] {} · {} · 쉰다", o.name, if o.sure { "배 위치를 읽고 있음" } else { "예전 판이라 읽는지 알 수 없음" }));
                self.leave(Some(o));
            }
            None => (self.log)(&format!("[네비] 여기서 읽는다 · 자리 {:?}", mine.map(|m| m.0))),
        }
    }
}

fn handle(mut s: TcpStream, hub: &NavHub, live: &AtomicBool) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut r = BufReader::new(s.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let mut origin = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("origin") {
                origin = v.trim().to_string();
            }
        }
    }
    let mut it = first.split_whitespace();
    let (method, path) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let path = path.split('?').next().unwrap_or("");
    // 공개 지도가 이 PC의 /api/nav 를 읽게 허락 (크롬의 로컬 네트워크 접근: 처음 한 번 허용 창이 뜰 수 있다)
    let cors = if NAV_ORIGINS.contains(&origin.as_str()) {
        format!(
            "Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Private-Network: true\r\nVary: Origin\r\n"
        )
    } else {
        String::new()
    };
    if method == "OPTIONS" {
        let h = format!(
            "HTTP/1.1 204 No Content\r\n{cors}Access-Control-Allow-Methods: GET\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Max-Age: 86400\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        return s.write_all(h.as_bytes());
    }
    if method != "GET" || path != "/api/nav" {
        return s.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    }
    s.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\n{cors}Connection: close\r\n\r\n")
            .as_bytes(),
    )?;
    s.set_nodelay(true)?;
    hub.viewers.fetch_add(1, Ordering::SeqCst);
    let _v = Viewer(&hub.viewers);
    let mut ver = u64::MAX;
    loop {
        let (v2, ships, towns) = hub.wait(ver, Duration::from_secs(15));
        if !live.load(Ordering::SeqCst) {
            return Ok(());
        }
        if v2 == ver {
            s.write_all(b": keep-alive\n\n")?; // 15초마다 연결 유지
        } else {
            ver = v2;
            s.write_all(
                {
                    let mut o = json!({ "ships": ships, "towns": towns });
                    if let Some((a, v)) = hub.app.lock().unwrap().clone() {
                        o["app"] = json!(a);
                        o["ver"] = json!(v);
                    }
                    if let Some((n, t)) = hub.turn.lock().unwrap().clone() {
                        o["prog"] = json!(n);
                        o["since"] = json!(t);
                    }
                    format!("data: {o}\n\n")
                }
                .as_bytes(),
            )?;
        }
        s.flush()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 웹 지도가 붙으면 1, 닫으면(보내기가 실패하면) 0 (1.2.1: 지도가 없으면 바다에서 천천히 읽음)
    #[test]
    fn counts_map_viewers() {
        use std::io::Read;
        let hub = Arc::new(NavHub::default());
        let port = start_server(hub.clone()).unwrap();
        let wait = |n: usize| {
            for _ in 0..100 {
                if hub.viewers() == n {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            false
        };
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"GET /api/nav HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut buf = [0u8; 256];
        let _ = c.read(&mut buf).unwrap();
        assert!(wait(1), "지도 연결을 못 셈");
        drop(c);
        // 닫힌 연결은 다음 보내기에서 끊긴다 (좌표가 바뀔 때마다 보냄)
        for i in 0..50 {
            hub.update(1, "a", i, i, 0.0, None, None);
            if hub.viewers() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(wait(0), "닫힌 지도를 계속 셈");
    }

    /// 3.53: 웹이 구버전 안내를 띄울지 정하도록 보내는 값마다 이름·버전이 붙는다
    #[test]
    fn sends_app_version() {
        use std::io::Read;
        let hub = Arc::new(NavHub::default());
        hub.set_app("감지기", "3.53");
        let port = start_server(hub.clone()).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"GET /api/nav HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut got = Vec::new();
        let mut buf = [0u8; 512];
        while !String::from_utf8_lossy(&got).contains("data: ") {
            let n = c.read(&mut buf).unwrap();
            assert!(n > 0);
            got.extend_from_slice(&buf[..n]);
        }
        while !String::from_utf8_lossy(&got).contains("\n\n{") && !String::from_utf8_lossy(&got).ends_with("\n\n") {
            let n = c.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
        }
        let s = String::from_utf8_lossy(&got);
        assert!(s.contains("\"app\":\"감지기\"") && s.contains("\"ver\":\"3.53\""), "{s}");
    }

    fn turn(name: &str, base: u16) -> Arc<Turn> {
        let hub = Arc::new(NavHub::default());
        hub.set_app("모험냥이", "9");
        Arc::new(Turn { hub, name: name.into(), log: |_| (), base, want: AtomicBool::new(false), busy: AtomicBool::new(false), seat: Default::default() })
    }

    fn settle(l: &[&Arc<Turn>]) {
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(20));
            if l.iter().all(|t| !t.busy()) {
                return;
            }
        }
        panic!("끝나지 않음");
    }

    /// 먼저 켠 쪽만 읽고, 끄면 아무도 저절로 이어받지 않으며, 새로고침을 누른 쪽이 읽는다
    #[test]
    fn first_one_reads() {
        let (a, b, c) = (turn("가", 39100), turn("나", 39100), turn("다", 39100));
        a.set(true);
        settle(&[&a]);
        b.set(true);
        c.set(true);
        settle(&[&b, &c]);
        assert!(a.reads() && !b.reads() && !c.reads());
        assert!(b.other().as_deref() == Some("가") && c.other().as_deref() == Some("가") && b.port() == a.port());
        // 읽는 쪽이나 쉬는 쪽이 새로고침을 눌러도 그대로
        a.refresh();
        b.refresh();
        settle(&[&a, &b]);
        assert!(a.reads() && !b.reads());
        // 끄면 자리가 닫히고, 나머지는 그대로 쉰다
        let p = a.port();
        a.set(false);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!a.reads() && reading_at(p).is_none());
        assert!(!b.reads() && !c.reads() && b.other().as_deref() == Some("가"));
        c.refresh();
        settle(&[&c]);
        assert!(c.reads() && c.other().is_none());
        b.refresh();
        a.set(true);
        settle(&[&a, &b]);
        assert!(!a.reads() && !b.reads() && a.other().as_deref() == Some("다"));
    }

    /// 거의 동시에 켜도 꼭 하나만 읽는다
    #[test]
    fn together_only_one() {
        for round in 0..12u64 {
            let l = [turn("가", 39200), turn("나", 39200), turn("다", 39200)];
            for (i, t) in l.iter().enumerate() {
                let t = t.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(i as u64 * round * 7));
                    t.set(true);
                });
            }
            std::thread::sleep(Duration::from_millis(round * 14 + 30));
            settle(&[&l[0], &l[1], &l[2]]);
            assert_eq!(l.iter().filter(|t| t.reads()).count(), 1, "{round}번째");
            assert_eq!(l.iter().filter(|t| t.other().is_some()).count(), 2);
            l.iter().for_each(|t| t.set(false));
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// 예전 판: 시세 모듈·감지기는 읽는 것으로, 스스로 쉬는 모험 모듈은 없는 것으로 본다
    #[test]
    fn older_programs() {
        for (app, says) in [("감지기", Some("감지기")), ("모험냥이", None)] {
            let old = Arc::new(NavHub::default());
            old.set_app(app, "1.1.6");
            let d = open_door(old.clone(), 39300, None).unwrap();
            let t = turn("가", 39300);
            t.set(true);
            settle(&[&t]);
            assert_eq!(t.other().as_deref(), says, "{app}");
            assert_eq!(t.reads(), says.is_none(), "{app}");
            t.set(false);
            d.close(&old);
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// 예전 시세 모듈: 바다에서 읽는 것이 보이면 쉬고, 안 보이면 물어본 뒤 「여기서 읽기」로 읽는다
    #[test]
    fn older_price_module() {
        let now = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64();
        let old = Arc::new(NavHub::default());
        old.set_app("모듈", "1.5.0");
        let d = open_door(old.clone(), 39500, None).unwrap();
        let t = turn("가", 39500);
        // 꺼 두었거나 항구에 있다: 저절로는 읽지 않고 알 수 없다고 한다
        t.set(true);
        settle(&[&t]);
        assert!(!t.reads() && t.unsure() && t.other().as_deref() == Some("시세 모듈"));
        t.refresh();
        settle(&[&t]);
        assert!(!t.reads() && t.unsure());
        // 끄기 전에 적은 오래된 배는 읽는 것이 아니다
        old.update(1, "", 5, 5, now() - 60.0, None, None);
        t.refresh();
        settle(&[&t]);
        assert!(!t.reads() && t.unsure());
        t.take();
        settle(&[&t]);
        assert!(t.reads() && !t.unsure() && t.other().is_none() && t.port() != 39500);
        // 읽는 중에 새로고침을 눌러도 그대로. 그쪽이 바다에서 읽기 시작했으면 쉰다
        t.refresh();
        settle(&[&t]);
        assert!(t.reads());
        old.update(1, "", 5, 5, now(), None, None);
        t.refresh();
        settle(&[&t]);
        assert!(!t.reads() && !t.unsure() && t.port() == 39500);
        // 읽고 있는 것이 보이면 「여기서 읽기」로도 뺏지 않는다
        t.take();
        settle(&[&t]);
        assert!(!t.reads());
        t.set(false);
        d.close(&old);
    }

    /// 켜자마자 끄고 다시 켜는 것
    #[test]
    fn quick_flips() {
        let t = turn("가", 39400);
        for _ in 0..5 {
            t.set(true);
            std::thread::sleep(Duration::from_millis(30));
            t.set(false);
        }
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!t.reads() && t.seat.lock().unwrap().door.is_none());
        t.set(true);
        settle(&[&t]);
        std::thread::sleep(Duration::from_millis(300));
        settle(&[&t]);
        assert!(t.reads());
    }

    #[test]
    fn towns_ride_along_with_ships() {
        let hub = NavHub::default();
        hub.set_town(7, "아이", "리스본", 100.0);
        let (v1, ships, towns) = hub.wait(u64::MAX, Duration::from_millis(1));
        assert!(ships.is_empty());
        assert_eq!(
            towns,
            vec![json!({"id": 7, "char": "아이", "city": "리스본", "at": 100.0})]
        );
        // 같은 도시로 다시 들어와도 새 판 (시각이 바뀐다)
        hub.set_town(7, "아이", "리스본", 200.0);
        let (v2, _, towns) = hub.wait(v1, Duration::from_millis(1));
        assert!(v2 != v1 && towns[0]["at"] == json!(200.0));
        hub.drop_town(7);
        let (v3, _, towns) = hub.wait(v2, Duration::from_millis(1));
        assert!(v3 != v2 && towns.is_empty());
    }
}
