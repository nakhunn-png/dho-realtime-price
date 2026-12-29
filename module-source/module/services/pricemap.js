// 시세 지도 (0.7.0, 2026-11-22 사용자 "패널에서 교역품을 검색하면 네비 지도에 100% 넘는 시세만 아이콘+시세로")
// - 패널이 storage `map.pick` = { goods: [교역품…], server } 를 쓴다 (service ↔ Surface messages 가 실제 Navigator 에서 안 오가서 storage 로 주고받음).
//   0.8.0 (사용자 "여러 종류 선택"): goods 는 여러 개 (MAX_GOODS 까지). 옛 { good } 도 읽는다.
// - service 가 공유 서버에서 그 서버의 도시 시세를 실시간(0.12.0, network.stream)으로 받아, 매각 시세가 n%(패널, 기본 100) 이상인 도시에 [아이콘 132%] 그림을 지도에 붙인다.
//   한 도시에 여러 교역품이 넘으면 한 그림 안에 높은 순서로 3개씩 줄을 바꿔 넣는다. service 가 그리므로 패널을 닫아도 지도에 남는다.
// - 결과 요약은 storage `map.status` 에 써서 패널이 보여 준다.
import { actions, mapLayers, network, resources, storage } from '@dho/sdk';

// 복제 DB (2026-12-05): 무료 DB 동시 연결은 프로젝트마다 100개라, 시세 읽기는 같은 내용을 담은 B~E(rtdb2~5) 중 하나에서 한다.
// (1.3.0~1.4.0 은 B~E 무작위부터 읽었음. 아래 1.4.1 참고)
// 1.4.1 (2026-12-06 사용자 "웹은 말풍선 5개, 네비는 2개, 위치도 다름"): 3.48 이전 감지기·1.3.0 이전 모듈은 A 에만 올려서
// 복제 DB 에는 최근 시세 대부분이 없다 (헬레네 6시간 안 226개 중 170개가 A 에만). 웹처럼 A 부터 읽고, A 가 거절할 때만 B~E,
// 복제 DB 로 넘어갔으면 1분 뒤 다시 A 를 시도한다
const DB_EPS = ['rtdb', 'rtdb2', 'rtdb3', 'rtdb4', 'rtdb5'];
let dbAt = 0, dbMoved = 0;
const dbEp = () => { if (dbAt && Date.now() - dbMoved > 60_000) dbAt = 0; return DB_EPS[dbAt]; };
const dbNext = () => { dbAt = (dbAt + 1) % DB_EPS.length; dbMoved = Date.now(); };
const LAYER = 'price-map';
// 1.4.7 (2026-12-21 사용자 "웹 설정을 모듈 설정으로"): 사라지는 시간·말풍선 문화권·국가를 웹과 같게 (패널 설정 → map.pick)
const EXP_DEF = 180;        // 분. 이 시간 넘은 시세는 없는 것으로 본다 (웹 기본과 같음, 패널에서 1~1440분)
const EUROPE = ['브리튼 섬', '북유럽', '독일', '네덜란드', '프랑스 북부', '이베리아', '이탈리아/남프랑스', '터키', '발칸', '서아시아'];   // 말풍선은 고른 문화권 도시에만
// 북아프리카(처음에 켜짐)·서아프리카(처음에 꺼짐)도 웹처럼 고를 수 있다 (2026-12-29 사용자)
const SPH_DEF = [...EUROPE, '북아프리카'], SPH_ALL = [...SPH_DEF, '서아프리카'];
// 저장된 문화권 읽기. 북아프리카가 생기기 전(sphNA 없음)에 유럽을 모두 켜 둔 사람은 북아프리카도 켠다. 일부만 고른 사람은 그대로
const sphOf = (p) => (!Array.isArray(p?.sph) ? SPH_DEF : !p.sphNA && EUROPE.every((x) => p.sph.includes(x)) ? SPH_ALL.filter((x) => x === '북아프리카' || p.sph.includes(x)) : SPH_ALL.filter((x) => p.sph.includes(x)));
const NATIONS = ['잉글랜드', '포르투갈', '에스파냐', '네덜란드', '프랑스', '베네치아', '오스만'];
const NPC_PORTS = ['제노바', '스톡홀름', '상트 페테르부르크', '사그레스', '프랑크 프루트'];
const OLD_S = 3600;          // 웹 지도와 같음: 60분 넘으면 흐리게
const REFRESH_MS = 2_000;   // 0.12.0: 실시간 stream 이 안 될 때만 이 간격으로 다시 받음 (예전 1분, 사용자 '2초가 한계')
const POLL_MS = 3000;        // storage 구독이 안 될 때를 대비해 3초마다 직접 읽음
const MAX_GOODS = 10;
const SERVERS = ['헬레네', '폴라리스', '에이레네'];

const unkey = (k) => k.replace(/%([0-9A-F]{2})/g, (_, h) => String.fromCharCode(parseInt(h, 16)));
const ago = (s) => (s < 60 ? '방금' : s < 3600 ? `${Math.floor(s / 60)}분 전` : `${Math.floor(s / 3600)}시간 ${Math.floor(s / 60) % 60}분 전`);

let goods = new Map();   // 이름 → { o, l }
let cities = new Map();  // 이름 → { x, y }
// 우대 문화권만 (2026-12-29 사용자, 웹 prefOnly 와 같음): 켜면 우대 문화권이 있는 교역품(남만 교역품 등)은 그 문화권 도시만 말풍선. 없는 교역품·빈 목록은 그대로
let prefs = {};          // 교역품 → [문화권] (data/pref.json = 웹 data/culture_rules.json 의 rules)
// 웹 app.js 의 priceOk·rawSell 과 같은 규칙 (2026-12-29 사용자): own = 직접 본 가격만 넣는 칸. 가격을 모르는 인근 시세가 더 새로워도 가격을 보여 준다
const priceOk = (p) => p.price != null && (p.ppct != null ? p.ppct === p.pct : !p.near);
const bestSell = (r, now, exp) => {
  const live = (p) => p && now - (p.at || 0) <= exp;
  return live(r.own) && (!live(r.sell) || (r.sell.near ? !priceOk(r.sell) : r.own.at > r.sell.at)) ? r.own : r.sell;
};
const prefOk = (good, sph) => !prefs[good]?.length || prefs[good].includes(sph);
let shopCats = new Map(); // 도시 → Set(교역소가 파는 분류) — 내성항 (0.8.1)
let icons = null;        // Uint8Array
let liveServer = null;   // sidecar 가 알려 준 접속 서버
let pick = { goods: [], server: 'auto', ns: true, ally: true, min: 100, show: true, exp: EXP_DEF, sph: SPH_DEF, nat: NATIONS, natAlly: true, natNpc: true, pref: true };
let revision = 0;
let shown = false;
let busy = false;
let again = false;
const bitmaps = new Map(); // 교역품 → ImageBitmap
const images = new Map();  // 그림 key → imageId
let imageFull = false;

