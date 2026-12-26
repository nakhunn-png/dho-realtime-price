// 패널 '남만무역' 탭 (0.11.0, 2026-11-23 사용자 "navigator 패널에서 남만 그래프를 보여줄 수 있나?").
// 공유 서버 `servers/{서버}/nanban` 을 읽어 웹 지도 남만무역 패널과 같은 모양으로 보여 준다:
// 문화권별 도시(상태 아이콘) → 고른 도시의 분류 20개 막대 + 지금 틱 → 줄을 누르면 점 11개 꺾은선 (15분 간격).
// 15분 넘은 자료는 흐리게, 3시간 넘으면 '—' (웹과 같음).
// 0.11.2 (2026-11-24 사용자 "5초도 느려, 2초가 한계"): 웹처럼 실시간 — network.stream 으로 Firebase SSE 를 받아 바뀌면 바로 그린다.
//   stream 이 안 열리면(옛 Navigator·연결 끊김) 2초마다 다시 읽기로 대신한다 (분당 30회, 한도 60).
// (옛 0.11.1: 남만 탭이 보일 때만 5초마다 다시 읽음 (0.11.1, 2026-11-23 사용자: 60초라 웹보다 상태이상이 늦게 바뀜. network 분당 60회 한도 안 = 12회/분, 응답은 서버 하나의 nanban 만).
import { network, resources, storage } from '@dho/sdk';

// 복제 DB (2026-12-05): 무료 DB 동시 연결은 프로젝트마다 100개라, 시세 읽기는 같은 내용을 담은 B~E(rtdb2~5) 중 하나에서 한다.
// (1.3.0~1.4.0 은 B~E 무작위부터 읽었음. 아래 1.4.1 참고)
// 1.4.1 (2026-12-06 사용자 "웹은 말풍선 5개, 네비는 2개, 위치도 다름"): 3.48 이전 감지기·1.3.0 이전 모듈은 A 에만 올려서
// 복제 DB 에는 최근 시세 대부분이 없다 (헬레네 6시간 안 226개 중 170개가 A 에만). 웹처럼 A 부터 읽고, A 가 거절할 때만 B~E,
// 복제 DB 로 넘어갔으면 1분 뒤 다시 A 를 시도한다
const DB_EPS = ['rtdb', 'rtdb2', 'rtdb3', 'rtdb4', 'rtdb5'];
let dbAt = 0, dbMoved = 0;
const dbEp = () => { if (dbAt && Date.now() - dbMoved > 60_000) dbAt = 0; return DB_EPS[dbAt]; };
const dbNext = () => { dbAt = (dbAt + 1) % DB_EPS.length; dbMoved = Date.now(); };
const $ = (id) => document.getElementById(id);
const MENU = [['일본', ['에도', '사카이', '나가사키']], ['화남', ['마카오', '항주', '운대산', '천주', '중경']], ['조선', ['한양', '부산', '포항']], ['대만', ['안평', '단수이']]];
const KINDS = ['식료품', '조미료', '주류', '기호품', '향신료', '의약품', '섬유', '직물', '염료', '귀금속', '광석', '향료', '보석', '가축', '무기류', '총포류', '미술품', '공예품', '공업품', '잡화'];
const FIRST = ['식료품', '공예품', '잡화', '보석'];
const ORDER = [...FIRST, ...KINDS.filter((k) => !FIRST.includes(k))];   // 웹 기본 순서
const ICON = { 전쟁: 'war', 가뭄: 'drought', 수해: 'flood', 냉해: 'cold', 불경기: 'slump', 호경기: 'boom', '조선 특수수요': 'joseon', 축제: 'festival' };
// 도시 상태 → 유리한 분류 (웹 NB_GOOD 과 같음)
const GOOD = { 전쟁: ['의약품', '섬유', '무기류'], 가뭄: ['염료', '향료', '향신료'], 수해: ['귀금속', '무기류', '총포류'], 냉해: ['식료품', '조미료', '기호품'],
  불경기: [], 호경기: 'all', '조선 특수수요': ['섬유', '직물', '공업품'], 축제: ['주류', '식료품', '기호품'] };
