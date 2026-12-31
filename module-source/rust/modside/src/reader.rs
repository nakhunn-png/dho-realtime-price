//! 화면 한 장 → 교역 창·도시 읽기. 감지기(gamji/collector.rs)의 규칙을 시세 업로드에 필요한 만큼만 옮겼다.
//!
//! - 교역 창이 보이면 4줄을 읽고, 연속 2번 같은 값만 인정한다 (감지기와 같음)
//! - 매각 창·시세 창만. 구입 창은 버린다. 길드 개척도시는 수집하지 않는다
//! - 교역 창이 없을 때 1.5초마다 왼쪽 위 지명을 읽어 도시를 안다
//! - 같은 값은 다시 알리지 않는다. 창을 계속 열어 두면 60초마다 보이는 값을 다시 알린다
//!
//! - 0.9.0 (2026-11-22 사용자 "인근 시세도 올려야지"): 시세 창에서 품목을 누르면 오른쪽 '인근 도시 시세' 5줄도 읽는다 (감지기와 같은 규칙:
//!   지금 도시·길드 개척도시는 빼고, 연속 2번 같은 값만, 가격 없이 %만). 지금 도시를 몰라도 인근 시세는 올릴 수 있다
//!
//! - 0.10.0 (2026-11-23 사용자 "교역소 대사, 남만무역 그래프 + 몇 틱 HUD, 방식은 exe 와 같아"): 감지기 collector.rs 의
//!   `news_step`(3초마다 채팅창의 교역소 주인·도제 대사, 대사별 보이는 횟수가 늘었을 때만)과
//!   `nanban_step`(무역 상인 '남만무역정보' 창: 도시 상태 + 고른 도시·분류의 점 11개, 자리 잡은 화면만 — nb.rs)을 옮겼다.
//!   남만 창이 열려 있으면 그 자리만 빠르게 읽는다 (교역 창 읽기 건너뜀). `tick` = 틱 HUD 자리 (캡처 좌표, 마지막 점 높이)
//!
//! 지금 범위 밖 (감지기에만 있음): 목록에 없는 도시, 캐릭터 별, 네비.
use recog::nbtrack::{NbSeen, NbTrack};
use recog::nanban::{KIND_ROW0, X_KIND_ROW0, NanbanReader, NanbanScreen, POINTS, WIN_W, X_WIN_W, tick_y, xian_tick_y};
use recog::text::is_guild_city;
use recog::{Pct, Recognizer, Rgb, TradeScreen};
use serde_json::{Value, json};
use std::collections::HashMap;

/// 교역소 대사를 읽는 간격 (감지기와 같음)
pub const NEWS_EVERY: f64 = 3.0;

pub const CITY_EVERY: f64 = 1.5;
pub const CITY_FAST: f64 = 0.45;
/// 1.0.8: 지명 칸이 이만큼 연속 비면 (1.5초 간격 → 약 3초) 바다로 보고 HUD 를 숨긴다
pub const BLANK_N: u32 = 2;
pub const RESEND_SEC: f64 = 60.0;

/// 시세 창 '인근 도시 시세' 한 줄 (가격 없이 %)
#[derive(Clone, Debug, PartialEq)]
pub struct NearItem {
    pub city: String,
    pub good: String,
    pub pct: i64,
    pub tr: &'static str,
    pub arrow: Option<(String, String)>,
}

impl NearItem {
    pub fn json(&self) -> Value {
        json!({ "city": self.city, "pct": self.pct, "tr": self.tr })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub price: i64,
    pub pct: Pct,
    pub tr: &'static str,
    /// 화살표 원래 값 (종류 up|flat|down|vup|vdown, 색 #rrggbb) — 공유 서버에 그대로 올린다
    pub arrow: Option<(String, String)>,
}

impl Row {
    pub fn json(&self) -> Value {
        let pct = match &self.pct {
            Pct::Num(n) => json!(n),
            Pct::Tier(t) => json!(t),
        };
        json!({ "name": self.name, "price": self.price, "pct": pct, "tr": self.tr })
    }
}

/// 감지기 collector.rs `mark` 와 같은 표시
pub fn mark(a: &Option<(String, String)>) -> &'static str {
    match a.as_ref().map(|a| a.0.as_str()) {
        Some("up") => "↗",
        Some("flat") => "→",
        Some("down") => "↘",
        Some("vup") => "↑",
        Some("vdown") => "↓",
        Some(_) => "?",
        None => "",
    }
}

/// 1.5.2 무역 상인 창 왼쪽 안내에 보일 것 (nbhud.rs)
#[derive(Clone, Debug, PartialEq)]
pub struct Guide {
    pub corner: (i64, i64),
    pub city: String,
    pub seen: [bool; 20],
    pub first: Option<usize>,
    pub row0: i64,
}