const setStatus = async (status) => {
  try {
    await storage.batch({ operations: [{ kind: 'set', key: 'map.status', value: { ...status, at: Date.now() } }] });
  } catch { /* 패널 표시만 못 함 */ }
};

const loadData = async () => {
  const [g, c, b, sc, pr] = await Promise.all([
    resources.readJson('data/goods.json'), resources.readJson('data/cities.json'), resources.readBytes('data/icons.bin'),
    resources.readJson('data/shopcats.json').catch(() => ({})),
    resources.readJson('data/pref.json').catch(() => ({})),
  ]);
  prefs = pr || {};
  shopCats = new Map(Object.entries(sc || {}).map(([k, v]) => [k, new Set(v)]));
  goods = new Map(g.map((r) => [r.n, r]));
  cities = new Map(c.map((r) => [r.n, r]));
  icons = b;
};

const iconOf = async (name) => {
  if (bitmaps.has(name)) return bitmaps.get(name);
  const r = goods.get(name);
  let bmp = null;
  if (r && r.o !== undefined && icons) {
    try {
      bmp = await createImageBitmap(new Blob([icons.subarray(r.o, r.o + r.l)], { type: 'image/png' }));
    } catch { bmp = null; }
  }
  bitmaps.set(name, bmp);
  return bmp;
};

// 말주머니 그림 — 1.4.1 (2026-12-06 사용자 "웹 앱과 네비 말풍선이 아예 달라"): 웹 지도 .bubble 을 그대로 옮겨 그린다.
// 아래 숫자는 모두 웹 style.css 의 CSS px 그대로이고, 그림 전체를 K 배로 키운다 (웹 말주머니 기본 scale 1.15).
//  - 크림색 #fff8e6, 둥근 10px, 그림자 0 3px 10px, 꼬리 6px. 130% 이상이 있으면 금색 #ffefb8 + 금 테두리 2px + 빛 (웹 .shine)
//  - 왼쪽 도시 이름 11px 굵게 #6b5200 + 오른쪽 가는 세로줄 (웹 .bcn)
//  - 교역품 칸: 아이콘 18px(모서리 4) + 시세 12px + 게임 화살표(웹 arrowHtml 과 같은 모양·색) + 아래 2px 줄 (패널에서 고른 순서의 색, 웹 SERIES)
//    110% 이상 굵게, 120% 이상 은색 바탕 + 빛 (웹 .bi.silver), 100% 미만 파란 글씨·옅은 파란 바탕, 모두 100% 미만이면 회청색 말주머니
//  - 1시간 넘은 시세: 아이콘은 그대로, 글씨만 35% (웹 .bi.old .v)
//  - 내성항 '내' 인장: 아이콘 왼쪽 아래 (웹 .bi.ns)
//  - 맨 오른쪽 세로줄 + 국기 18×12 (웹 .bally, 동맹국·영지·본거지)
// Navigator 그림 한 장은 CSS 256×128 까지라, 한 줄에 들어가는 만큼(최대 3칸, 웹과 같음) 넣고 줄을 바꾸며, 높이를 넘는 칸은 뺀다.
const ARROW_DEG = { up: -45, flat: 0, down: 45, vup: -90, vdown: 90 };
const SERIES = ['#f2c14e', '#5ec8ff', '#ff8fb7', '#7ee081', '#c49bff', '#ff9f5a', '#4fd6c8', '#ff6b6b', '#b5e655', '#9fb4ff'];
const SHINE = 130, SILVER = 120, STRONG = 110;
const K = 1.15;
// 0.12.1 (사용자 11-24 "파루는 말주머니가 도시보다 아래로"): 위에 띄우면 옆 도시 이름(사그레스)과 겹치는 도시는 아래로, 꼬리를 길게 해 그 도시 이름도 비켜 감
const BELOW = new Set(['파루']);
// 0.16.0: 말풍선을 누르면 도시 위 → 오른쪽 → 아래 → 왼쪽 → 위. 꼬리는 늘 도시 점. 도시마다 storage `map.bubbleDir`
const DIRS = ['up', 'right', 'down', 'left'];
const ANCHOR = { up: 'bottom-center', down: 'top-center', right: 'center-left', left: 'center-right' };
let bubbleDir = {};
const dirOf = (city) => (DIRS.includes(bubbleDir[city]) ? bubbleDir[city] : BELOW.has(city) ? 'down' : 'up');
const itemCity = new Map();   // 지금 게시한 itemId → 도시 (누른 말풍선 찾기)
const FONT = '"Malgun Gothic", "맑은 고딕", sans-serif';
const rrect = (x, l, t, w, h, r) => { x.beginPath(); x.roundRect(l, t, w, h, r); };