const STALE_MIN = 15, EVERY_MS = 2000;
const expM = () => globalThis.__rtNbExpM || 180;   // 1.4.7: 패널 설정 '사라지는 시간 · 남만' (분, 기본 180 = 예전 3시간)
let lastTry = 0;   // 실패해도 2초는 쉰다 (한도)

const iconUrl = (v) => (ICON[v] ? new URL(`./nanban/${ICON[v]}.png`, import.meta.url).href : null);
const unkey = (s) => s.replace(/%([0-9A-F]{2})/gi, (_, h) => String.fromCharCode(parseInt(h, 16)));
const ageMin = (at) => (Date.now() / 1000 - (at || 0)) / 60;
const agoText = (m) => (m < 1 ? '방금' : m < 60 ? `${Math.floor(m)}분 전` : `${Math.floor(m / 60)}시간 전`);
const grade = (t) => (t <= 20 ? 1 : t <= 40 ? 2 : t <= 60 ? 3 : t <= 80 ? 4 : 5);
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

let data = {};          // 도시 → { state:{v,at}, cats:{분류:{pts,at}} }
let server = 'auto', live = null, city = null, open = new Set(), loadedAt = 0, busy = false, err = null;
const srv = () => (server === 'auto' ? live : server);

const fetchNanban = async (s) => {
  const path = `/servers/${encodeURIComponent(s)}/nanban.json`;
  if (typeof network.requestBytes === 'function') {
    const r = await network.requestBytes(dbEp(), { path, method: 'GET' });
    if (r.status !== 200) { dbNext(); throw Object.assign(new Error('http'), { code: `HTTP ${r.status}` }); }
    return JSON.parse(new TextDecoder().decode(r.bytes)) || {};
  }
  const r = await network.request(dbEp(), { path, method: 'GET' });
  if (r.status !== 200) { dbNext(); throw Object.assign(new Error('http'), { code: `HTTP ${r.status}` }); }
  return JSON.parse(r.body) || {};
};

// 받은 원래 모양(키는 공유 서버 키) → data
const applyRaw = (raw) => {
  data = {};
  for (const [ck, cv] of Object.entries(raw || {})) {
    if (!cv || typeof cv !== 'object') continue;
    const cats = {};
    for (const [kk, kv] of Object.entries(cv.cats || {})) if (kv && Array.isArray(kv.pts)) cats[unkey(kk)] = kv;
    data[unkey(ck)] = { state: cv.state || null, cats };
  }
  if (!city || !data[city]) city = pickCity();
};

// ---- 실시간 (network.stream, Firebase SSE: event put/patch, data = {path, data}) ----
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
let stream = null, streamSrv = null, streamOk = false, streamFailAt = 0;
let redraw = 0;
const renderSoon = () => { if (!redraw) redraw = setTimeout(() => { redraw = 0; render(); }, 80); };
const closeLive = () => { const h = stream; stream = null; streamSrv = null; streamOk = false; if (h) void Promise.resolve(h.close()).catch(() => {}); };
let opening = false;
const openLive = async () => {
  if (globalThis.__rtOff) { closeLive(); return; }   // 1.4.3 모듈 꺼짐
  const s = srv();
  if (opening || (s === streamSrv && stream)) return;
  closeLive();
  if (!s || typeof network.openStream !== 'function' || Date.now() - streamFailAt < 10000) return;
  opening = true;
  streamSrv = s;
  let tree = {};
  try {
    const h = await network.openStream(dbEp(), { path: `/servers/${encodeURIComponent(s)}/nanban.json` }, (m) => {
      if (streamSrv !== s) return;
      if (m.kind === 'state') {
        streamOk = m.state === 'open' && streamOk;
        if (m.state === 'closed') { stream = null; streamSrv = null; streamFailAt = Date.now(); dbNext(); }
        renderSoon();
        return;
      }
      if (m.event === 'cancel' || m.event === 'auth_revoked') { closeLive(); streamFailAt = Date.now(); dbNext(); return; }
      if (m.event !== 'put' && m.event !== 'patch') return;
      let msg;
      try { msg = JSON.parse(m.data); } catch { return; }
      if (m.event === 'put') tree = setPath(tree, msg.path, msg.data);
      else for (const [k, v] of Object.entries(msg.data || {})) tree = setPath(tree, `${msg.path || ''}/${k}`, v);
      streamOk = true;
      applyRaw(tree);
      loadedAt = Date.now();
      err = null;
      renderSoon();
    });
    if (streamSrv === s) stream = h; else void Promise.resolve(h.close()).catch(() => {});
  } catch (e) {
    streamSrv = null;
    streamFailAt = Date.now();
    err = e?.code || String(e);
    renderSoon();
  } finally {
    opening = false;
  }
};