/// 화면 한 장을 읽은 결과로 생긴 일
#[derive(Debug, PartialEq)]
pub enum Event {
    /// 도시가 바뀜 (None = 도시 밖)
    City(Option<String>),
    /// 연속 2번 같게 읽힌 새 시세 (kind: "sell" | "market")
    Trade {
        kind: String,
        city: Option<String>,
        rows: Vec<Row>,
    },
    /// 연속 2번 같게 읽힌 새 인근 도시 시세 (시세 창에서 고른 품목 하나)
    Near { good: String, items: Vec<NearItem> },
    /// 알릴 만한 상황 (같은 글은 창을 다시 열 때까지 한 번만)
    Note(String),
    /// 채팅창에 새로 나온 교역소 대사 (가장 최근이 마지막)
    News { city: String, texts: Vec<String> },
    /// 남만무역정보 창이 자리 잡은 화면 (같은 화면은 60초에 한 번). states = 목록 도시마다 상태('보통'은 '평상'),
    /// seen = 도시·분류를 새로 읽었다 (HUD '나가사키의 식료품 재고 인식')
    /// raw: 반올림 전 틱 (side-log 에만 적음, 교환비 연구용)
    Nanban {
        culture: String,
        city: Option<String>,
        kind: Option<String>,
        pts: Option<[u8; POINTS]>,
        raw: Option<[f32; POINTS]>,
        states: Vec<(String, String)>,
        seen: bool,
    },
    /// 1.4.0 (2026-12-05 사용자): 마을 지명 '카사블랑카 (동맹국 🚩)' / '(영지 🚩)'. 1.5초마다 (같은 값을 다시 올릴지는 upload.rs 가 정함)
    Ally { city: String, kind: String, nation: String },
    /// 1.4.0 도시관리 '투자 상황' 영향력: 창을 연 동안 본 국가 모두 (많은 순). 바뀔 때만
    Share { city: String, rows: Vec<(String, i64)> },
}

pub struct Reader {
    pub r: Recognizer,
    pub city: Option<String>,
    t_city: f64,
    pub t_trade: f64,
    prev: Option<Vec<Row>>,
    sent: Vec<Row>,
    prev_near: Option<Vec<NearItem>>,
    sent_near: Vec<NearItem>,
    t_resend: f64,
    noted: Option<String>,
    /// 바다 지명을 본 뒤 지명을 연속으로 못 읽은 횟수 (1.0.1, 감지기 '도시를 인식중입니다'와 같음)
    /// 바다 지명을 읽음 = 도시 밖 (1.0.2: 이때는 게임 화면 HUD 를 숨긴다)
    pub sea: bool,
    city_miss: u32,
    /// 1.0.8: 지명 칸이 비어 있는 횟수 (연속). 바다에서는 지명 칸이 비고 측량도 끌 수 있어, 앞 도시가 남아 HUD 가 뜨던 것을 막는다
    blank: u32,
    // ---- 교역소 대사 (0.10.0) ----
    /// 서버를 알 때만 읽는다 (main 이 정함, 감지기와 같음)
    pub news_on: bool,
    t_news: f64,
    news: HashMap<String, usize>,
    news_seq: Option<Vec<String>>,
    // ---- 남만무역정보 (0.10.0) ----
    nb: NanbanReader,
    nb_track: NbTrack,
    /// 남만 창이 열려 있는 자리 (창 모서리). 있으면 교역 창 읽기를 건너뛰고 빠르게 읽는다
    pub nb_corner: Option<(i64, i64)>,
    /// 1.2.0: 열린 창이 서안 '동방 특산품 정보' 창 (남만과 같은 그래프, 161px = 100틱)
    pub nb_xian: bool,
    nb_last: Option<(NanbanScreen, f64)>,
    nb_seen: Option<(String, String)>,
    /// 틱 HUD: (캡처 x, 캡처 y = 마지막 점 높이, 틱). 남만 창이 자리 잡았을 때만 Some
    /// 1.0.10 (2026-11-27 사용자 "hud에 소숫점도"): 틱은 소수 (반올림 전 값, 못 읽으면 정수)
    pub tick: Option<(i64, i64, f32)>,
    /// 1.5.2: 무역 상인 창이 열려 있고 고른 도시를 알 때만
    pub guide: Option<Guide>,
    nb_got: NbSeen,
    // ---- 도시 국적 (1.4.0, 감지기 3.49 와 같음) ----
    ally: recog::ally::AllyReader,
    /// 지난 지명 읽기의 마을 표시 ('동맹국'|'영지', 국가 번호, 도시명 끝 x)
    town_ally: Option<(String, usize, i64)>,
    inv_at: Option<(i64, i64)>,
    inv_city: Option<String>,
    inv_acc: std::collections::BTreeMap<usize, i64>,
    inv_prev: Vec<(usize, i64)>,
    inv_sent: Option<std::collections::BTreeMap<usize, i64>>,
    /// 마지막으로 알린 마을 국적 (도시, 종류, 국가 번호) 과 시각. 같은 값은 30분에 한 번만 (전에는 1.5초마다 Navigator 에 보냄)
    ally_told: Option<((String, String, usize), f64)>,
    /// 올리지 않는 도시라 건너뛴 투자 상황 창 (같은 까닭은 기록에 한 번만)
    inv_skip: Option<(Option<String>, Option<String>)>,
    /// 올리지 않는 도시의 창을 연 동안 까닭을 HUD 로 알렸는가 (창을 닫으면 false)
    inv_told_skip: bool,
    /// 투자 상황 창이 보이는가 (올리지 않는 도시 포함)
    inv_vis: bool,
    /// 지역이 유럽인 도시 (유럽 밖·고정 도시는 국적을 올리지 않음)
    europe: std::collections::HashSet<String>,
}