// ---- 도시 국적 (웹 app.js allyOf 와 같은 표) ----
const FLAG_FILE = { 에스파냐: 'es', 포르투갈: 'pt', 베네치아: 've', 프랑스: 'fr', 네덜란드: 'nl', 잉글랜드: 'en', 오스만: 'ot', 제노바: 'ge', 스웨덴: 'se', 러시아: 'ru' };
const FIXED_ALLY = (() => {
  const m = new Map();
  for (const [n, cap, list] of [
    ['에스파냐', '세비야', '말라가 발렌시아 팔마 바르셀로나 히혼 빌바오 트루히요'],
    ['포르투갈', '리스본', '마데이라 파루 포르투 비아나두카스텔루 페르남부쿠'],
    ['잉글랜드', '런던', '플리머스 도버 에딘버러 포츠머스 그랜드케이맨'],
    ['네덜란드', '암스테르담', '헤르데르 그로닝겐 로테르담 윌렘스타트'],
    ['프랑스', '마르세이유', '몽펠리에 보르도 낭트 칼레 르아브르 카옌'],
    ['베네치아', '베네치아', '트리에스테 자다르 라구사 코토르 카라카스'],
    ['오스만', '이스탄불', '알제 알렉산드리아 카파 트레비존드'],
  ]) {
    m.set(cap, n);
    for (const c of list.split(' ')) m.set(c, n);
  }
  return m;
})();
const NO_ALLY = new Set(['사그레스', '프랑크 프루트']);
const NPC_CAPITAL = { 제노바: '제노바', 스톡홀름: '스웨덴', '상트 페테르부르크': '러시아' };
const allyOf = (city, cd) => {
  if (NO_ALLY.has(city)) return null;
  return FIXED_ALLY.get(city) || NPC_CAPITAL[city] || (cd && cd.ally && typeof cd.ally.n === 'string' ? cd.ally.n : null);
};
// 국적 종류: 본거지 · 영지 · 동맹국 (웹 allyOf 의 k)
const CAPITALS = new Set(['세비야', '리스본', '런던', '암스테르담', '마르세이유', '베네치아', '이스탄불', ...Object.keys(NPC_CAPITAL)]);
const allyKind = (city, cd) => (CAPITALS.has(city) ? '본거지' : FIXED_ALLY.has(city) ? '영지' : cd?.ally?.k || '동맹국');
// 웹 natOk 와 같음: 다 켜져 있으면 모두, 아니면 고른 나라의 본거지·영지(+동맹항) + NPC 국가 항구
const natOk = (city, cd) => {
  if (pick.nat.length === NATIONS.length && pick.natAlly && pick.natNpc) return true;
  if (NPC_PORTS.includes(city)) return pick.natNpc;
  const n = allyOf(city, cd);
  if (!n || !pick.nat.includes(n)) return false;
  const k = allyKind(city, cd);
  return k === '본거지' || k === '영지' || pick.natAlly;
};
// 1.4.2: Navigator 는 data/ 아래 .json·.bin 만 읽어 줌 (.png 는 거절 → 1.4.0~1.4.1 국기가 안 보였음).
// → 국기 10장을 data/flags.bin 하나로 묶고, 자리(시작, 길이)는 data/flags.json
const flagBmps = new Map();
let flagPack = null;
const flagOf = async (n) => {
  if (!n || !FLAG_FILE[n]) return null;
  if (flagBmps.has(n)) return flagBmps.get(n);
  let bmp = null;
  try {
    if (!flagPack) flagPack = Promise.all([resources.readJson('data/flags.json'), resources.readBytes('data/flags.bin')]);
    const [idx, bin] = await flagPack;
    const r = idx[FLAG_FILE[n]];
    if (r) bmp = await createImageBitmap(new Blob([bin.subarray(r[0], r[0] + r[1])], { type: 'image/png' }));
  } catch (e) { flagPack = null; bmp = null; console.warn('[pricemap] 국기 읽기 실패', n, e && e.message); }
  flagBmps.set(n, bmp);
  return bmp;
};

// 게임 화살표 (웹 arrowHtml): 12×12 칸의 화살표를 방향만큼 돌림. 모르는 방향은 색으로 ↑↓, 아니면 점
const ARROW_PATH = new Path2D('M1 4.5h5.5V1.5L11 6l-4.5 4.5v-3H1z');
const arrowOf = (c) => {
  if (!c.tr) return null;
  const col = /^#[0-9a-f]{6}$/i.test(c.col || '') ? c.col : c.tr === 'up' || c.tr === 'vup' ? '#d44b51' : c.tr === 'down' || c.tr === 'vdown' ? '#1695de' : '#7a6630';
  let deg = ARROW_DEG[c.tr];
  if (deg == null) {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(col.slice(i, i + 2), 16));
    deg = r > 150 && g < 130 && b < 130 ? -90 : b > 150 && r < 100 ? 90 : null;
  }
  return { col, deg };
};

// 칸·말주머니 크기 (CSS px, K 배 전)
const PAD_X = 6, PAD_Y = 4, GAP = 4, ROW_GAP = 3, ICON = 18, ARW = 11, CELL_H = 20;
const TAIL = 6, TAIL_DOWN = 18, EDGE = 5;   // EDGE: 그림자 들어갈 여백
const MAX_W = 256 / K, MAX_H = 128 / K;
const measure = (font, t) => { const p = new OffscreenCanvas(8, 8).getContext('2d'); p.font = font; return p.measureText(t).width; };
const cellFont = (c) => `${!c.old && c.pct >= STRONG && c.pct >= 100 ? 700 : 400} 12px ${FONT}`;
const cellW = (c) => {
  const silver = !c.old && c.pct >= SILVER;
  return (silver ? 2 : 0) + ICON + 3 + Math.ceil(measure(cellFont(c), `${c.pct}%`)) + (c.tr ? 2 + ARW : 0) + (silver ? 3 : 2);
};

// 말주머니 배치: 몇 칸·몇 줄 넣을지 (너비·높이 한도 안에서 웹처럼 한 줄 최대 3칸)
const layout = (city, cells, dir, flag) => {
  const side = dir === 'left' || dir === 'right';
  const below = dir === 'down';
  const tail = below ? TAIL_DOWN : TAIL;
  const nameW = Math.ceil(measure(`800 11px ${FONT}`, city)) + 5 + 2;
  const flagW = flag ? 3 + 1 + 4 + 18 + 1 : 0;
  const ws = cells.map(cellW);
  const roomW = MAX_W - (side ? tail + EDGE : EDGE * 2) - PAD_X * 2 - nameW - GAP - (flag ? GAP + flagW : 0);
  let cols = Math.min(3, cells.length);
  const colWidths = (n) => Array.from({ length: n }, (_, k) => Math.max(...ws.filter((_, i) => i % n === k)));
  while (cols > 1 && colWidths(cols).reduce((a, b) => a + b, 0) + (cols - 1) * 4 > roomW) cols -= 1;
  const roomH = MAX_H - (side ? EDGE * 2 : tail + EDGE) - PAD_Y * 2;
  const maxRows = Math.max(1, Math.floor((roomH + ROW_GAP) / (CELL_H + ROW_GAP)));
  const kept = cells.slice(0, cols * maxRows);
  const cw = colWidths(Math.min(cols, kept.length)).map((w, k) => Math.max(w, ...kept.filter((_, i) => i % cols === k).map(cellW)));
  const rows = Math.ceil(kept.length / cols);
  const gridW = cw.reduce((a, b) => a + b, 0) + (cw.length - 1) * 4;
  const gridH = rows * CELL_H + (rows - 1) * ROW_GAP;
  return { kept, cols, cw, rows, nameW, flagW, gridW, gridH, side, below, tail };
};