const load = async () => {
  if (globalThis.__rtOff) return;   // 1.4.3 모듈 꺼짐
  const s = srv();
  if (!s || busy) { render(); return; }
  busy = true;
  lastTry = Date.now();
  try {
    const raw = await fetchNanban(s);
    if (!streamOk) applyRaw(raw);   // 실시간이 먼저 왔으면 그쪽이 더 새 것
    loadedAt = Date.now();
    err = null;
  } catch (e) {
    err = e?.code || String(e);
  } finally {
    busy = false;
    render();
  }
};

// 처음 고를 도시: 가장 최근에 읽힌 그래프가 있는 도시
const pickCity = () => {
  let best = null, at = -1;
  for (const [c, d] of Object.entries(data)) for (const k of Object.values(d.cats)) if ((k.at || 0) > at) { at = k.at || 0; best = c; }
  return best || city || '에도';
};

const stateEl = (st) => {
  const span = el('span', 'nbSt');
  if (!st || !st.v) { span.classList.add('none'); span.textContent = '미수집'; return span; }
  if (st.v === '평상') { span.classList.add('calm'); span.textContent = '평상'; return span; }
  const u = iconUrl(st.v);
  if (u) { const i = el('img', 'nbIco'); i.src = u; i.alt = st.v; i.title = st.v; span.append(i); } else span.textContent = st.v;
  return span;
};

// 꺾은선 + 점마다 틱 숫자 (웹 nbSpark 과 같은 그림)
const spark = (pts, w = 340, h = 96) => {
  const p = 8, fs = 10;
  const xl = p + 6, xr = w - p - 6;
  const x = (i) => xl + (i * (xr - xl)) / (pts.length - 1), y = (v) => h - p - (v * (h - 2 * p)) / 100;
  const ny = (v) => { const b = y(v) + 3 + fs; return b <= h - p - 1 ? b : y(v) - 5; };
  const line = pts.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join('');
  const nums = pts.map((v, i) => `<text x="${x(i).toFixed(1)}" y="${ny(v).toFixed(1)}" text-anchor="middle" stroke="#0d1a2e" stroke-width="2.5" paint-order="stroke" fill="currentColor" fill-opacity="${i === pts.length - 1 ? 1 : 0.75}" font-size="${fs}"${i === pts.length - 1 ? ' font-weight="700"' : ''}>${v}</text>`).join('');
  return `<svg class="nbSpark" viewBox="0 0 ${w} ${h}" width="100%" height="${h}" preserveAspectRatio="none" aria-label="재고 변동 (15분 간격)">
    <path d="M${p} ${p}V${h - p}H${w - p}" fill="none" stroke="currentColor" stroke-opacity=".35"/>
    <path d="M${p} ${y(50).toFixed(1)}H${w - p}" stroke="currentColor" stroke-opacity=".18" stroke-dasharray="4 4"/>
    <path d="${line}" fill="none" stroke="#fff" stroke-width="2"/>${pts.map((v, i) => `<circle cx="${x(i).toFixed(1)}" cy="${y(v).toFixed(1)}" r="3" fill="#fff"/>`).join('')}
    <text x="${2 * p}" y="14" fill="#fff" font-size="11">지금 ${pts.at(-1)}틱</text>${nums}</svg>`;
};