impl Reader {
    pub fn new(r: Recognizer) -> Self {
        Self::with_icons(r, None)
    }

    /// icon_dir: 남만 도시 상태 아이콘을 새로 배우면 저장할 폴더
    pub fn with_icons(r: Recognizer, icon_dir: Option<std::path::PathBuf>) -> Self {
        Reader {
            r,
            city: None,
            t_city: 0.0,
            t_trade: 0.0,
            prev: None,
            sent: vec![],
            prev_near: None,
            sent_near: vec![],
            t_resend: 0.0,
            noted: None,
            sea: false,
            city_miss: 0,
            blank: 0,
            news_on: false,
            t_news: 0.0,
            news: HashMap::new(),
            news_seq: None,
            nb: NanbanReader::new(icon_dir),
            nb_track: NbTrack::default(),
            nb_corner: None,
            nb_xian: false,
            nb_last: None,
            nb_seen: None,
            tick: None,
            guide: None,
            nb_got: NbSeen::default(),
            ally: recog::ally::AllyReader::new(),
            town_ally: None,
            inv_at: None,
            inv_city: None,
            inv_acc: Default::default(),
            inv_prev: vec![],
            inv_sent: None,
            ally_told: None,
            inv_skip: None,
            inv_told_skip: false,
            inv_vis: false,
            europe: crate::config::europe_cities(),
        }
    }

    /// 대상 창이 바뀌면 읽던 것을 버린다 (도시도 다시 읽는다)
    pub fn reset(&mut self) {
        self.city = None;
        self.sea = false;
        self.blank = 0;
        self.t_city = 0.0;
        self.prev = None;
        self.sent.clear();
        self.prev_near = None;
        self.sent_near.clear();
        self.noted = None;
        self.t_news = 0.0;
        self.news.clear();
        self.news_seq = None;
        self.nb_reset();
        self.nb_got.clear();
    }

    /// 서버·캐릭터가 바뀜: 무역 상인 창에서 읽은 분류를 처음부터
    pub fn forget_nanban(&mut self) {
        self.nb_got.clear();
    }

    fn nb_reset(&mut self) {
        self.nb_track = NbTrack::default();
        self.nb_corner = None;
        self.nb_xian = false;
        self.nb_last = None;
        self.nb_seen = None;
        self.tick = None;
        self.guide = None;
    }

    /// 2026-12-11: 이 창에서 전에 읽어 둔 도시를 이어 쓴다 (클라이언트 바꾸기). 지명이 보이면 다음 읽기에서 고친다
    pub fn restore_city(&mut self, c: &str) {
        self.city = Some(c.to_string());
        self.sea = false;
    }

    /// 시험용 (--file, CITY=…): 마을 지명 없이 그 도시에 있는 것으로
    pub fn set_city_for_test(&mut self, c: &str) {
        self.city = Some(c.to_string());
        self.sea = false;
    }

    pub fn take_log(&mut self) -> Vec<String> {
        let mut v = std::mem::take(&mut self.r.log);
        v.append(&mut self.nb.log);
        v.append(&mut self.ally.log);
        v
    }