const paintTag = async (city, L, S, dir, flagBmp) => {
  const { kept: cells, cols, cw, nameW, flagW, gridW, gridH, side, below, tail } = L;
  const live = cells.filter((c) => !c.old);
  const shine = live.some((c) => c.pct >= SHINE);
  const allLow = cells.every((c) => c.pct < 100);
  const bw = PAD_X * 2 + nameW + GAP + gridW + (flagW ? GAP + flagW : 0);
  const bh = PAD_Y * 2 + gridH;
  // 꼬리 끝이 그림 가장자리 = anchor (도시 점)
  const W = side ? bw + tail + EDGE : bw + EDGE * 2;
  const H = side ? bh + EDGE * 2 : bh + tail + EDGE;
  const cv = new OffscreenCanvas(Math.round(W * K * S), Math.round(H * K * S));
  const x = cv.getContext('2d');
  x.scale(K * S, K * S);
  const bx = dir === 'right' ? tail : EDGE;
  const by = below ? tail : EDGE;
  const bg = allLow ? '#dde5ef' : shine ? '#ffefb8' : '#fff8e6';
  const tailCol = shine ? '#d99a00' : bg;
  // 말주머니 + 그림자
  x.save();
  x.shadowColor = 'rgba(0,0,0,.45)'; x.shadowBlur = allLow ? 6 : 10; x.shadowOffsetY = allLow ? 2 : 3;
  if (shine) { x.shadowColor = 'rgba(255,196,40,.75)'; x.shadowBlur = 8; x.shadowOffsetY = 0; }
  x.fillStyle = bg; rrect(x, bx, by, bw, bh, 10); x.fill();
  x.restore();
  if (shine) {
    x.save();
    rrect(x, bx, by, bw, bh, 10); x.clip();
    const g = x.createLinearGradient(bx + bw * 0.3, by, bx + bw * 0.55, by + bh);
    g.addColorStop(0, 'rgba(255,255,255,0)'); g.addColorStop(0.5, 'rgba(255,255,255,.95)'); g.addColorStop(1, 'rgba(255,255,255,0)');
    x.fillStyle = g; x.fillRect(bx, by, bw, bh);
    x.restore();
    x.strokeStyle = '#d99a00'; x.lineWidth = 2; rrect(x, bx - 1, by - 1, bw + 2, bh + 2, 11); x.stroke();
  }
  // 꼬리 (웹 ::after 6px 삼각형)
  x.fillStyle = tailCol;
  x.beginPath();
  const mx = bx + bw / 2, my = by + bh / 2;
  if (dir === 'up') { x.moveTo(mx - 6, by + bh - 0.5); x.lineTo(mx, by + bh + TAIL); x.lineTo(mx + 6, by + bh - 0.5); }
  else if (below) { x.moveTo(mx - 6, by + 0.5); x.lineTo(mx, by - tail); x.lineTo(mx + 6, by + 0.5); }
  else if (dir === 'right') { x.moveTo(bx + 0.5, my - 6); x.lineTo(bx - tail, my); x.lineTo(bx + 0.5, my + 6); }
  else { x.moveTo(bx + bw - 0.5, my - 6); x.lineTo(bx + bw + tail, my); x.lineTo(bx + bw - 0.5, my + 6); }
  x.closePath(); x.fill();
  const sep = allLow ? 'rgba(42,59,82,.2)' : 'rgba(58,42,0,.2)';
  // 도시 이름 칸 (.bcn)
  let cx0 = bx + PAD_X;
  x.textBaseline = 'middle';
  x.fillStyle = allLow ? '#3d5677' : '#6b5200';
  x.font = `800 11px ${FONT}`;
  x.fillText(city, cx0 + 1, my + 0.5);
  x.fillStyle = sep; x.fillRect(cx0 + nameW - 2 - 1, by + PAD_Y, 1, bh - PAD_Y * 2);
  cx0 += nameW + GAP;
  // 교역품 칸 (.bi)
  for (const [i, c] of cells.entries()) {
    const col = i % cols, row = Math.floor(i / cols);
    let cx = cx0;
    for (let k = 0; k < col; k++) cx += cw[k] + 4;
    const cy = by + PAD_Y + row * (CELL_H + ROW_GAP);
    const w = cellW(c);
    const silver = !c.old && c.pct >= SILVER, low = c.pct < 100;
    if (silver) {
      x.save();
      x.shadowColor = 'rgba(205,214,228,.9)'; x.shadowBlur = 5;
      const g = x.createLinearGradient(0, cy, 0, cy + CELL_H);
      g.addColorStop(0, '#f6f8fb'); g.addColorStop(1, '#c9d1dc');
      x.fillStyle = g; x.beginPath(); x.roundRect(cx, cy, w, CELL_H, [4, 4, 0, 0]); x.fill();
      x.restore();
      x.save();
      x.beginPath(); x.roundRect(cx, cy, w, CELL_H, [4, 4, 0, 0]); x.clip();
      const h = x.createLinearGradient(cx + w * 0.3, cy, cx + w * 0.6, cy + CELL_H);
      h.addColorStop(0, 'rgba(255,255,255,0)'); h.addColorStop(0.5, 'rgba(255,255,255,.95)'); h.addColorStop(1, 'rgba(255,255,255,0)');
      x.fillStyle = h; x.fillRect(cx, cy, w, CELL_H);
      x.strokeStyle = 'rgba(128,141,160,.6)'; x.lineWidth = 2; x.beginPath(); x.roundRect(cx, cy, w, CELL_H, [4, 4, 0, 0]); x.stroke();
      x.restore();
    } else if (low) {
      x.fillStyle = 'rgba(44,99,166,.1)'; rrect(x, cx, cy, w, CELL_H, 3); x.fill();
    }
    // 아래 2px 줄 (고른 교역품 색)
    x.fillStyle = c.color; x.fillRect(cx, cy + CELL_H - 2, w, 2);
    const ix = cx + (silver ? 2 : 0), iy = cy + (CELL_H - 2 - ICON) / 2;
    const icon = await iconOf(c.good);
    if (icon) {
      x.save(); rrect(x, ix, iy, ICON, ICON, 4); x.clip();
      x.drawImage(icon, ix, iy, ICON, ICON);
      x.restore();
    }
    if (c.ns) {
      // '내' 인장 11px: 아이콘 왼쪽 아래로 3px 삐져나옴, 말주머니 색 테두리 1.2px
      const nx = ix - 3, ny = iy + ICON - 8;
      x.fillStyle = silver ? '#eef1f6' : bg; rrect(x, nx - 1.2, ny - 1.2, 13.4, 13.4, 4); x.fill();
      x.fillStyle = '#4b3aa8'; rrect(x, nx, ny, 11, 11, 3); x.fill();
      x.fillStyle = '#fff'; x.font = `800 8px ${FONT}`; x.textAlign = 'center';
      x.fillText('내', nx + 5.5, ny + 6);
      x.textAlign = 'left';
    }
    // 시세 글씨 + 화살표 (.v): 오래되면 35%
    x.save();
    if (c.old) x.globalAlpha = 0.35;
    const tx = ix + ICON + 3, ty = cy + (CELL_H - 2) / 2 + 0.5;
    x.font = cellFont(c);
    x.fillStyle = low ? '#2c63a6' : allLow ? '#2a3b52' : '#3a2a00';
    const t = `${c.pct}%`;
    x.fillText(t, tx, ty);
    const a = arrowOf(c);
    if (a) {
      const ax = tx + x.measureText(t).width + 2, ay = ty - ARW / 2;
      if (a.deg == null) {
        x.fillStyle = a.col; x.beginPath(); x.arc(ax + ARW / 2, ty, 3, 0, Math.PI * 2); x.fill();
      } else {
        x.translate(ax + ARW / 2, ay + ARW / 2); x.rotate((a.deg * Math.PI) / 180); x.scale(ARW / 12, ARW / 12); x.translate(-6, -6);
        x.fillStyle = a.col; x.fill(ARROW_PATH);
      }
    }
    x.restore();
  }
  // 국기 칸 (.bally)
  if (flagW) {
    const fx = bx + bw - PAD_X - flagW;
    x.fillStyle = sep; x.fillRect(fx + 3, by + PAD_Y, 1, bh - PAD_Y * 2);
    const gx = fx + 3 + 1 + 4, gy = my - 6;
    if (flagBmp) {
      x.fillStyle = 'rgba(0,0,0,.45)'; x.fillRect(gx - 1, gy - 1, 20, 14);
      const r = flagBmp.width / flagBmp.height, want = 18 / 12;   // object-fit: cover
      let sw = flagBmp.width, sh = flagBmp.height, sx = 0, sy = 0;
      if (r > want) { sw = sh * want; sx = (flagBmp.width - sw) / 2; } else { sh = sw / want; sy = (flagBmp.height - sh) / 2; }
      x.drawImage(flagBmp, sx, sy, sw, sh, gx, gy, 18, 12);
    }
  }
  return new Uint8Array(await (await cv.convertToBlob({ type: 'image/png' })).arrayBuffer());
};
// 같은 그림은 다시 만들지 않는다 (Navigator 한 번 켤 때 그림 256장 한도, 지울 방법 없음)
// 그림 크기 (CSS px, 그리기 전에 앎): 자리 잡기(declutter)에 씀
const sizeOf = (L) => {
  const bw = PAD_X * 2 + L.nameW + GAP + L.gridW + (L.flagW ? GAP + L.flagW : 0);
  const bh = PAD_Y * 2 + L.gridH;
  return { w: (L.side ? bw + L.tail + EDGE : bw + EDGE * 2) * K, h: (L.side ? bh + EDGE * 2 : bh + L.tail + EDGE) * K };
};
const plan = async (city, allCells, ally, dir) => {
  const flagBmp = await flagOf(ally);
  const L = layout(city, allCells, dir, !!flagBmp);
  return { L, flagBmp, ...sizeOf(L) };
};
const drawTag = async (city, P, ally, dir) => {
  const { L, flagBmp } = P;
  const key = `${city}@${dir}@${flagBmp ? ally : ''}#` + L.kept.map((c) => `${c.good}|${c.pct}|${c.tr || ''}|${c.col || ''}|${c.old ? 1 : 0}|${c.ns ? 1 : 0}|${c.color}`).join(';');
  if (images.has(key)) return images.get(key);
  let S = 2, bytes = await paintTag(city, L, S, dir, flagBmp);
  if (bytes.length > 65000) { S = 1.5; bytes = await paintTag(city, L, S, dir, flagBmp); }
  if (bytes.length > 65000) { S = 1; bytes = await paintTag(city, L, S, dir, flagBmp); }
  const { imageId } = await mapLayers.putImage(bytes, { pixelRatio: S });
  images.set(key, imageId);
  return imageId;
};