// ---- 추천 교역품 (0.15.0, 2026-11-24 사용자 "추천 교역품도 뜨면 좋겠어") — 웹 app.js nbJudge 와 같은 규칙 ----
// 점수 = 가치표 값 (그 도시 상태이상의 유리한 분류면 ×2). 점수 구간마다 추천·애매 틱 기준 (알렉산드라이트는 기준 ×1.2).
// 클 수 n: 주는 물건은 1클당 1,500개 = 그 분류 +2.14틱으로 보고, 마지막 캐릭이 교환할 때 틱(지금 + 2.14×(n-1), 반올림)으로 판정.
// 웹의 '가져올 교역품'(1클 = 그 분류 -4틱) 판정은 패널에 없음. 재고를 모르는 분류는 추천하지 않음
// 2026-12-11: 구간·×1.2·1,300·개수·추천 제외는 웹과 같은 data/nanban_rules.json 에서 읽는다 (빌드 때 web/data 에서 복사)
let TIERS = [], TICK_X = {}, NO_REC = new Map();
// 2026-11-25 사용자: 700개 = 1틱, 1클에 1,500개 주기 → 주는 분류 +2.14틱. 판정 틱은 반올림한 정수 (웹 app.js 와 같음)
// 2026-11-27 사용자: 평균 1,800개 주기 → +2.57틱/클. 화살표 뒤는 소수 한 자리(tv), 판정은 반올림 정수(tl)
let VAL_MIN = 1300, GIVE = 1800 / 700;
const CLI_MAX = 4;
const setRules = (r) => {
  if (!r || !Array.isArray(r.tiers)) return;
  TIERS = r.tiers.map(([min, rec, amb]) => [(s) => s >= min, rec, amb]);
  TICK_X = r.tickX || {}; VAL_MIN = r.valMin ?? VAL_MIN; NO_REC = new Map(Object.entries(r.noRec || {}));
  GIVE = (r.giveN || 1800) / (r.perTick || 700);
};
const LABEL = { rec: '추천', amb: '애매', no: '비추천' };
const K_ORDER = { rec: 0, amb: 1, no: 2 };
let VAL = null, NB_GOODS = null;
let cli = 2, incNb = false, recFold = false, searchOn = false;
const nationOf = (c) => (MENU.find(([, cs]) => cs.includes(c)) || [null])[0];
const tickNow = (d, k) => { const c = d.cats[k]; return c && Array.isArray(c.pts) && c.pts.length && ageMin(c.at) <= expM() ? c.pts.at(-1) : null; };
const isNbGood = (n) => {
  if (!NB_GOODS && VAL) { NB_GOODS = new Set(); for (const by of Object.values(VAL)) for (const l of Object.values(by)) for (const x of l) if (x[4]) NB_GOODS.add(x[0]); }
  return !!NB_GOODS && NB_GOODS.has(n);
};
const judge = (d, c, v, name) => {
  const g = GOOD[d.state?.v], x2 = g === 'all' || (Array.isArray(g) && g.includes(c));
  const s = x2 ? v * 2 : v, t = tickNow(d, c), tx = TICK_X[name] || 1;
  const tr = t == null ? null : Math.min(100, t + GIVE * (cli - 1));
  const tl = tr == null ? null : Math.round(tr), tv = tr == null ? null : Math.round(tr * 10) / 10;
  const tier = TIERS.find(([f]) => f(s));
  const k = !tier || t == null ? 'no' : tl <= tier[1] * tx ? 'rec' : tl <= tier[2] * tx ? 'amb' : 'no';
  return { k, s, x2, t, tl, tv };
};
const recRows = (c) => {
  const d = data[c], by = VAL && VAL[nationOf(c)];
  if (!d || !by) return [];
  const out = [];
  for (const [cat, list] of Object.entries(by)) for (const x of list) {
    if (!incNb && isNbGood(x[0])) continue;
    if (NO_REC.has(x[0])) continue;   // 은식기 등 (nanban_rules.json noRec)
    const j = judge(d, cat, x[1], x[0]);
    if (j.s >= VAL_MIN && j.t != null && j.k !== 'no') out.push({ cat, name: x[0], ...j });
  }
  return out.sort((a, b) => K_ORDER[a.k] - K_ORDER[b.k] || b.s - a.s);
};
const sweptCity = new Set();
const saveRec = () => { void storage.batch({ operations: [{ kind: 'set', key: 'nb.rec', value: { cli, incNb, fold: recFold } }] }).catch(() => {}); };
const renderRec = () => {
  const box = $('nbRec');
  box.replaceChildren();
  if (!city) return;
  const head = el('div', 'nbRecHead');
  // 0.16.0 (사용자 "필요 없는 사람은 접을 수 있게"): 제목을 누르면 접기·펼치기 (storage nb.rec.fold)
  // 0.16.3 (사용자 "눌러야 한다는 인식이 직관적으로 들지 않음"): 버튼 모양 + 개수 + '펼치기/접기' 글자, 접혀 있으면 빛이 두 번 지나감
  const rowsN = VAL ? recRows(city).length : null;
  const ttl = el('button', `nbRecTtl${recFold ? ' shut' : ''}${recFold && !sweptCity.has(city) ? ' sweep' : ''}`);
  if (recFold) sweptCity.add(city);   // 실시간으로 자주 다시 그려도 빛은 도시마다 처음 한 번만
  ttl.type = 'button';
  ttl.title = recFold ? '눌러서 추천 교역품 펼치기' : '눌러서 접기';
  ttl.setAttribute('aria-expanded', String(!recFold));
  ttl.append(el('i', 'chev', '▾'), el('span', 'lbl', '추천 교역품'));
  if (rowsN !== null) ttl.append(el('span', 'cnt', `${rowsN}개`));
  ttl.append(el('span', 'act', recFold ? '펼치기' : '접기'));
  ttl.addEventListener('click', () => { recFold = !recFold; saveRec(); render(); });
  head.append(ttl);
  box.classList.toggle('fold', recFold);
  const step = el('span', 'nbStep');
  step.title = '몇 클라이언트(캐릭)로 바꿀지. 주는 물건은 1클당 1,800개 = 그 분류 재고 약 +2.6틱으로 보고 마지막 캐릭 때 기준으로 판정';
  const btn = (txt, d, off) => { const b = el('button', null, txt); b.type = 'button'; b.disabled = off; b.addEventListener('click', () => { cli = Math.max(1, Math.min(CLI_MAX, cli + d)); saveRec(); render(); }); return b; };
  step.append(btn('−', -1, cli <= 1), el('b', null, `${cli}클`), btn('+', 1, cli >= CLI_MAX));
  const lab = el('label', 'nbInc');
  const cb = el('input'); cb.type = 'checkbox'; cb.checked = incNb;
  cb.addEventListener('change', () => { incNb = cb.checked; saveRec(); render(); });
  lab.append(cb, document.createTextNode('남만교역품 포함'));
  head.append(step, lab);
  box.append(head);
  if (recFold) return;
  if (!VAL) { box.append(el('p', 'hint', '가치표를 불러오는 중…')); return; }
  const rows = recRows(city);
  if (!rows.length) { box.append(el('p', 'hint', Object.keys(data[city]?.cats || {}).length ? '조건에 맞는 교역품이 없어요 (재고가 높거나 아직 안 읽은 분류)' : '이 도시 재고를 아직 몰라요 · 남만무역정보 창을 열면 올라갑니다')); return; }
  const list = el('div', 'nbRecList');
  for (const r of rows) {
    const line = el('div', `nbRecRow ${r.k}`);
    const u = globalThis.__rtGoodsIcon?.(r.name);
    if (u) { const i = el('img', 'ic'); i.src = u; i.alt = ''; line.append(i); } else line.append(el('i', 'ic'));
    const nm = el('span', 'nm', r.name);
    nm.append(el('small', null, ` ${r.cat}`));
    const sc = el('span', 'sc', r.s.toLocaleString('ko-KR'));
    if (r.x2) { sc.append(el('i', 'x2', '×2')); sc.title = '상태이상 유리한 분류라 가치 ×2'; }
    line.append(nm, sc, el('span', 'tk', cli > 1 && r.tv !== r.t ? `${r.t}→${r.tv.toFixed(1)}틱` : `${r.t}틱`), el('span', `pill ${r.k}`, LABEL[r.k]));
    list.append(line);
  }
  box.append(list);
};

