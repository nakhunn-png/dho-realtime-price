//! Firebase Realtime Database로 시세를 올린다 (Python `cloud.py` 의 Rust 판). 인터넷 연결은 Windows 내장 WinHTTP.
//!
//! 로그인: 익명 로그인(Identity Toolkit REST). 토큰은 data/fb_auth.json 에 저장해 다시 쓴다.
//! DB 구조 (웹과 같음):
//!   /servers/{서버}/cities/{도시}/seen          = 초
//!   /servers/{서버}/cities/{도시}/prices/{품목}/sell = {price, pct, at, by(등록한 캐릭터)}
//!   /log/{서버}/{시각키}                          = {at, by, city, good, pct|tier, price}  (관리자만 읽음)
//!   /servers/{서버}/cities/{도시}/news           = [{text, at}, ...]
//!   /addr/{접속 주소}/{PC 번호}                   = {server, at}
//!   /me/{PC 번호}                                 = 이 PC의 지금 캐릭터
//! 키에 쓸 수 없는 글자(. $ # [ ] / %)는 %XX 로 바꾼다.
use serde_json::{Map, Value, json};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const UA: &str = "DHO-realtime-price-A/0.2";

pub fn fkey(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if ".$#[]/%".contains(c) {
            out.push_str(&format!("%{:02X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// 등록 기록 키: 시각(ms) 순으로 정렬되고 겹치지 않게
pub fn log_key() -> String {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let seq = (SEQ.fetch_add(1, Ordering::SeqCst) + 1) % 1000;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(ms);
    format!("{ms:013}{seq:03}{:03}", h.finish() % 1000)
}

// ------------------------------------------------------------------ HTTPS (WinHTTP)
#[derive(Debug)]
pub struct HttpError {
    /// HTTP 상태 번호 (연결 실패는 0)
    pub code: u16,
    pub msg: String,
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.code > 0 {
            write!(f, "HTTP Error {}: {}", self.code, self.msg)
        } else {
            write!(f, "{}", self.msg)
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// https 요청 하나. body: (Content-Type, 내용)
pub fn http(method: &str, url: &str, body: Option<(&str, Vec<u8>)>) -> Result<Vec<u8>, HttpError> {
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::PCWSTR;
    let err = |msg: String| HttpError { code: 0, msg };
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| err(format!("https 주소가 아님: {url}")))?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    struct H(*mut c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    unsafe {
        let ua = wide(UA);
        let ses = H(WinHttpOpen(
            PCWSTR(ua.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if ses.0.is_null() {
            return Err(err(format!(
                "인터넷 연결을 열지 못함: {}",
                windows::core::Error::from_win32()
            )));
        }
        let _ = WinHttpSetTimeouts(ses.0, 15000, 15000, 15000, 15000);
        let hw = wide(host);
        let con = H(WinHttpConnect(
            ses.0,
            PCWSTR(hw.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ));
        if con.0.is_null() {
            return Err(err(format!(
                "{host} 에 연결하지 못함: {}",
                windows::core::Error::from_win32()
            )));
        }
        let (mw, pw) = (wide(method), wide(path));
        let req = H(WinHttpOpenRequest(
            con.0,
            PCWSTR(mw.as_ptr()),
            PCWSTR(pw.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return Err(err(format!(
                "요청을 만들지 못함: {}",
                windows::core::Error::from_win32()
            )));
        }
        let (hdr, data) = match &body {
            Some((ct, b)) => (format!("Content-Type: {ct}\r\n"), b.as_slice()),
            None => (String::new(), &[][..]),
        };
        let hdr_w: Vec<u16> = hdr.encode_utf16().collect();
        WinHttpSendRequest(
            req.0,
            if hdr_w.is_empty() { None } else { Some(&hdr_w) },
            if data.is_empty() {
                None
            } else {
                Some(data.as_ptr() as *const c_void)
            },
            data.len() as u32,
            data.len() as u32,
            0,
        )
        .map_err(|e| err(format!("보내지 못함: {e}")))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut())
            .map_err(|e| err(format!("응답이 없음: {e}")))?;
        let mut code: u32 = 0;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut u32 as *mut c_void),
            &mut len,
            std::ptr::null_mut(),
        );
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req.0, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut got = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, avail, &mut got).is_err()
                || got == 0
            {
                break;
            }
            out.extend_from_slice(&buf[..got as usize]);
        }
        if !(200..300).contains(&code) {
            let reason = String::from_utf8_lossy(&out)
                .chars()
                .take(200)
                .collect::<String>();
            return Err(HttpError {
                code: code as u16,
                msg: reason,
            });
        }
        Ok(out)
    }
}

fn req_json(method: &str, url: &str, data: Option<&Value>) -> Result<Value, HttpError> {
    let body = data.map(|d| {
        (
            "application/json; charset=utf-8",
            serde_json::to_vec(d).unwrap_or_default(),
        )
    });
    let b = http(method, url, body)?;
    Ok(serde_json::from_slice(&b).unwrap_or(Value::Null))
}

fn req_form(url: &str, form: &[(&str, &str)]) -> Result<Value, HttpError> {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    };
    let body = form
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&");
    let b = http(
        "POST",
        url,
        Some(("application/x-www-form-urlencoded", body.into_bytes())),
    )?;
    Ok(serde_json::from_slice(&b).unwrap_or(Value::Null))
}

// ------------------------------------------------------------------ 올리기
struct Auth {
    token: Option<String>,
    exp: f64,
    refresh: Option<String>,
}

/// 올리기가 실패로 바뀐 횟수 (감지기 3.46: 늘 때마다 HUD '잠시 뒤 다시 보냅니다'. 모듈은 로그 글자로 따로 띄움)
pub static FAILS: AtomicU32 = AtomicU32::new(0);

pub struct Cloud {
    key: String,
    db: String,
    auth_path: PathBuf,
    auth: Mutex<Auth>,
    tx: Mutex<Sender<Map<String, Value>>>,
    /// 원래 DB(A)면 true. 복제 DB 실패는 HUD 실패 횟수(FAILS)에 넣지 않는다
    primary: bool,
    /// 복제 DB (2026-12-05): 원래 DB에 올리는 것을 똑같이 받는다. 저마다 로그인·스레드·다시 보내기가 따로라 하나가 느려도 다른 곳을 막지 않는다
    mirrors: Mutex<Vec<Arc<Cloud>>>,
}

/// 복제 DB 목록을 새로 받아 오는 곳 (실행 파일 안의 목록보다 이쪽이 우선. 사이트만 고치면 감지기·모듈을 다시 만들 필요 없음)
const SITE_CONFIG: &str = "https://real-time-dho.web.app/config.js";

fn now() -> f64 {
    crate::collector::now()
}

impl Cloud {
    /// 올릴 내용을 모아 백그라운드에서 PATCH 한다. 실패하면 모아 두었다가 다시 보낸다.
    pub fn start(api_key: &str, db_url: &str, auth_path: PathBuf) -> Arc<Cloud> {
        let c = Self::start_one(api_key, db_url, auth_path, true);
        // 복제 DB: 실행 파일 안의 config.js 목록으로 바로 시작하고, 사이트의 config.js 를 받으면 그 목록으로 바꾼다
        if let Some(list) = crate::config::read_config().and_then(|c| c.mirrors) {
            c.set_mirrors(&list);
        }
        let c2 = c.clone();
        std::thread::spawn(move || {
            for wait in [0u64, 60, 300] {
                std::thread::sleep(Duration::from_secs(wait));
                if let Ok(b) = http("GET", SITE_CONFIG, None) {
                    if let Some(list) = crate::config::parse_config(&String::from_utf8_lossy(&b)).and_then(|c| c.mirrors) {
                        c2.set_mirrors(&list);
                    }
                    return;
                }
            }
        });
        c
    }

    /// 복제 DB 목록을 바꾼다. 이미 있는 것(같은 DB 주소)은 그대로 둔다
    fn set_mirrors(&self, list: &[(String, String)]) {
        let mut ms = self.mirrors.lock().unwrap();
        let keep: Vec<Arc<Cloud>> = list
            .iter()
            .filter(|(_, u)| u.trim_end_matches('/') != self.db)
            .map(|(k, u)| {
                let u = u.trim_end_matches('/');
                ms.iter().find(|m| m.db == u).cloned().unwrap_or_else(|| {
                    // 로그인 정보는 DB마다 따로: fb_auth.json 옆에 fb_auth_<DB 이름>.json
                    let name = u.trim_start_matches("https://").split('.').next().unwrap_or("m").to_string();
                    let ap = self.auth_path.with_file_name(format!("fb_auth_{name}.json"));
                    Self::start_one(k, u, ap, false)
                })
            })
            .collect();
        if keep.len() != ms.len() || keep.iter().zip(ms.iter()).any(|(a, b)| a.db != b.db) {
            println!("[클라우드] 복제 DB {}곳에도 올립니다", keep.len());
        }
        *ms = keep; // 빠진 것은 더 받지 않는다 (스레드는 남지만 보낼 것이 없어 기다리기만 함)
    }

    fn start_one(api_key: &str, db_url: &str, auth_path: PathBuf, primary: bool) -> Arc<Cloud> {
        let refresh = std::fs::read(&auth_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| {
                v.get("refreshToken")
                    .and_then(|r| r.as_str())
                    .map(String::from)
            });
        let (tx, rx) = channel();
        let c = Arc::new(Cloud {
            key: api_key.to_string(),
            db: db_url.trim_end_matches('/').to_string(),
            auth_path,
            auth: Mutex::new(Auth {
                token: None,
                exp: 0.0,
                refresh,
            }),
            tx: Mutex::new(tx),
            primary,
            mirrors: Mutex::new(Vec::new()),
        });
        let c2 = c.clone();
        std::thread::spawn(move || c2.run(rx));
        c
    }

    fn drop_token(&self) {
        self.auth.lock().unwrap().token = None;
    }

    fn token(&self) -> Result<String, HttpError> {
        let mut a = self.auth.lock().unwrap();
        if let Some(t) = &a.token {
            if now() < a.exp - 120.0 {
                return Ok(t.clone());
            }
        }
        if let Some(rf) = a.refresh.clone() {
            match req_form(
                &format!(
                    "https://securetoken.googleapis.com/v1/token?key={}",
                    self.key
                ),
                &[("grant_type", "refresh_token"), ("refresh_token", &rf)],
            ) {
                Ok(r) if r["id_token"].is_string() => {
                    a.token = r["id_token"].as_str().map(String::from);
                    a.refresh = r["refresh_token"].as_str().map(String::from).or(Some(rf));
                    a.exp = now()
                        + r["expires_in"]
                            .as_str()
                            .and_then(|s| s.parse().ok())
                            .unwrap_or(3600.0);
                    self.save(&a);
                    return Ok(a.token.clone().unwrap());
                }
                Ok(r) => println!("[클라우드] 토큰 갱신 실패, 새로 로그인: {r}"),
                Err(e) => println!("[클라우드] 토큰 갱신 실패, 새로 로그인: {e}"),
            }
        }
        let r = req_json(
            "POST",
            &format!(
                "https://identitytoolkit.googleapis.com/v1/accounts:signUp?key={}",
                self.key
            ),
            Some(&json!({"returnSecureToken": true})),
        )?;
        let tok = r["idToken"].as_str().ok_or_else(|| HttpError {
            code: 0,
            msg: format!("로그인 응답이 이상함: {r}"),
        })?;
        a.token = Some(tok.to_string());
        a.refresh = r["refreshToken"].as_str().map(String::from);
        a.exp = now()
            + r["expiresIn"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(3600.0);
        self.save(&a);
        Ok(tok.to_string())
    }

    fn save(&self, a: &Auth) {
        if let Some(d) = self.auth_path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(
            &self.auth_path,
            json!({"refreshToken": a.refresh}).to_string(),
        );
    }

    /// 공유 서버에서 읽는다 (DB 맨 위 기준 경로)
    pub fn get(&self, path: &str) -> Result<Value, HttpError> {
        let tok = self.token()?;
        req_json("GET", &format!("{}/{path}.json?auth={tok}", self.db), None)
    }

    /// DB 맨 위 기준 경로 → 값 묶음을 올릴 줄에 넣는다
    pub fn put(&self, item: Map<String, Value>) {
        for m in self.mirrors.lock().unwrap().iter() {
            let _ = m.tx.lock().unwrap().send(item.clone());
        }
        let _ = self.tx.lock().unwrap().send(item);
    }

    /// updates: {"seen": 1, "prices/후추/sell": {...}, "news": [...]} (도시 기준 상대 경로), extra: DB 맨 위 기준 경로 (등록 기록 log/...)
    /// '인근 도시 시세'는 sell_near_fields 로 칸마다 따로 써서, 직접 본 가격(price·ppct)을 지우지 않는다
    pub fn push(
        &self,
        server: &str,
        city: &str,
        updates: Map<String, Value>,
        extra: Map<String, Value>,
    ) {
        let base = format!("servers/{}/cities/{}", fkey(server), fkey(city));
        let mut item: Map<String, Value> = updates
            .into_iter()
            .map(|(k, v)| (format!("{base}/{k}"), v))
            .collect();
        item.extend(extra);
        self.put(item);
    }

    /// 그 도시에서 직접 본 가격만 넣는 칸 prices/{품목}/own (2026-12-29 사용자). 인근 시세는 이 칸을 쓰지 않으므로,
    /// 옛 버전이 올린 인근 시세도 여기 적힌 가격은 덮지 못한다. rec: sell 에 쓰는 것과 같은 값. 가격이 없거나 인근 시세면 None
    pub fn own_field(good: &str, rec: &Map<String, Value>) -> Option<(String, Value)> {
        (rec.get("price").is_some_and(|p| p.is_i64()) && !rec.contains_key("near")).then(|| (format!("prices/{}/own", fkey(good)), Value::Object(rec.clone())))
    }

    /// 인근 도시 시세 한 줄을 올릴 칸들 (도시 기준 상대 경로 prices/{품목}/sell/{칸}).
    /// sell 을 통째로 바꾸지 않고 pct·at·by·near·tr·col 만 바꾼다 → 그 도시에서 직접 본 price·ppct 는 남는다.
    /// 웹·모듈은 ppct == pct 일 때만 가격을 보여 준다 (2026-12-12 사용자: %가 같으면 가격을 놔두자).
    /// price: 이 PC가 같은 %로 직접 본 가격을 기억하면 그 가격(그때는 ppct 도 같이 쓴다)
    pub fn sell_near_fields(good: &str, pct: i64, arrow: Option<(&str, &str)>, at: i64, by: &str, price: Option<i64>) -> Map<String, Value> {
        let base = format!("prices/{}/sell", fkey(good));
        let mut m = Map::new();
        let mut put = |k: &str, v: Value| {
            m.insert(format!("{base}/{k}"), v);
        };
        put("pct", json!(pct));
        put("tier", Value::Null); // 전에 '염가' 같은 시세 단어였으면 지운다
        put("at", json!(at));
        put("by", json!(by));
        put("near", json!(true));
        match arrow {
            Some((tr, col)) => {
                put("tr", json!(tr));
                put("col", json!(col));
            }
            None => {
                put("tr", Value::Null);
                put("col", Value::Null);
            }
        }
        if let Some(p) = price {
            put("price", json!(p));
            put("ppct", json!(pct));
        }
        m
    }

    fn patch(&self, tok: &str, body: &Map<String, Value>) -> Result<Value, HttpError> {
        req_json(
            "PATCH",
            &format!("{}/.json?auth={tok}", self.db),
            Some(&Value::Object(body.clone())),
        )
    }

    fn run(&self, rx: Receiver<Map<String, Value>>) {
        let mut pending: Map<String, Value> = Map::new();
        let mut ok: Option<bool> = None;
        loop {
            let got = if pending.is_empty() {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                rx.recv_timeout(Duration::from_secs(5))
            };
            match got {
                Ok(item) => {
                    merge_pending(&mut pending, item);
                    while let Ok(more) = rx.try_recv() {
                        merge_pending(&mut pending, more); // 한꺼번에 묶어서 한 번에 보냄
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if pending.is_empty() {
                continue;
            }
            let res = self
                .token()
                .and_then(|tok| match self.patch(&tok, &pending) {
                    Err(e) if matches!(e.code, 400 | 401 | 403) => {
                        // 규칙에 막힌 항목이 하나 있으면 묶음 전체가 거절된다 → 토큰을 새로 받아 하나씩 보내고, 막힌 것만 버린다
                        self.drop_token();
                        let tok = self.token()?;
                        for (k, v) in &pending {
                            let mut one = Map::new();
                            one.insert(k.clone(), v.clone());
                            match self.patch(&tok, &one) {
                                Err(e2) if matches!(e2.code, 400 | 401 | 403) => {
                                    println!("[클라우드] 공유 서버 규칙에 막혀 건너뜀: {k}")
                                }
                                Err(e2) => return Err(e2),
                                Ok(_) => {}
                            }
                        }
                        Ok(Value::Null)
                    }
                    r => r,
                });
            match res {
                Ok(_) => {
                    if ok != Some(true) {
                        if self.primary {
                            println!("[클라우드] 연결됨 — 시세를 공유 서버에 올립니다");
                        } else {
                            println!("[클라우드] 복제 DB 연결됨: {}", self.db);
                        }
                    }
                    ok = Some(true);
                    pending.clear();
                }
                Err(e) => {
                    if ok != Some(false) {
                        if self.primary {
                            println!("[클라우드] 올리기 실패 (나중에 다시 시도): {e}");
                            FAILS.fetch_add(1, Ordering::Relaxed);
                        } else {
                            println!("[클라우드] 복제 DB 올리기 실패 (나중에 다시 시도) {}: {e}", self.db);
                        }
                    }
                    ok = Some(false);
                    if e.code == 401 {
                        self.drop_token();
                    }
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
        }
    }
}

/// 도시 상태 최초 수집 시각을 news 옆 nf/{대사} 에 칸마다 둔다 (감지기 3.53·모듈 1.4.6, 2026-12-14 사용자).
/// 구버전은 news 목록을 통째로 덮어써 first 를 지우지만 nf 는 모르므로 남는다. 웹은 news 항목에 first 가 없으면 nf 를 본다
pub fn news_first_fields(list: &[Value]) -> Map<String, Value> {
    let mut m = Map::new();
    for n in list {
        if let (Some(text), Some(first)) = (n["text"].as_str(), n["first"].as_i64()) {
            m.insert(format!("nf/{}", fkey(text)), json!(first));
        }
    }
    m
}

/// DB 의 news 값(배열 또는 칸 번호 객체) → 목록
pub fn news_list(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.into_iter().filter(|x| x.is_object()).collect(),
        Value::Object(o) => o.into_iter().map(|x| x.1).filter(|x| x.is_object()).collect(),
        _ => vec![],
    }
}

/// 새 대사를 news 목록에 넣는다 (감지기·모듈 같이 씀, 2026-12-20 사용자).
/// 대사는 정식 문장이라 글자가 같으면 같은 소식: 시각만 새로 하고 맨 위로. 맨 위 소식이 다시 수집된 것이면 처음 수집한 시각(first)·사람(by1·v1)을 이어 가고,
/// 다른 소식 뒤에 다시 나온 것이면 새로 시작한다. by·v = 마지막으로 올린 캐릭터와 프로그램 버전 (웹 관리자 모드에 보임).
/// list 는 공유 서버의 지금 목록이어야 한다: 자기 목록만 보면 남이 먼저 수집한 시각이 지워져 '최초수집'이 안 뜬다
pub fn merge_news(list: &mut Vec<Value>, texts: &[String], t: i64, by: &str, ver: &str, ttl: i64, keep: usize) {
    let at_of = |n: &Value| n["at"].as_i64().unwrap_or(0);
    list.retain(|n| t - at_of(n) < ttl);
    list.sort_by_key(|n| -at_of(n));
    for s in texts {
        let top = list.first().filter(|n| n["text"].as_str() == Some(s)).cloned();
        let mut rec = Map::new();
        rec.insert("text".into(), json!(s));
        rec.insert("at".into(), json!(t));
        match &top {
            Some(o) => {
                rec.insert("first".into(), json!(o["first"].as_i64().or(o["at"].as_i64()).unwrap_or(t)));
                for k in ["by1", "v1"] {
                    if o[k].is_string() {
                        rec.insert(k.into(), o[k].clone());
                    }
                }
            }
            None => {
                rec.insert("first".into(), json!(t));
            }
        }
        if !by.is_empty() {
            rec.insert("by".into(), json!(by));
            rec.insert("v".into(), json!(ver));
            if top.is_none() {
                rec.insert("by1".into(), json!(by));
                rec.insert("v1".into(), json!(ver));
            }
        }
        list.retain(|n| n["text"].as_str() != Some(s));
        list.insert(0, Value::Object(rec));
    }
    list.truncate(keep);
}

/// 내가 방금(sec 초 안) 올린 맨 위 소식뿐이면 다시 올리지 않는다
pub fn news_known(list: &[Value], texts: &[String], t: i64, sec: i64) -> bool {
    list.first().is_some_and(|f| t - f["at"].as_i64().unwrap_or(0) < sec && texts.iter().all(|s| f["text"].as_str() == Some(s)))
}

/// 올릴 묶음에 새 값들을 더한다. Firebase 는 한 번의 PATCH 안에 'a/b' 와 'a/b/c' 처럼 겹치는 경로가 있으면 통째로 거절하므로,
/// 나중 값이 이기게 합친다: 새 경로가 묶음의 경로를 품으면 그 아래 것들을 지우고, 묶음의 경로 안에 들어가면 그 값 속에 써 넣는다.
/// (2026-12-12 인근 시세를 칸마다 따로 쓰면서 생김: 직접 본 'prices/X/sell' 과 인근 'prices/X/sell/pct' 가 한 묶음에 들어갈 수 있다)
pub fn merge_pending(pending: &mut Map<String, Value>, item: Map<String, Value>) {
    for (k, v) in item {
        let under = |p: &str, q: &str| q.len() > p.len() && q.starts_with(p) && q.as_bytes()[p.len()] == b'/';
        pending.retain(|p, _| !under(&k, p)); // 새 값이 통째로 덮는 아래 경로
        let parent = pending.keys().find(|p| under(p, &k)).cloned();
        match parent {
            Some(p) => {
                // 묶음에 이미 있는 큰 값 속 칸 하나를 고친다 (null 이면 그 칸을 지움)
                let rest: Vec<&str> = k[p.len() + 1..].split('/').collect();
                set_in(pending.get_mut(&p).unwrap(), &rest, v);
            }
            None => {
                pending.insert(k, v);
            }
        }
    }
}

fn set_in(cur: &mut Value, segs: &[&str], v: Value) {
    if !cur.is_object() {
        *cur = Value::Object(Map::new());
    }
    let o = cur.as_object_mut().unwrap();
    match segs {
        [last] => {
            if v.is_null() {
                o.remove(*last);
            } else {
                o.insert(last.to_string(), v);
            }
        }
        [first, rest @ ..] => set_in(o.entry(first.to_string()).or_insert(Value::Null), rest, v),
        [] => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_never_touches_own() {
        let rec = json!({"pct": 120, "price": 45700, "ppct": 120, "at": 1, "by": "a"}).as_object().unwrap().clone();
        let (k, v) = Cloud::own_field("X", &rec).unwrap();
        assert_eq!(k, "prices/X/own");
        let mut p = Map::new();
        merge_pending(&mut p, [("prices/X/sell".to_string(), Value::Object(rec.clone())), (k, v.clone())].into_iter().collect());
        merge_pending(&mut p, Cloud::sell_near_fields("X", 95, None, 2, "b", None));
        assert_eq!(p["prices/X/own"], v); // 가격 칸은 그대로
        assert_eq!(p["prices/X/sell"]["pct"], json!(95));
        // 가격이 없거나 인근 시세면 가격 칸에 쓰지 않는다
        assert!(Cloud::own_field("X", json!({"pct": 95, "at": 2, "by": "b"}).as_object().unwrap()).is_none());
        assert!(Cloud::own_field("X", json!({"pct": 95, "price": 1, "near": true, "at": 2, "by": "b"}).as_object().unwrap()).is_none());
    }

    #[test]
    fn merge_overlapping_paths() {
        let mut p = Map::new();
        // 직접 본 값 → 그 위에 인근 값 칸들: 큰 값 속으로 들어가고 가격은 남는다
        merge_pending(&mut p, json!({"s/c/prices/X/sell": {"pct": 120, "price": 45700, "ppct": 120, "tr": "down", "at": 1, "by": "a"}}).as_object().unwrap().clone());
        merge_pending(&mut p, Cloud::sell_near_fields("X", 120, None, 2, "b", None).into_iter().map(|(k, v)| (format!("s/c/{k}"), v)).collect());
        assert_eq!(p.len(), 1);
        let s = &p["s/c/prices/X/sell"];
        assert_eq!((s["pct"].clone(), s["price"].clone(), s["ppct"].clone(), s["by"].clone(), s["near"].clone()), (json!(120), json!(45700), json!(120), json!("b"), json!(true)));
        assert!(s.get("tr").is_none());
        // 인근 칸들 → 그 뒤 직접 본 값이 통째로 덮는다
        let mut q = Map::new();
        merge_pending(&mut q, Cloud::sell_near_fields("X", 110, Some(("up", "#d17821")), 1, "b", None).into_iter().map(|(k, v)| (format!("s/c/{k}"), v)).collect());
        merge_pending(&mut q, json!({"s/c/prices/X/sell": {"pct": 120, "price": 45700, "ppct": 120, "at": 2, "by": "a"}}).as_object().unwrap().clone());
        assert_eq!(q.len(), 1);
        assert_eq!(q["s/c/prices/X/sell"]["price"], json!(45700));
        // 이름이 앞부분만 같은 다른 품목은 건드리지 않는다
        merge_pending(&mut q, json!({"s/c/prices/X2/sell": {"pct": 90}}).as_object().unwrap().clone());
        assert_eq!(q.len(), 2);
    }

    #[test]
    fn keys() {
        assert_eq!(fkey("a.b/c%d"), "a%2Eb%2Fc%25d");
        assert_eq!(fkey("후추"), "후추");
        let k = log_key();
        assert_eq!(k.len(), 19);
        assert!(k.chars().all(|c| c.is_ascii_digit()));
    }
}

#[cfg(test)]
mod net_tests {
    /// 인터넷 확인: 공개 지도의 config.js 를 읽기만 한다 (cargo test -- --ignored)
    #[test]
    #[ignore]
    fn fetch_public() {
        let b = super::http("GET", "https://real-time-dho.web.app/config.js", None).unwrap();
        assert!(String::from_utf8_lossy(&b).contains("databaseURL"));
        let e = super::http(
            "GET",
            "https://real-time-dho.web.app/no-such-file-xyz.js",
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, 404);
    }
}

#[cfg(test)]
mod mirror_tests {
    /// 진짜 올리기: 시험 서버 도시 하나의 seen 을 A~E 모두에 올리고 공개 주소로 다시 읽는다 (cargo test -- --ignored mirror)
    #[test]
    #[ignore]
    fn mirror_upload() {
        let cfg = crate::config::read_config().unwrap();
        let auth = std::env::temp_dir().join("dho_mirror_test").join("fb_auth.json");
        let c = super::Cloud::start(&cfg.api_key, &cfg.database_url, auth);
        let t = (crate::collector::now() as u64).to_string();
        let mut up = serde_json::Map::new();
        up.insert("seen".into(), serde_json::json!(t.parse::<u64>().unwrap()));
        c.push("시험", "복제시험", up, serde_json::Map::new());
        std::thread::sleep(std::time::Duration::from_secs(8));
        let mut dbs = vec![cfg.database_url.clone()];
        dbs.extend(cfg.mirrors.unwrap().into_iter().map(|(_, u)| u));
        for db in dbs {
            let url = format!("{db}/servers/{}/cities/{}/seen.json", super::fkey("시험"), super::fkey("복제시험"));
            let url = url.replace("시험", "%EC%8B%9C%ED%97%98").replace("복제%EC%8B%9C%ED%97%98", "%EB%B3%B5%EC%A0%9C%EC%8B%9C%ED%97%98");
            let b = super::http("GET", &url, None).unwrap();
            println!("{db} → {}", String::from_utf8_lossy(&b));
            assert_eq!(String::from_utf8_lossy(&b).trim(), t);
        }
    }
}