    /// 화면 한 장. 교역 창(남만 창 포함)이 보였는지와 생긴 일을 돌려준다
    pub fn frame(&mut self, rgb: &Rgb, off: (i64, i64), t: f64) -> (bool, Vec<Event>) {
        let mut out = vec![];
        // 남만무역정보 창이 열려 있으면 그 자리만 빠르게 읽는다. 창이 닫히거나 움직이면 원래대로 (감지기와 같음)
        if let Some((cx, cy)) = self.nb_corner {
            let scr = if self.nb_xian { self.nb.read_xian(rgb, cx, cy) } else { self.nb.read_fast(rgb, cx, cy) };
            if let Some(scr) = scr {
                self.t_trade = t;
                let raw = if self.nb_xian {
                    NanbanReader::read_xian_raw(rgb, cx, cy)
                } else {
                    NanbanReader::read_points_raw(rgb, cx, cy)
                };
                self.nb_step(rgb, scr, raw, (cx, cy), t, &mut out);
                return (true, out);
            }
            self.nb_reset();
        }
        let mut trade = self.r.read_trade(rgb, off);
        // 2026-12-06 세우타 저녁: 배경이 어두우면 '투자 상황' 창 테두리를 품목 없는 교역 창으로 잡았다 → 투자 상황 창이면 교역 창이 아님
        if trade.as_ref().is_some_and(|tr| tr.rows.is_empty() && NanbanReader::window_at(rgb, tr.corner, true).is_none()) {
            let center = (off.0 + (rgb.w as i64 - 2 * off.0) / 2, off.1 + (rgb.h as i64 - off.1 - off.0) / 2);
            if self.ally.invest_at(rgb, self.inv_at, center).is_some() {
                trade = None;
            }
        }
        let open = trade.is_some();
        match trade {
            None => {
                self.prev = None;
                self.sent.clear();
                self.prev_near = None;
                self.sent_near.clear();
                self.noted = None;
                self.nb_reset();
                self.nb_got.gone(t);
                self.t_resend = t;
                // 1.4.0 도시관리 '투자 상황' 창: 보이는 동안은 교역 창처럼 빠르게 (목록을 내리면 아래 국가도 읽는다)
                let inv = self.invest_step(rgb, off, &mut out);
                if inv {
                    self.t_trade = t;
                }
                // 2026-12-11: 도시를 아직 모르면 0.5초마다 읽는다 (알면 1.5초)
                if t - self.t_city >= if self.city.is_none() && !self.sea { CITY_FAST } else { CITY_EVERY } {
                    self.t_city = t;
                    self.city_step(rgb, off, &mut out);
                }
                if inv {
                    return (true, out);
                }
            }
            // 무역 상인 '남만무역정보' 창 (교역 창과 같은 모서리 틀, 품목 줄이 없고 그래프 세로축이 보임)
            // 1.1.2: 가운데 칸막이를 모서리로 잘못 잡았으면 왼쪽으로 옮긴 자리 (NanbanReader::window_at)
            Some(tr) if NanbanReader::window_at(rgb, tr.corner, tr.rows.is_empty()).is_some() => {
                self.t_trade = t;
                let (cx, cy) = NanbanReader::window_at(rgb, tr.corner, tr.rows.is_empty()).unwrap();
                if let Some(scr) = self.nb.read(rgb, cx, cy) {
                    self.nb_corner = Some((cx, cy));
                    let raw = NanbanReader::read_points_raw(rgb, cx, cy);
                    self.nb_step(rgb, scr, raw, (cx, cy), t, &mut out);
                }
            }
            // 1.2.0 (2026-11-29 사용자 "서안 그래프"): 서안 동방 무역 상인 '동방 특산품 정보' 창. 남만과 같은 그래프 (161px = 100틱)
            Some(tr) if NanbanReader::xian_at(rgb, tr.corner, tr.rows.is_empty()).is_some() => {
                self.t_trade = t;
                let (cx, cy) = NanbanReader::xian_at(rgb, tr.corner, tr.rows.is_empty()).unwrap();
                if let Some(scr) = self.nb.read_xian(rgb, cx, cy) {
                    self.nb_corner = Some((cx, cy));
                    self.nb_xian = true;
                    let raw = NanbanReader::read_xian_raw(rgb, cx, cy);
                    self.nb_step(rgb, scr, raw, (cx, cy), t, &mut out);
                }
            }
            Some(tr) => {
                self.nb_reset();
                self.nb_got.gone(t);
                self.t_trade = t;
                self.trade_step(&tr, t, &mut out);
            }
        }
        // 교역소 대사: 서버·도시를 알고 길드 개척도시가 아니면 3초마다
        if self.news_on
            && t - self.t_news >= NEWS_EVERY
            && self.city.as_ref().is_some_and(|c| !is_guild_city(c))
        {
            self.t_news = t;
            self.news_step(rgb, off, &mut out);
        }
        (open, out)
    }