// ---- 추천 여부 검색 (0.16.0) ----
// 검색 칸(#nbQ)은 한 번만 만들고 결과(#nbSearchOut)만 다시 그린다 (실시간으로 다시 그려도 입력이 끊기지 않게)
const findVal = (c, name) => {
  const by = VAL && VAL[nationOf(c)];
  if (!by) return null;
  for (const [cat, list] of Object.entries(by)) for (const x of list) if (x[0] === name) return { cat, x };
  return null;
};
const whyText = (r) => {
  if (NO_REC.has(r.name)) return NO_REC.get(r.name);
  if (r.s < VAL_MIN) return `점수가 낮아요 (${VAL_MIN.toLocaleString('ko-KR')} 미만)`;
  if (r.t == null) return '이 분류 재고를 몰라요 (3시간 안 자료 없음)';
  if (r.k === 'rec') return '재고가 낮아요';
  return '재고가 높아요';
};
const renderSearch = () => {
  const out = $('nbSearchOut');
  if (!out || !searchOn) return;
  out.replaceChildren();
  const q = $('nbQ').value.trim();
  if (!q) { out.append(el('p', 'hint', '교역품 이름을 치면 이 도시에서 추천·애매·비추천을 바로 보여 줍니다.')); return; }
  if (!VAL || !city) return;
  const names = [...new Set([...(globalThis.__rtGoodsNames?.() || []), ...Object.values(VAL[nationOf(city)] || {}).flat().map((x) => x[0])])];
  const hits = globalThis.__rtSearch ? globalThis.__rtSearch(q, names, 6) : names.filter((n) => n.includes(q)).slice(0, 6);
  if (!hits.length) { out.append(el('p', 'hint', '맞는 교역품이 없어요')); return; }
  const d = data[city] || { state: null, cats: {} };
  for (const name of hits) {
    const f = findVal(city, name);
    const line = el('div', 'nbRecRow nbSRow');
    const u = globalThis.__rtGoodsIcon?.(name);
    if (u) { const i = el('img', 'ic'); i.src = u; i.alt = ''; line.append(i); } else line.append(el('i', 'ic'));
    if (!f) {
      const nm = el('span', 'nm', name);
      nm.append(el('small', null, ` ${globalThis.__rtGoodsCat?.(name) || ''}`));
      line.append(nm, el('span', 'sc', '—'), el('span', 'tk', '가치표에 없음'), el('span', 'pill no', '비추천'));
      out.append(line);
      out.append(el('div', 'nbWhy', `${nationOf(city)} 가치표에 없는 교역품이라 점수가 낮아요`));
      continue;
    }
    const r = { cat: f.cat, name, ...judge(d, f.cat, f.x[1], name) };
    if (NO_REC.has(name)) r.k = 'no';
    const nm = el('span', 'nm', name);
    nm.append(el('small', null, ` ${f.cat}${isNbGood(name) ? ' · 남만' : ''}`));
    const sc = el('span', 'sc', r.s.toLocaleString('ko-KR'));
    if (r.x2) sc.append(el('i', 'x2', '×2'));
    const tk = r.t == null ? '재고 ?' : cli > 1 && r.tv !== r.t ? `${r.t}→${r.tv.toFixed(1)}틱` : `${r.t}틱`;
    line.append(nm, sc, el('span', 'tk', tk), el('span', `pill ${r.k}`, LABEL[r.k]));
    out.append(line);
    out.append(el('div', 'nbWhy', whyText(r)));
  }
};
$('nbQ').addEventListener('input', () => renderSearch());
$('nbQ').addEventListener('keydown', (e) => { if (e.key === 'Escape') { searchOn = false; $('nbSearch').hidden = true; render(); } });