// ---- 자리 잡기 (1.4.1, 2026-12-06 사용자 "확대·축소하면 말주머니가 4개→3개→2개로 제멋대로. 위치가 조금 바뀌더라도 사라지면 안 돼") ----
// Navigator 그림은 화면에서 늘 같은 크기라 축소하면 겹친다. 예전엔 collision 'hide' 로 겹친 것을 Navigator 가 숨겼다.
// 이제는 숨기지 않고(collision 'allow'), 웹 declutter 처럼 지도 배율 구간마다 미리 자리를 정한다:
// 도시 위 → 아래 → 오른쪽 → 왼쪽 중 안 겹치는 곳, 그래도 겹치면 위아래로 비켜 쌓는다 (도시 이름이 말주머니에 있어서 꼬리가 조금 어긋나도 됨).
// 구간마다 같은 자리면 한 항목으로 합친다 (minScale·maxScale). 사용자가 말주머니를 눌러 방향을 정한 도시는 그 방향 고정.
// 12-06 사용자 "너무 위잖아": 도시에서 멀리 떨어지면 안 됨 → 한 칸까지만 비켜 쌓고(그래도 겹치면 겹친 채로), 구간을 좁혀(1.25배) 배율에 따른 거리 차이를 줄임
const BAND_K = 1.25;
const BANDS = (() => { const b = []; for (let s = 0.02; s < 6; s *= BAND_K) b.push(+s.toFixed(4)); return b; })();
const MAX_CITIES = 60, MAX_ITEMS = 500, WORLD_W = 16384;
const SHIFTS = [0, -1, 1];
const rectOf = (dir, w, h) => (dir === 'up' ? [-w / 2, -h, w / 2, 0] : dir === 'down' ? [-w / 2, 0, w / 2, h] : dir === 'right' ? [0, -h / 2, w, h / 2] : [-w, -h / 2, 0, h / 2]);
const placeAll = async (rows, nextCity) => {
  // 도시마다 방향별 크기 (그림은 고른 방향만 그림 → 256장 한도 아낌)
  const cand = [];
  for (const [i, r] of rows.entries()) {
    const fixed = DIRS.includes(bubbleDir[r.city]);
    const order = fixed ? [bubbleDir[r.city]] : BELOW.has(r.city) ? ['down', 'up', 'right', 'left'] : ['up', 'down', 'right', 'left'];
    const plans = {};
    for (const d of order) plans[d] = await plan(r.city, r.cells, r.ally, d);
    cand.push({ i, r, order, plans });
    nextCity.set(`c${i}`, r.city);
  }
  // 구간마다 자리 정하기 (구간의 가장 작은 배율 = 가장 빽빽할 때 기준)
  const pick1 = BANDS.map((s) => {
    const placed = [];
    return cand.map((c) => {
      let best = null;
      for (const k of SHIFTS) {
        for (const d of c.order) {
          const { w, h } = c.plans[d];
          const [l, t, rr, b] = rectOf(d, w, h);
          const dy = k * (h + 2);
          let over = 0;
          for (const q of placed) {
            const dx = ((((c.r.pos.x - q.x) % WORLD_W) + WORLD_W * 1.5) % WORLD_W - WORLD_W / 2) * s;
            const ddy = (c.r.pos.y - q.y) * s + dy - q.dy;
            const ox = Math.min(dx + rr, q.r) - Math.max(dx + l, q.l), oy = Math.min(ddy + b, q.b) - Math.max(ddy + t, q.t);
            if (ox > 0 && oy > 0) over += ox * oy;
          }
          if (!best || over < best.over - 1) best = { d, k, dy, over, l, t, r: rr, b };
          if (over === 0) break;
        }
        if (best.over === 0) break;
      }
      placed.push({ x: c.r.pos.x, y: c.r.pos.y, dy: best.dy, l: best.l, t: best.t, r: best.r, b: best.b });
      return { d: best.d, k: best.k };
    });
  });
  const items = [];
  for (const c of cand) {
    const { r, i } = c;
    const hover = `${r.city} · ${r.cells.map((x) => `${x.good} ${x.pct}%${x.ns ? '(내)' : ''}`).join(' · ')} · ${ago(Math.min(...r.cells.map((x) => x.age)))}`.slice(0, 80);
    // 같은 자리가 이어지는 구간을 하나로
    const runs = [];
    BANDS.forEach((s, bi) => {
      const p = pick1[bi][i], last = runs.at(-1);
      // 비켜 쌓은(k≠0) 자리는 구간을 합치지 않는다: 옮긴 거리를 세계 좌표로 주므로 배율이 커질수록 화면에서 멀어짐
      // (12-06 사용자 "너무 위잖아": 합친 구간 끝 배율에서 6배 넘게 떠 있었음)
      if (last && last.d === p.d && last.k === 0 && p.k === 0) last.to = bi; else runs.push({ d: p.d, k: p.k, from: bi, to: bi });
    });
    for (const [ri, run] of runs.entries()) {
      if (items.length >= MAX_ITEMS) break;
      const minScale = run.from === 0 ? 0.001 : BANDS[run.from];
      const maxScale = run.to === BANDS.length - 1 ? 64 : BANDS[run.to + 1] * 0.9999;
      const P = c.plans[run.d];
      // 비켜 쌓은 만큼 점을 옮김: 구간 첫 배율에서 k 칸 (배율이 커지면 간격도 넓어져 안 겹침)
      const dyWorld = run.k ? (run.k * (P.h + 2)) / (BANDS[run.from] * Math.sqrt(BAND_K)) : 0;
      const common = { itemId: `c${i}_${ri}`, point: { x: r.pos.x, y: Math.max(0, Math.min(8192, r.pos.y + dyWorld)) }, hoverText: hover, minScale, maxScale };
      let image = null;
      if (!imageFull) {
        try { image = await drawTag(r.city, P, r.ally, run.d); } catch (e) {
          if (e?.code === 'mapLayers.imageLimit') imageFull = true; else throw e;
        }
      }
      // 그림 한도(Navigator 한 번 켤 때 256장)를 넘으면 글자로
      items.push(image
        ? { ...common, kind: 'sprite', image, anchor: ANCHOR[run.d], collision: 'allow', actionId: 'bubble-move' }
        : { ...common, kind: 'label', text: `${r.city} · ${r.cells.map((x) => `${x.good} ${x.pct}%`).join(' ')}`, color: r.cells.every((x) => x.old) ? '#8fa1b2' : '#ffcf6b' });
    }
  }
  return items;
};