    /// 채팅창에 새로 나온 교역소 대사만: 대사별로 보이는 횟수가 늘었을 때 (감지기 collector.rs `news_step` 과 같음).
    /// 채팅창에는 예전 도시의 대사도 남아 있어서, 횟수가 그대로인 대사는 지금 도시 것으로 알리지 않는다
    fn news_step(&mut self, rgb: &Rgb, off: (i64, i64), out: &mut Vec<Event>) {
        let seq = self.r.read_market_news(rgb, off);
        let mut cnt: HashMap<String, usize> = HashMap::new();
        for s in &seq {
            *cnt.entry(s.clone()).or_default() += 1;
        }
        let old = std::mem::take(&mut self.news);
        let mut uniq: Vec<String> = vec![];
        for s in &seq {
            if !uniq.contains(s) {
                uniq.push(s.clone());
            }
        }
        let mut news: Vec<String> = uniq
            .into_iter()
            .filter(|s| cnt[s] > old.get(s).copied().unwrap_or(0))
            .collect();
        // 가장 최근에 나온 대사가 마지막 (지도에서 맨 위)
        news.sort_by_key(|s| seq.iter().rposition(|x| x == s).unwrap());
        // 같은 결과를 두 번 연속 읽었을 때만 횟수를 줄인다 (한 줄을 잠깐 놓쳤다가 다시 읽으면 새 대사로 착각하지 않게)
        self.news = if Some(&seq) == self.news_seq.as_ref() {
            cnt
        } else {
            let mut m = old.clone();
            for (k, v) in cnt {
                let e = m.entry(k).or_default();
                *e = (*e).max(v);
            }
            m
        };
        self.news_seq = Some(seq);
        if let (false, Some(c)) = (news.is_empty(), self.city.clone()) {
            out.push(Event::News {
                city: c,
                texts: news,
            });
        }
    }

    /// 남만무역정보 창 (감지기 collector.rs `nanban_step` 의 읽기 부분). 올리기는 upload.rs
    fn nb_step(
        &mut self,
        rgb: &Rgb,
        scr: NanbanScreen,
        raw: Option<[f32; POINTS]>,
        corner: (i64, i64),
        t: f64,
        out: &mut Vec<Event>,
    ) {
        let good = self.nb_track.settle(&scr, t);
        // 1.5.2 왼쪽 안내 (2026-12-31 사용자): 고른 도시에서 읽은 분류와 미인식. 도시를 모르면(목록을 펼친 중 등) 띄우지 않는다
        self.nb_got.open(t);
        if let (Some(c), Some(k)) = (&scr.city, &scr.kind) {
            self.nb_got.look(c, k);
        }
        if let (true, Some(c), Some(k), true) = (good, &scr.city, &scr.kind, scr.pts.is_some()) {
            self.nb_got.mark(c, k);
        }
        let row0 = if self.nb_xian { X_KIND_ROW0 } else { KIND_ROW0 };
        let first = self.nb.first_kind(rgb, corner.0, corner.1, row0, scr.kind.as_deref());
        self.guide = scr.city.clone().map(|city| Guide { corner, seen: self.nb_got.get(&city), first: first.filter(|_| self.nb_got.rounded(&city)), city, row0 });
        if !good {
            // 도시·분류를 바꾸는 중 (오른쪽이 아직 앞 것일 수 있음): 앞 도시의 틱 HUD도 지운다
            self.tick = None;
            return;
        }
        // 틱 HUD: 창 오른쪽 바깥, 마지막 점(지금 값) 높이에 'N틱' (감지기와 같은 자리)
        self.tick = scr.pts.map(|p| {
            let v = raw.map_or(p[POINTS - 1] as f32, |r| r[POINTS - 1]);
            if self.nb_xian {
                (corner.0 + X_WIN_W + 10, corner.1 + xian_tick_y(v), v)
            } else {
                (corner.0 + WIN_W + 10, corner.1 + tick_y(p[POINTS - 1]), v)
            }
        });
        if self
            .nb_last
            .as_ref()
            .is_some_and(|(s, at)| *s == scr && t - at < RESEND_SEC)
        {
            return;
        }
        self.nb_last = Some((scr.clone(), t));
        // 도시 상태: 모두 목록 아이콘 (고른 도시도). 고른 도시 아이콘을 모르면 '도시 상태' 글자로 배운다
        let mut states = vec![];
        for (c, s) in &scr.list {
            let s = if s.is_none() && Some(c) == scr.city.as_ref() {
                scr.state.clone().filter(|v| self.nb.learn_selected(v))
            } else {
                s.clone()
            };
            let Some(s) = s else { continue };
            states.push((
                c.clone(),
                if s == "보통" {
                    "평상".to_string()
                } else {
                    s
                },
            ));
        }
        let key = scr
            .city
            .clone()
            .zip(scr.kind.clone())
            .filter(|_| scr.pts.is_some());
        let seen = key.is_some() && key != self.nb_seen;
        if seen {
            self.nb_seen = key;
        }
        out.push(Event::Nanban {
            culture: scr.culture,
            city: scr.city,
            kind: scr.kind,
            pts: scr.pts,
            raw,
            states,
            seen,
        });
    }