let lastPaint = 0;
const render = () => {
  lastPaint = Date.now();
  const s = srv();
  const at = $('nbAt');
  if (!s) at.textContent = '접속한 서버를 아직 모릅니다 · 서버를 골라 주세요';
  else if (err) at.textContent = `${s} · 읽기 실패 (${err})`;
  else if (streamOk) at.textContent = `${s} · 실시간`;
  else at.textContent = loadedAt ? `${s} · ${new Date(loadedAt).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit' })} 읽음` : `${s} · 읽는 중…`;
  at.classList.toggle('warn', !s || !!err);

  // 도시 목록: 문화권마다 한 줄
  $('nbCities').replaceChildren(...MENU.map(([cul, cs]) => {
    const line = el('div', 'nbCul');
    line.append(el('span', 'nbCulName', cul));
    for (const c of cs) {
      const b = el('button', `nbCity${c === city ? ' on' : ''}`);
      b.type = 'button';
      b.append(el('span', null, c), stateEl(data[c]?.state));
      b.addEventListener('click', () => { city = c; open.clear(); save(); render(); });
      line.append(b);
    }
    return line;
  }));

  // 고른 도시
  const d = data[city] || { state: null, cats: {} };
  const head = $('nbHead');
  head.replaceChildren();
  if (city) {
    const h = el('div', 'nbTitle');
    h.append(el('b', null, city), el('span', 'hint', ' 도시 상태 '), stateEl(d.state));
    if (d.state?.at) h.append(el('span', 'hint', ` · ${agoText(ageMin(d.state.at))}`));
    // 0.16.0 (사용자): 돋보기 = 이 도시에서 원하는 교역품이 추천인지 검색 (웹 'DB 추천 여부 검색')
    const mag = el('button', `nbMag${searchOn ? ' on' : ''}`);
    mag.type = 'button';
    mag.title = '이 도시에서 교역품 추천 여부 검색';
    mag.setAttribute('aria-label', mag.title);
    mag.innerHTML = '<svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true"><circle cx="6.5" cy="6.5" r="4.5" fill="none" stroke="currentColor" stroke-width="1.8"/><path d="M10 10l4 4" stroke="currentColor" stroke-width="2" stroke-linecap="round"/></svg>';
    mag.addEventListener('click', () => { searchOn = !searchOn; $('nbSearch').hidden = !searchOn; render(); if (searchOn) $('nbQ').focus(); });
    h.append(mag);
    head.append(h);
    // 0.11.3: 자료가 아직 없으면(패널을 막 연 때) d.state 가 null → 예전엔 null.length 로 죽어서 시세 지도 탭까지 멈췄음
    const g = d.state && d.state.v ? GOOD[d.state.v] : undefined;
    if (g !== undefined) head.append(el('p', 'nbGood', `유리한 분류: ${g === 'all' ? '모든 물품' : g.length ? g.join(' · ') : '없음'}`));
  }
  renderSearch();
  renderRec();
  const goodSet = new Set(Array.isArray(GOOD[d.state?.v]) ? GOOD[d.state.v] : []);
  const allGood = GOOD[d.state?.v] === 'all';
  const rows = $('nbRows');
  rows.replaceChildren(...ORDER.map((k) => {
    const c = d.cats[k];
    const age = c ? ageMin(c.at) : Infinity;
    const has = c && age <= expM();
    const t = has ? c.pts.at(-1) : null;
    const r = el('div', `nbRow${has ? ` g${grade(t)}` : ' none'}${has && age > STALE_MIN ? ' old' : ''}${goodSet.has(k) || allGood ? ' good' : ''}${open.has(k) ? ' open' : ''}`);
    const bar = el('span', 'bar');
    const fill = el('i');
    fill.style.width = has ? `${Math.max(2, t)}%` : '0';
    bar.append(fill);
    r.append(el('span', 'nbK', k), bar, el('b', null, has ? `${t}틱` : '—'), el('em', null, has ? agoText(age) : c ? '3시간 넘음' : '미수집'));
    const wrap = el('div', 'nbItem');
    wrap.append(r);
    if (has) {
      r.addEventListener('click', () => { if (open.has(k)) open.delete(k); else open.add(k); render(); });
      if (open.has(k)) { const g = el('div', 'nbGraph'); g.innerHTML = spark(c.pts); wrap.append(g); }
    }
    return wrap;
  }));
};