const fetchCities = async (server) => {
  const path = `/servers/${encodeURIComponent(server)}/cities.json`;
  if (typeof network.requestBytes === 'function') {
    const r = await network.requestBytes(dbEp(), { path, method: 'GET' });
    if (r.status !== 200) { dbNext(); throw Object.assign(new Error('http'), { code: `HTTP ${r.status}` }); }
    return JSON.parse(new TextDecoder().decode(r.bytes)) || {};
  }
  const r = await network.request(dbEp(), { path, method: 'GET' });
  if (r.status !== 200) { dbNext(); throw Object.assign(new Error('http'), { code: `HTTP ${r.status}` }); }
  return JSON.parse(r.body) || {};
};

// ---- 실시간 (0.12.0): Firebase SSE 로 그 서버 cities 를 받아, 바뀌면 0.3초 안에 다시 그림 ----
const setPath = (tree, path, val) => {
  const parts = String(path || '/').split('/').filter(Boolean);
  if (!parts.length) return val && typeof val === 'object' ? val : {};
  const root = tree && typeof tree === 'object' ? tree : {};
  let o = root;
  for (const p of parts.slice(0, -1)) { if (!o[p] || typeof o[p] !== 'object') o[p] = {}; o = o[p]; }
  const last = parts.at(-1);
  if (val === null) delete o[last]; else o[last] = val;
  return root;
};
const live = { srv: null, h: null, tree: {}, ok: false, failAt: 0, opening: false };
let soon = 0;
const refreshSoon = () => { if (!soon) soon = setTimeout(() => { soon = 0; void refresh(); }, 300); };
const closeLive = () => { const h = live.h; live.h = null; live.srv = null; live.ok = false; live.tree = {}; if (h) void Promise.resolve(h.close()).catch(() => {}); };
const ensureLive = async (server) => {
  if (live.opening || (live.srv === server && live.h)) return;
  closeLive();
  if (!server || typeof network.openStream !== 'function' || Date.now() - live.failAt < 10000) return;
  live.opening = true;
  live.srv = server;
  try {
    const h = await network.openStream(dbEp(), { path: `/servers/${encodeURIComponent(server)}/cities.json` }, (m) => {
      if (live.srv !== server) return;
      if (m.kind === 'state') {
        if (m.state !== 'open') live.ok = false;
        if (m.state === 'closed') { live.h = null; live.srv = null; live.failAt = Date.now(); dbNext(); }
        return;
      }
      if (m.event === 'cancel' || m.event === 'auth_revoked') { closeLive(); live.failAt = Date.now(); dbNext(); return; }
      if (m.event !== 'put' && m.event !== 'patch') return;
      let msg;
      try { msg = JSON.parse(m.data); } catch { return; }
      if (m.event === 'put') live.tree = setPath(live.tree, msg.path, msg.data);
      else for (const [k, v] of Object.entries(msg.data || {})) live.tree = setPath(live.tree, `${msg.path || ''}/${k}`, v);
      live.ok = true;
      if (pick.goods.length) refreshSoon();
    });
    if (live.srv === server) live.h = h; else void Promise.resolve(h.close()).catch(() => {});
  } catch {
    live.srv = null;
    live.failAt = Date.now();
    dbNext();
  } finally {
    live.opening = false;
  }
};