    fn city_step(&mut self, rgb: &Rgb, off: (i64, i64), out: &mut Vec<Event>) {
        // 1.4.0: 마을 지명 '카사블랑카 (동맹국 🚩)' → 괄호 앞까지만 도시명으로 읽는다 (흰 국기가 붙으면 도시명을 못 읽었다)
        let b = recog::recognizer::CITY_BOX;
        self.ally.set_extra(self.r.spacing());
        self.town_ally = self.ally.read_town(&rgb.crop(off.0 + b.0, off.1 + b.1, off.0 + b.2, off.1 + b.3));
        let (name, conf) = self.r.read_city_upto(rgb, off, self.town_ally.as_ref().map(|v| v.2));
        self.blank = if name.is_none() { self.blank + 1 } else { 0 };
        let now = match name {
            Some(n) if conf >= 0.6 && !n.is_empty() => Some(n),
            Some(_) => None, // 목록에 없는 지명(바다 등) = 도시 밖. 목록 밖 도시 인정은 아직 안 함
            None => {
                // 못 읽음: 그대로 둔다. 바다에 있다가 두 번 연속 못 읽으면 알린다 (감지기와 같음)
                if self.city.is_none() && self.sea {
                    self.city_miss += 1;
                    if self.city_miss == 2 {
                        out.push(Event::Note("도시를 인식중입니다".into()));
                    }
                }
                return;
            }
        };
        self.city_miss = 0;
        self.sea = now.is_none();
        if now != self.city {
            self.city = now.clone();
            out.push(Event::City(now));
        }
        if let (Some(c), Some((k, n, _))) = (&self.city, &self.town_ally) {
            let key = (c.clone(), k.clone(), *n);
            let t = self.t_city;
            let told = self.ally_told.as_ref().is_some_and(|(o, at)| *o == key && t - at < 1800.0);
            if recog::ally::city_wanted(c, &self.europe) && !told {
                self.ally_told = Some((key, t));
                out.push(Event::Ally { city: c.clone(), kind: k.clone(), nation: recog::ally::NATIONS[*n].to_string() });
            }
        }
    }

    /// 1.4.0 도시관리 '투자 상황' 창 (감지기 collector.rs `invest_step` 과 같음). 창이 보이면 true.
    /// 연속 2번 같은 줄만 쓰고, 창을 연 동안 본 국가를 모아 바뀔 때마다 알린다
    fn invest_step(&mut self, rgb: &Rgb, off: (i64, i64), out: &mut Vec<Event>) -> bool {
        let center = (off.0 + (rgb.w as i64 - 2 * off.0) / 2, off.1 + (rgb.h as i64 - off.1 - off.0) / 2);
        let Some((x, y)) = self.ally.invest_at(rgb, self.inv_at, center) else {
            self.inv_told_skip = false;
            self.inv_vis = false;
            if self.inv_at.take().is_some() {
                self.inv_prev.clear();
                self.inv_acc.clear();
                self.inv_sent = None; // 다시 열면 같은 값이어도 다시 올리고 HUD 로 알린다
            }
            return false;
        };
        self.inv_vis = true;
        // 창 머리의 도시 이름이 먼저 (2026-12-06: 건물 안에서 모듈을 켜면 위쪽 지명이 안 보여 도시를 몰랐음)
        let b = recog::ally::HDR_BOX;
        let head = self.r.read_window_city(rgb, (x + b.0, y + b.1, x + b.2, y + b.3));
        if let Some(h) = &head {
            if self.city.as_ref() != Some(h) {
                self.city = Some(h.clone());
                self.sea = false;
                out.push(Event::City(Some(h.clone())));
            }
        }
        let opened = self.inv_at.is_none();
        let Some(city) = head.clone().or_else(|| self.city.clone()).filter(|c| recog::ally::city_wanted(c, &self.europe)) else {
            if opened && self.inv_skip.as_ref() != Some(&(head.clone(), self.city.clone())) {
                self.inv_skip = Some((head.clone(), self.city.clone()));
                self.ally.log.push(format!("[투자 상황] 창 ({x},{y}) · 머리 도시 {head:?} · 지금 도시 {:?} → 올리지 않는 도시 (유럽 밖·고정 도시) 또는 도시 모름", self.city));
            }
            // 창을 열 때마다 한 번: 왜 등록하지 않는지 HUD 로 (세비야 = 에스파냐 본거지 늘 100%)
            if !self.inv_told_skip {
                self.inv_told_skip = true;
                if let Some(why) = head.clone().or_else(|| self.city.clone()).and_then(|c| recog::ally::skip_reason(&c)) {
                    out.push(Event::Note(why));
                }
            }
            self.inv_at = None;
            return false;
        };
        if opened {
            // 2026-12-06 사용자: 세우타에서 HUD 가 안 떠 올라갔는지 모름 → 창을 찾으면 바로 알린다
            self.ally.log.push(format!("[투자 상황] 창 ({x},{y}) · 머리 도시 {head:?} · {city}"));
            out.push(Event::Note(format!("{city} 투자 상황 · 국가별 영향력을 읽는 중")));
        }
        if self.inv_city.as_ref() != Some(&city) {
            self.inv_city = Some(city.clone());
            self.inv_acc.clear();
            self.inv_sent = None;
        }
        self.inv_at = Some((x, y));
        let rows = self.ally.rows_at(rgb, x, y);
        let same = rows == self.inv_prev;
        if !same {
            let txt: Vec<String> = rows.iter().map(|(n, p)| format!("{} {p}", recog::ally::NATIONS[*n])).collect();
            self.ally.log.push(format!("[투자 상황] 읽은 줄 {}개: {}", rows.len(), txt.join(", ")));
        }
        self.inv_prev = rows.clone();
        if !same || rows.len() < 3 {
            return true;
        }
        for (n, p) in rows {
            self.inv_acc.insert(n, p);
        }
        if self.inv_sent.as_ref() == Some(&self.inv_acc) {
            return true;
        }
        self.inv_sent = Some(self.inv_acc.clone());
        let mut share: Vec<(String, i64)> = self.inv_acc.iter().map(|(n, p)| (recog::ally::NATIONS[*n].to_string(), *p)).collect();
        share.sort_by(|a, b| b.1.cmp(&a.1));
        out.push(Event::Share { city, rows: share });
        true
    }