const save = () => { void storage.batch({ operations: [{ kind: 'set', key: 'nb.ui', value: { server, city } }] }).catch(() => {}); };

// 탭: 시세 지도 / 남만무역 (마지막 탭은 storage `ui.tab`)
const tabs = [...document.querySelectorAll('[data-tab]')];
const panes = [...document.querySelectorAll('[data-pane]')];
let tab = 'map';
const showTab = (t) => {
  tab = t;
  for (const b of tabs) b.classList.toggle('on', b.dataset.tab === t);
  for (const p of panes) p.hidden = p.dataset.pane !== t;
  if (t === 'nb' && !streamOk && Date.now() - loadedAt > 10000) void load();
};
for (const b of tabs) b.addEventListener('click', () => { showTab(b.dataset.tab); void storage.batch({ operations: [{ kind: 'set', key: 'ui.tab', value: b.dataset.tab }] }).catch(() => {}); });

addEventListener('rt-power', (e) => { if (e.detail?.off) closeLive(); else void openLive(); });

$('nbServer').addEventListener('change', (e) => { server = e.target.value; data = {}; loadedAt = 0; save(); void openLive(); void load(); });
$('nbReload').addEventListener('click', () => void load());

try {
  const snap = await storage.getSnapshot();
  const ui = snap.values['nb.ui'];
  if (ui && typeof ui === 'object') { server = String(ui.server || 'auto'); city = ui.city ? String(ui.city) : null; }
  const rec = snap.values['nb.rec'];
  if (rec && typeof rec === 'object') { cli = Math.max(1, Math.min(CLI_MAX, +rec.cli || 2)); incNb = rec.incNb === true; recFold = rec.fold === true; }
  live = snap.values['map.lastServer'] || null;
  $('nbServer').value = server;
  showTab(globalThis.__rtOff ? 'set' : ['nb', 'set'].includes(snap.values['ui.tab']) ? snap.values['ui.tab'] : 'map');
} catch { showTab('map'); }
render();
void Promise.all([resources.readJson('data/nanban_values.json').catch(() => ({})), resources.readJson('data/nanban_rules.json').catch(() => null)])
  .then(([v, r]) => { setRules(r); VAL = v || {}; NB_GOODS = null; render(); });

// 접속 서버 (service 가 sidecar 알림으로 storage `map.lastServer` 에 적음)
setInterval(() => {
  void storage.get('map.lastServer').then((v) => {
    const s = v || null;
    if (s !== live) { live = s; if (server === 'auto') { data = {}; loadedAt = 0; if (tab === 'nb') void load(); else render(); } }
  }).catch(() => {});
  void openLive();
  // 실시간이 안 될 때만 2초마다 다시 읽기
  if (tab === 'nb' && !streamOk && !document.hidden && Date.now() - lastTry >= EVERY_MS) void load();
  // 'n분 전' 글자를 새로
  if (tab === 'nb' && streamOk && Date.now() - lastPaint > 30000) render();
}, 1000);