const clearLayer = async () => {
  if (!shown) return;
  shown = false;
  try { await mapLayers.remove(LAYER); } catch { /* 이미 없음 */ }
};

// 1.4.3: 모듈 전원 (storage ui.off, pipe.js 가 알려 줌). 끄면 말풍선을 지우고 실시간 연결도 닫는다
let powerOff = false;
export const setMapPower = (off) => {
  if (off === powerOff) return;
  powerOff = off;
  void refresh();
};

const refresh = async () => {
  if (busy) { again = true; return; }
  busy = true;
  try {
    if (powerOff) {
      closeLive();
      await clearLayer();
      await setStatus({ state: 'power-off' });
      return;
    }
    const want = pick.goods.filter((g) => goods.has(g));
    const server = pick.server === 'auto' || !pick.server ? liveServer : pick.server;
    if (!want.length) {
      await clearLayer();
      await setStatus({ state: 'off', server, live: liveServer });
      return;
    }
    if (!server) {
      await clearLayer();
      await setStatus({ state: 'no-server', goods: want, live: liveServer });
      return;
    }
    void ensureLive(server);
    const realtime = live.ok && live.srv === server;
    const data = realtime ? live.tree : await fetchCities(server);
    const min = pick.min;
    const now = Date.now() / 1000;
    const wantSet = new Set(want);
    const per = [];       // 도시마다 { city, pos, cells:[{good,pct,tr,price,by,age,old}] }
    const count = {};     // 교역품 → 넘는 도시 수
    for (const [ck, cd] of Object.entries(data)) {
      const city = unkey(ck);
      const pos = cities.get(city);
      if (!pos || !cd || !cd.prices) continue;
      if (!pick.sph.includes(pos.s) || !natOk(city, cd)) continue;   // 1.4.7: 고른 문화권·국가 밖 도시는 말풍선 없음 (웹과 같음)
      const cells = [];
      for (const [gk, gv] of Object.entries(cd.prices)) {
        const good = unkey(gk), p = gv && bestSell(gv, now, pick.exp * 60);
        if (!wantSet.has(good) || !p || typeof p.pct !== 'number' || p.pct < min) continue;   // 0.12.0: 패널의 'n% 이상' (기본 100, 웹과 같음)
        if (pick.pref && !prefOk(good, pos.s)) continue;
        const age = now - (p.at || 0);
        if (age > pick.exp * 60 || age < -300) continue;
        const cat = goods.get(good)?.c;
        const ns = pick.ns && !!cat && !!shopCats.get(city)?.has(cat);
        cells.push({ good, pct: p.pct, tr: p.tr, col: p.col, color: SERIES[pick.goods.indexOf(good)] || '#93a6c2', price: priceOk(p) ? p.price : undefined, by: p.by, age: Math.max(0, age), old: age > OLD_S, ns });
        count[good] = (count[good] || 0) + 1;
      }
      if (!cells.length) continue;
      cells.sort((a, b) => b.pct - a.pct || a.age - b.age);
      per.push({ city, pos, cells, ally: pick.ally !== false ? allyOf(city, cd) : null });   // 1.4.2: 패널 '동맹항 표시'
    }
    // 새 시세가 있는 도시 먼저, 그다음 높은 % 순 (겹치면 뒤의 것이 숨으므로 중요한 것을 앞에)
    per.sort((a, b) => (a.cells.every((c) => c.old) - b.cells.every((c) => c.old)) || b.cells[0].pct - a.cells[0].pct);
    // 0.16.1: 다 그린 뒤 한꺼번에 바꿈 (그리는 동안 누르면 엉뚱한 도시를 찾던 틈 막기)
    const nextCity = new Map();
    const items = pick.show ? await placeAll(per.slice(0, MAX_CITIES), nextCity) : [];
    itemCity.clear();
    for (const [k, v] of nextCity) itemCity.set(k, v);
    revision += 1;
    if (items.length) {
      await mapLayers.upsert({ layerId: LAYER, revision, zIndex: 0, items });
      shown = true;
    } else {
      await clearLayer();
    }
    await setStatus({
      state: 'shown', goods: want, server, live: liveServer, min, realtime, cities: per.length, count, textOnly: imageFull, hidden: !pick.show,
      // 0.16.2: 패널에서 도시마다 말풍선 방향 버튼을 보이므로 지금 방향(dir)도 넣고 40곳까지
      top: per.slice(0, 40).map((r) => ({ city: r.city, dir: dirOf(r.city), cells: r.cells.slice(0, 3).map((c) => ({ good: c.good, pct: c.pct, tr: c.tr || '', age: Math.round(c.age), ns: c.ns })) })),
    });
  } catch (e) {
    await setStatus({ state: 'error', goods: pick.goods, code: String(e?.code || e?.message || e).slice(0, 80), live: liveServer });
  } finally {
    busy = false;
    if (again) { again = false; void refresh(); }
  }
};