    /// 1.0.8: 게임 화면 HUD(위 줄·알림)를 숨길 때 = 도시를 모름, 또는 지명 칸이 BLANK_N 번 연속 비었음 (바다·화면 전환)
    /// 도시는 그대로 둔다 (같은 도시 지명이 다시 보이면 '도착' 알림 없이 HUD 만 다시 보인다)
    pub fn hud_hidden(&self) -> bool {
        // 1.4.0: 도시관리 '투자 상황' 창이 지명 칸을 가려 blank 가 쌓여도, 창이 열려 있는 동안은 HUD 를 보인다
        // (2026-12-06 사용자: 영향력 등록 HUD 가 안 뜸 — 숨김 상태라 알림이 버려졌음)
        // inv_vis: 올리지 않는 도시(세비야)의 창도 — 그 HUD 가 숨김 상태에 버려졌음 (2026-12-06)
        self.city.is_none() || (self.blank >= BLANK_N && !self.inv_vis)
    }

    /// 1.0.8: 측량 좌표가 보임 = 바다. 바다 지명을 못 읽어도 앞 도시를 지운다
    /// (2026-11-26 사카이에서 출항했는데 지명을 못 읽어 바다에서 '헬레네 · 사카이' HUD 가 계속 떴음)
    pub fn at_sea(&mut self) -> Option<Event> {
        self.sea = true;
        self.city_miss = 0;
        self.city.take().map(|_| Event::City(None))
    }

    fn note(&mut self, msg: String, out: &mut Vec<Event>) {
        if self.noted.as_ref() != Some(&msg) {
            self.noted = Some(msg.clone());
            out.push(Event::Note(msg));
        }
    }

    fn trade_step(&mut self, tr: &TradeScreen, t: f64, out: &mut Vec<Event>) {
        if let Some(c) = self.city.clone().filter(|c| is_guild_city(c)) {
            self.note(format!("{c} · 길드 개척도시는 수집하지 않음"), out);
            return;
        }
        if tr.kind == "buy" {
            self.note("구입 창은 수집하지 않음 (매각 창만)".into(), out);
            return;
        }
        if !matches!(tr.kind.as_str(), "sell" | "market") {
            return;
        }
        if t - self.t_resend >= RESEND_SEC {
            self.t_resend = t;
            self.sent.clear();
            self.sent_near.clear();
        }
        self.near_step(tr, out);
        if tr.rows.is_empty() {
            return;
        }
        let rows: Vec<Row> = tr
            .rows
            .iter()
            .map(|r| Row {
                name: r.name.clone(),
                price: r.price,
                pct: r.pct.clone(),
                tr: mark(&r.arrow),
                arrow: r.arrow.clone(),
            })
            .collect();
        let prev = self.prev.replace(rows.clone()).unwrap_or_default();
        let stable: Vec<Row> = rows.into_iter().filter(|r| prev.contains(r)).collect(); // 연속 2번 같은 값만
        let new: Vec<Row> = stable
            .into_iter()
            .filter(|r| !self.sent.contains(r))
            .collect();
        if new.is_empty() {
            return;
        }
        // 1.0.7 (2026-11-25 사용자 "업로드가 안 됨"): 도시를 아직 못 읽었으면 보낸 것으로 치지 않는다.
        // 전에는 '도시를 모름'으로 버리고 sent 에 넣어서, 몇 초 뒤 도시를 읽어도 10분 동안 다시 안 올렸다 (교역소에 들어가자마자 매각 창을 열 때)
        if self.city.is_none() {
            self.note("도시를 인식중입니다 · 인식되면 시세를 올립니다".into(), out);
            return;
        }
        self.sent.extend(new.iter().cloned());
        out.push(Event::Trade {
            kind: tr.kind.clone(),
            city: self.city.clone(),
            rows: new,
        });
    }