// 패널 '말풍선 위치 초기화' 가 map.bubbleDir 을 지우면 다시 그림
const applyBubbleDir = (v) => {
  const next = v && typeof v === 'object' ? v : {};
  if (JSON.stringify(next) === JSON.stringify(bubbleDir)) return;
  bubbleDir = { ...next };
  void refresh();
};

const applyPick = (v) => {
  const list = Array.isArray(v?.goods) ? v.goods : v?.good ? [v.good] : [];
  const next = {
    goods: [...new Set(list.map(String))].slice(0, MAX_GOODS),
    server: SERVERS.includes(v?.server) ? v.server : 'auto',
    ns: v?.ns !== false,
    ally: v?.ally !== false,
    min: Number.isFinite(+v?.min) && v?.min !== null && v?.min !== '' ? Math.max(50, Math.min(300, Math.round(+v.min))) : 100,
    show: v?.show !== false,
    exp: Number.isFinite(+v?.exp) && +v.exp > 0 ? Math.max(1, Math.min(1440, Math.round(+v.exp))) : EXP_DEF,
    sph: sphOf(v),
    nat: Array.isArray(v?.nat) ? NATIONS.filter((x) => v.nat.includes(x)) : NATIONS,
    natAlly: v?.natAlly !== false,
    natNpc: v?.natNpc !== false,
    pref: v?.pref !== false,
  };
  if (JSON.stringify(next) === JSON.stringify(pick)) return;
  pick = next;
  void refresh();
};

/** sidecar 에서 받은 message (kind server·trade) 로 접속 서버를 안다 */
export const noteSidecar = (data) => {
  const s = data && (data.kind === 'server' || data.kind === 'trade') ? data.server : undefined;
  if (s === undefined || !SERVERS.includes(s) || s === liveServer) return;
  liveServer = s;
  void storage.batch({ operations: [{ kind: 'set', key: 'map.lastServer', value: s }] }).catch(() => {});
  if (pick.server === 'auto') void refresh();
};

export const startPriceMap = async () => {
  try {
    await loadData();
  } catch (e) {
    await setStatus({ state: 'error', code: `자료 읽기 실패 · ${e?.code || e}` });
    return () => {};
  }
  try {
    const snap = await storage.getSnapshot();
    const last = snap.values['map.lastServer'];
    if (!liveServer && SERVERS.includes(last)) liveServer = last;
    const bd = snap.values['map.bubbleDir'];
    if (bd && typeof bd === 'object') bubbleDir = { ...bd };
    applyPick(snap.values['map.pick']);
  } catch { /* 처음 */ }
  let unsub = () => {};
  try {
    unsub = await storage.subscribe((s) => { applyBubbleDir(s.values['map.bubbleDir']); applyPick(s.values['map.pick']); });
  } catch { /* 아래 poll 로 */ }
  const poll = setInterval(() => { void storage.get('map.pick').then(applyPick).catch(() => {}); void storage.get('map.bubbleDir').then(applyBubbleDir).catch(() => {}); }, POLL_MS);
  // 실시간이 안 될 때만 2초마다 다시 받음. 실시간이어도 1분마다 다시 그려 '1시간 넘음' 빛바램을 맞춘다
  let tick = 0;
  const timer = setInterval(() => { tick += 1; if (pick.goods.length && (!live.ok || tick % 30 === 0)) void refresh(); }, REFRESH_MS);
  // 말풍선 누르기 → 다음 자리로
  // 0.16.1 (사용자 11-24 "안되는데?"): 0.16.0 은 layerId·itemId 가 정확히 같을 때만 받아 조용히 무시했다.
  // Navigator 가 id 앞에 모듈 이름 등을 붙여 줘도 받도록 끝부분으로 맞추고, 마지막 클릭을 storage `map.lastAct` 에 남겨 패널에 보인다
  const noteAct = (v) => { void storage.batch({ operations: [{ kind: 'set', key: 'map.lastAct', value: { ...v, at: Date.now() } }] }).catch(() => {}); };
  let unAct = () => {};
  try {
    unAct = await actions.subscribe((inv) => {
      const mi = inv?.mapItem;
      const seen = { source: String(inv?.source ?? ''), action: String(inv?.actionId ?? ''), layer: String(mi?.layerId ?? ''), item: String(mi?.itemId ?? '') };
      if (!String(inv?.actionId ?? '').endsWith('bubble-move')) { noteAct({ ...seen, ok: false, why: '다른 action' }); return; }
      if (!mi) { noteAct({ ...seen, ok: false, why: '어느 말풍선인지 안 옴' }); return; }
      if (mi.layerId && !String(mi.layerId).endsWith(LAYER)) { noteAct({ ...seen, ok: false, why: '다른 layer' }); return; }
      const m = /(c\d+)(?:_\d+)?$/.exec(String(mi.itemId ?? ''));
      const city = m && itemCity.get(m[1]);
      if (!city) { noteAct({ ...seen, ok: false, why: '도시를 못 찾음' }); return; }
      const dir = DIRS[(DIRS.indexOf(dirOf(city)) + 1) % DIRS.length];
      bubbleDir = { ...bubbleDir, [city]: dir };
      noteAct({ ...seen, ok: true, city, dir });
      void storage.batch({ operations: [{ kind: 'set', key: 'map.bubbleDir', value: bubbleDir }] }).catch(() => {});
      void refresh();
    });
    noteAct({ ok: null, why: '클릭 기다리는 중' });
  } catch (e) { noteAct({ ok: false, why: `클릭 받기 실패 · ${String(e?.code || e?.message || e).slice(0, 60)}` }); }
  void refresh();
  return () => { unsub(); unAct(); clearInterval(poll); clearInterval(timer); closeLive(); };
};