    /// 시세 창 오른쪽 '인근 도시 시세' (감지기 collector.rs trade_step 의 near 부분과 같음)
    fn near_step(&mut self, tr: &TradeScreen, out: &mut Vec<Event>) {
        let Some(good) = tr.selected.clone().filter(|g| !g.is_empty()) else {
            self.prev_near = None;
            return;
        };
        let items: Vec<NearItem> = tr
            .near
            .iter()
            .filter(|n| Some(&n.city) != self.city.as_ref() && !is_guild_city(&n.city))
            .map(|n| NearItem {
                city: n.city.clone(),
                good: good.clone(),
                pct: n.pct,
                tr: mark(&n.arrow),
                arrow: n.arrow.clone(),
            })
            .collect();
        let prev = self.prev_near.replace(items.clone()).unwrap_or_default();
        let new: Vec<NearItem> = items
            .into_iter()
            .filter(|r| prev.contains(r) && !self.sent_near.contains(r))
            .collect();
        if new.is_empty() {
            return;
        }
        self.sent_near.extend(new.iter().cloned());
        out.push(Event::Near { good, items: new });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1.5.2 왼쪽 안내: 진짜 게임 그림을 차례로 보여 주며 읽은 분류가 쌓이고, 도시마다 따로 세고, 창을 닫으면 사라진다
    #[test]
    fn guide_follows_the_window() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../rust-3.54/crates/recog/tests/nanban");
        if !dir.exists() {
            return; // 다른 유저의 이름이 보여 저장소에 없는 그림
        }
        let load = |f: &str| recog::pngio::load_rgb(&std::fs::read(dir.join(f)).unwrap()).unwrap();
        let mut rd = Reader::new(Recognizer::new::<&str>(&[], &[], None));
        let mut t = 1000.0;
        let mut show = |rd: &mut Reader, im: &Rgb, sec: f64| {
            let end = t + sec;
            while t < end {
                rd.frame(im, (2, 39), t);
                t += 0.1;
            }
            rd.guide.clone().map(|g| (g.city, g.first, (0..20).filter(|i| g.seen[*i]).collect::<Vec<_>>()))
        };
        let (edo1, edo2, sakai, menu) = (load("01.png"), load("08.png"), load("11.png"), load("12.png"));
        assert_eq!(show(&mut rd, &edo1, 0.1), Some(("에도".into(), None, vec![]))); // 아직 자리 잡기 전 = 미인식
        assert_eq!(show(&mut rd, &edo1, 1.0), Some(("에도".into(), None, vec![0])));
        assert_eq!(show(&mut rd, &edo2, 1.0), Some(("에도".into(), None, vec![0, 1])));
        assert_eq!(show(&mut rd, &sakai, 3.0), Some(("사카이".into(), None, vec![5])));
        assert_eq!(show(&mut rd, &menu, 1.0), None); // 문화권 목록을 펼친 중
        assert_eq!(show(&mut rd, &edo1, 3.0), Some(("에도".into(), None, vec![0, 1])));
        // 노란 네모(맨 윗줄을 알 때만 그림)는 한 바퀴 돌린 뒤에만 (2027-01-01 사용자)
        for k in recog::nanban::KINDS {
            rd.nb_got.look("에도", k);
        }
        assert_eq!(show(&mut rd, &edo1, 1.0), Some(("에도".into(), Some(0), vec![0, 1])));
        let empty = Rgb::new(edo1.w, edo1.h, vec![90; edo1.w * edo1.h * 3]);
        assert_eq!(show(&mut rd, &empty, 0.1), None); // 한 장만 안 읽힘
        assert_eq!(show(&mut rd, &edo2, 3.0), Some(("에도".into(), Some(0), vec![0, 1])));
        assert_eq!(show(&mut rd, &empty, 1.0), None); // 창을 닫음
        assert_eq!(show(&mut rd, &edo2, 3.0), Some(("에도".into(), None, vec![1]))); // 다시 열면 처음부터 (2026-12-31 사용자)
        rd.forget_nanban();
        assert_eq!(show(&mut rd, &edo2, 1.0).unwrap().2, vec![1]); // 식료품은 잊고, 지금 보이는 조미료만 다시
    }
}
