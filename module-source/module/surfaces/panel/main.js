// 패널: 시세 지도에 띄울 교역품·서버를 고른다 (0.7.0).
// 고른 것은 storage `map.pick` 에 쓰고, 지도 그리기는 background service(services/pricemap.js)가 한다
// → 패널을 닫아도 지도 표시는 남는다. service 결과는 storage `map.status` 로 받아 보여 준다.
// 상주 sidecar(시세 올리기)도 service 가 시작한다.
// 0.8.0 (2026-11-22 사용자): 교역품 여러 개 + 즐겨찾기(기본 육두구·메이스·가는 끈·호필, storage `map.favs`)
import { network, resources, storage } from '@dho/sdk';
// 남만무역 탭 (0.11.0) 은 맨 아래에서 따로 불러온다 (0.11.3: 남만 쪽이 죽어도 시세 지도는 돌게)

const $ = (id) => document.getElementById(id);

// 1.4.3 (2026-12-11 사용자 "시세모듈 자체의 on off"): 머리줄 전원 스위치 (storage ui.off, 켜짐 = !off).
// 끄면 service 가 sidecar 에 알려 화면 읽기·올리기·HUD 를 멈추고 지도 말풍선을 지운다. 패널은 설정 탭만 (시세 지도·남만 탭 잠금,
// 남만 실시간 연결도 닫음 — nanban.js 가 globalThis.__rtOff 를 본다). 웹 지도 열기는 그대로
void (async () => {
  const cb = $('powerOn'), txt = $('powerTxt'), note = $('offNote');
  if (!cb) return;
  let cur = null;
  const show = (off) => {
    off = off === true;
    cb.checked = !off;
    if (txt) txt.textContent = off ? '꺼짐' : '켜짐';
    if (note) note.hidden = !off;
    if (off === cur) return;
    const first = cur === null;
    cur = off;
    globalThis.__rtOff = off;
    document.body.classList.toggle('rtOff', off);
    dispatchEvent(new CustomEvent('rt-power', { detail: { off } }));
    if (off) document.querySelector('[data-tab="set"]')?.click();
    else if (!first) document.querySelector('[data-tab="map"]')?.click();
  };
  try { show((await storage.get('ui.off')) === true); } catch { show(false); }
  cb.addEventListener('change', () => {
    show(!cb.checked);
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.off', value: !cb.checked }] }).catch(() => {});
  });
  try { await storage.subscribe((s) => show(s.values['ui.off'] === true)); } catch { /* */ }
})();

// 1.0.3 'HUD 끄기' → 1.2.0 설정 탭의 켜짐/꺼짐 스위치 (storage ui.hudOff 는 그대로, 켜짐 = !hudOff)
void (async () => {
  const cb = $('hudOn'), txt = $('hudOnTxt');
  if (!cb) return;
  const show = (off) => { cb.checked = !off; if (txt) txt.textContent = off ? '꺼짐' : '켜짐'; document.querySelector('.set')?.classList.toggle('hudOff', off); };
  try { show((await storage.get('ui.hudOff')) === true); } catch { show(false); }
  cb.addEventListener('change', () => {
    show(!cb.checked);
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.hudOff', value: !cb.checked }] }).catch(() => {});
  });
  try { await storage.subscribe((s) => show(s.values['ui.hudOff'] === true)); } catch { /* */ }
})();

// 방송용 주소 복사 (2027-01-02 사용자): OBS 「브라우저」 소스에 붙여 넣는다. 복사가 막히면 주소를 글자로 보인다
$('cast').addEventListener('click', async () => {
  const u = (await storage.get('ui.cast').catch(() => null)); if (!u) return;
  let ok = false; try { await navigator.clipboard.writeText(u); ok = true; } catch { /* 막힘 */ }
  $('castU').hidden = ok; $('castU').textContent = ok ? '' : u; $('cast').textContent = ok ? '복사했어요' : '방송용 주소';
  setTimeout(() => { $('cast').textContent = '방송용 주소 복사'; }, 2000);
});
// 1.2.0 (2026-11-28 사용자 "hud 색과 크기를 도시, 서버, 일반 hud 나눠서 + 크기 조절"): storage ui.hudStyle
// = {size, server:{size, c:{서버:#rrggbb}}, city:{size, c}, general:{size, c}} (크기 %). service 가 sidecar 에 {kind:'hudstyle'} 로 보내고
// sidecar 는 3초 미리보기를 띄운다. 모형 속 HUD 도 같은 색·크기로 바로 바뀐다
const HUD_DEF = { size: 100, server: { size: 100, c: { 헬레네: '#ff9a2e', 폴라리스: '#4da6ff', 에이레네: '#d08cff' } }, city: { size: 100, c: '#fff4dc' }, general: { size: 100, c: '#fff4dc' } };
const hudStyleFix = (v) => {
  const d = structuredClone(HUD_DEF);
  if (!v || typeof v !== 'object') return d;
  const n = (x, f) => (Number.isFinite(+x) ? Math.min(200, Math.max(50, Math.round(+x))) : f);
  const c = (x, f) => (typeof x === 'string' && /^#[0-9a-f]{6}$/i.test(x) ? x.toLowerCase() : f);
  d.size = n(v.size, 100);
  for (const k of ['server', 'city', 'general']) d[k].size = n(v[k]?.size, 100);
  for (const s of Object.keys(d.server.c)) d.server.c[s] = c(v.server?.c?.[s], d.server.c[s]);
  d.city.c = c(v.city?.c, d.city.c);
  d.general.c = c(v.general?.c, d.general.c);
  return d;
};
void (async () => {
  const grid = $('styleGrid'), chip = $('hudChip');
  if (!grid || !chip) return;
  let st = structuredClone(HUD_DEF), last = 0, timer = 0;
  const sliders = { szAll: [null], szSrv: ['server'], szCity: ['city'], szGen: ['general'] };
  const draw = () => {
    for (const [id, [k]] of Object.entries(sliders)) {
      const v = k ? st[k].size : st.size;
      $(id).value = String(v);
      $(id + 'V').textContent = v + '%';
    }
    for (const el of grid.querySelectorAll('[data-srv]')) el.value = st.server.c[el.dataset.srv];
    $('cCity').value = st.city.c;
    $('cGen').value = st.general.c;
    // 모형 HUD (1.0 = 모형 속 10px)
    chip.style.fontSize = (10 * st.size / 100).toFixed(2) + 'px';
    for (const el of chip.querySelectorAll('.hs')) { el.style.color = st.server.c[el.dataset.s]; el.style.fontSize = st.server.size / 100 + 'em'; }
    for (const el of chip.querySelectorAll('.hc')) { el.style.color = st.city.c; el.style.fontSize = st.city.size / 100 + 'em'; }
    for (const el of chip.querySelectorAll('.hg')) { el.style.color = st.general.c; el.style.fontSize = st.general.size / 100 + 'em'; }
  };
  const save = () => { last = Date.now(); void storage.batch({ operations: [{ kind: 'set', key: 'ui.hudStyle', value: st }] }).catch(() => {}); };
  // 끄는 동안은 0.15초에 한 번만 저장 (게임 화면 미리보기가 따라온다)
  const saveSoon = () => { draw(); clearTimeout(timer); timer = setTimeout(save, Math.max(0, 150 - (Date.now() - last))); };
  for (const [id, [k]] of Object.entries(sliders)) {
    $(id).addEventListener('input', (e) => { const v = +e.target.value; if (k) st[k].size = v; else st.size = v; saveSoon(); });
  }
  for (const el of grid.querySelectorAll('[data-srv]')) el.addEventListener('input', () => { st.server.c[el.dataset.srv] = el.value; saveSoon(); });
  $('cCity').addEventListener('input', (e) => { st.city.c = e.target.value; saveSoon(); });
  $('cGen').addEventListener('input', (e) => { st.general.c = e.target.value; saveSoon(); });
  $('hudReset')?.addEventListener('click', () => {
    st = structuredClone(HUD_DEF);
    draw();
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.hudStyle', value: null }, { kind: 'set', key: 'ui.hudPos', value: null }] }).catch(() => {});
  });
  try { st = hudStyleFix(await storage.get('ui.hudStyle')); } catch { /* */ }
  draw();
  try { await storage.subscribe((s) => { if (Date.now() - last > 1000) { st = hudStyleFix(s.values['ui.hudStyle']); draw(); } }); } catch { /* */ }
})();
// 1.5.1 (2026-12-30 사용자): 네비 줄. storage ui.navi = {on, busy, reads, other} 를 보여 주고, 「새로고침」 → ui.navAgain 에 누른 시각
void (async () => {
  const b = $('navAgain'), p = $('navMsg'), top = $('navTop');
  if (!b || !p) return;
  const ga = (n) => { const c = n.charCodeAt(n.length - 1) - 0xac00; return n + (c >= 0 && c < 11172 && c % 28 ? '이' : '가'); };
  const show = (v) => {
    b.disabled = !v || !v.on || v.busy;
    p.textContent = !v ? '' : !v.on ? '모듈이 쉬는 동안에는 네비도 쉬어요.' : v.busy ? '다른 네비를 확인하고 있어요.'
      : v.other ? `${ga(v.other)} 배 위치를 읽고 있어 여기서는 쉬어요. 그 네비를 끄면 새로고침을 눌러 주세요.`
        : v.reads ? '이 모듈 네비가 작동합니다.' : '네비를 열지 못했어요. 새로고침을 눌러 주세요.';
    // 탭 위의 줄: 모듈을 꺼 두면 위의 꺼짐 안내로 충분하다
    top.hidden = !v || !v.on;
    top.lastChild.textContent = !v || v.busy ? '다른 네비를 확인하는 중' : v.other ? `${ga(v.other)} 배 위치를 읽고 있어 여기서는 쉬어요`
      : v.reads ? '이 모듈 네비가 작동합니다' : '열지 못했어요. 설정에서 새로고침을 눌러 주세요';
  };
  b.addEventListener('click', () => { void storage.batch({ operations: [{ kind: 'set', key: 'ui.navAgain', value: Date.now() }] }).catch(() => {}); });
  try { show(await storage.get('ui.navi')); } catch { /* */ }
  try { await storage.subscribe((s) => show(s.values['ui.navi'])); } catch { /* */ }
})();

// 1.0.14 (2026-11-28 사용자 "캐릭터 이름 재지정 메뉴, 누르면 저장된 캐릭터 이름들이 보이게"): storage ui.names = {names, current}
// (sidecar 가 캐릭터이름.txt 를 읽어 알려 줌) 를 목록으로 보여 주고, 지우기·더하기 뒤 '저장' → storage ui.namesSet = {names, at}
// → service 가 sidecar 에 {kind:'names-set'} → 파일을 바꾸고 화면 이름과 다시 맞춰 본다
void (async () => {
  const list = $('nameList'), input = $('nameNew'), addBtn = $('nameAddBtn'), save = $('nameSave'), msg = $('nameMsg');
  if (!list || !input || !save) return;
  const BAD = /[.$#[\]/]/;
  let saved = [], current = null, draft = null, waiting = 0;
  const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);
  const say = (t) => { if (msg) msg.textContent = t; };
  const draw = () => {
    const names = draft ?? saved;
    list.replaceChildren();
    if (!names.length) {
      const li = document.createElement('li');
      li.className = 'empty';
      li.textContent = '저장된 이름이 없습니다';
      list.append(li);
    }
    for (const n of names) {
      const li = document.createElement('li');
      const b = document.createElement('b');
      b.textContent = n;
      li.append(b);
      if (n === current) { li.classList.add('cur'); const s = document.createElement('small'); s.textContent = '지금'; li.append(s); }
      else if (!saved.includes(n)) { li.classList.add('new'); const s = document.createElement('small'); s.textContent = '새로'; li.append(s); }
      const x = document.createElement('button');
      x.type = 'button';
      x.textContent = '×';
      x.title = `${n} 지우기`;
      x.setAttribute('aria-label', `${n} 지우기`);
      x.addEventListener('click', () => { draft = (draft ?? saved).filter((m) => m !== n); draw(); });
      li.append(x);
      list.append(li);
    }
    const dirty = draft !== null && !same(draft, saved);
    save.disabled = !dirty;
    if (dirty) say('저장을 눌러야 바뀝니다');
  };
  const add = () => {
    const n = input.value.trim();
    if (!n) return;
    if (n.length > 20 || BAD.test(n)) { say('20자까지, . $ # [ ] / 는 쓸 수 없습니다'); return; }
    const cur = draft ?? saved;
    if (cur.includes(n)) { say('이미 있는 이름입니다'); return; }
    draft = [...cur, n];
    input.value = '';
    draw();
  };
  addBtn?.addEventListener('click', add);
  input.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); add(); } });
  save.addEventListener('click', () => {
    if (draft === null) return;
    const names = draft;
    waiting = Date.now();
    save.disabled = true;
    say('저장하는 중…');
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.namesSet', value: { names, at: Date.now() } }] })
      .then(() => setTimeout(() => { if (waiting) { waiting = 0; say('Navigator가 켜져 있어야 저장됩니다'); draw(); } }, 4000))
      .catch(() => { waiting = 0; say('저장하지 못했습니다'); draw(); });
  });
  const apply = (v) => {
    if (!v || !Array.isArray(v.names)) return;
    saved = v.names.filter((n) => typeof n === 'string');
    current = typeof v.current === 'string' ? v.current : null;
    if (waiting && draft && same(draft, saved)) { waiting = 0; draft = null; say('저장했습니다 · 게임 화면 이름과 다시 맞춰 봅니다'); }
    else if (draft && same(draft, saved)) draft = null;
    draw();
  };
  try { apply(await storage.get('ui.names')); } catch { /* */ }
  draw();
  try { await storage.subscribe((s) => apply(s.values['ui.names'])); } catch { /* */ }
})();
// 1.0.6 (2026-11-25 사용자: "hud 의 위치를 사용자가 스스로 바꿀 수 있게"): storage ui.hudPos = {x, y} (게임 화면 안 비율 0~1,
// x = HUD 가운데, y = HUD 위쪽) 또는 null(기본 = 위쪽 가운데). service 가 sidecar 에 {kind:'hudpos'} 로 보내고, sidecar 는 3초 미리보기를 띄운다
void (async () => {
  const pad = $('hudPad'), chip = $('hudChip'), reset = null;
  if (!pad || !chip) return;
  const DEF = { x: 0.5, y: 36 / 1080 };
  let pos = null, last = 0, timer = 0;
  const label = (p) => {
    if (!p) return '위쪽 가운데 (기본)';
    const h = p.x < 0.34 ? '왼쪽' : p.x > 0.66 ? '오른쪽' : '가운데';
    const v = p.y < 0.34 ? '위쪽' : p.y > 0.66 ? '아래쪽' : '중간';
    return `${v} ${h}`;
  };
  const draw = () => {
    const p = pos || DEF;
    chip.style.left = `${p.x * 100}%`;
    // 칩 높이만큼은 모형 안에 남긴다
    chip.style.top = `min(${p.y * 100}%, calc(100% - ${chip.offsetHeight || 16}px))`;
    pad.setAttribute('aria-valuetext', label(pos));
  };
  const save = (p) => {
    pos = p;
    draw();
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.hudPos', value: p }] }).catch(() => {});
  };
  // 끄는 동안은 0.15초에 한 번만 저장 (게임 화면 미리보기가 따라온다)
  const saveSoon = (p) => {
    pos = p;
    draw();
    clearTimeout(timer);
    const wait = Math.max(0, 150 - (Date.now() - last));
    timer = setTimeout(() => { last = Date.now(); save(pos); }, wait);
  };
  const at = (e) => {
    const r = pad.getBoundingClientRect();
    const x = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const y = Math.min(1, Math.max(0, (e.clientY - r.top - 7) / r.height));
    return { x: Math.round(x * 1000) / 1000, y: Math.round(y * 1000) / 1000 };
  };
  let dragging = false;
  pad.addEventListener('pointerdown', (e) => {
    dragging = true;
    pad.classList.add('drag');
    pad.setPointerCapture(e.pointerId);
    saveSoon(at(e));
  });
  pad.addEventListener('pointermove', (e) => { if (dragging) saveSoon(at(e)); });
  const end = () => {
    if (!dragging) return;
    dragging = false;
    pad.classList.remove('drag');
    clearTimeout(timer);
    last = Date.now();
    save(pos);
  };
  pad.addEventListener('pointerup', end);
  pad.addEventListener('pointercancel', end);
  // 방향키로도 (Shift 는 크게)
  pad.addEventListener('keydown', (e) => {
    const d = e.shiftKey ? 0.05 : 0.01;
    const k = { ArrowLeft: [-d, 0], ArrowRight: [d, 0], ArrowUp: [0, -d], ArrowDown: [0, d] }[e.key];
    if (!k) return;
    e.preventDefault();
    const p = pos || DEF;
    saveSoon({ x: Math.min(1, Math.max(0, +(p.x + k[0]).toFixed(3))), y: Math.min(1, Math.max(0, +(p.y + k[1]).toFixed(3))) });
  });
  reset?.addEventListener('click', () => save(null));
  try { pos = (await storage.get('ui.hudPos')) ?? null; } catch { /* */ }
  try { new ResizeObserver(() => draw()).observe(chip); } catch { /* */ }
  draw();
  try { await storage.subscribe((s) => { if (!dragging) { pos = s.values['ui.hudPos'] ?? null; draw(); } }); } catch { /* */ }
})();
const q = $('q'), sug = $('suggest'), sel = $('server'), stat = $('status'), top = $('top'), picked = $('picked'), favsEl = $('favs');

const MAX_GOODS = 10;
const DEFAULT_FAVS = ['육두구', '메이스', '가는 끈', '호필'];
let goods = [];       // [{ n, c, o, l }]
let byName = new Map();
let icons = null;     // Uint8Array
const urls = new Map();
// 1.4.7: 웹 설정과 같은 문화권·국가·사라지는 시간 (지도 서비스 pricemap.js 가 map.pick 에서 읽음)
const EUROPE = ['브리튼 섬', '북유럽', '독일', '네덜란드', '프랑스 북부', '이베리아', '이탈리아/남프랑스', '터키', '발칸', '서아시아'];
// 북아프리카(처음에 켜짐)·서아프리카(처음에 꺼짐)도 웹처럼 고를 수 있다 (2026-12-29 사용자)
const SPH_DEF = [...EUROPE, '북아프리카'], SPH_ALL = [...SPH_DEF, '서아프리카'];
// 저장된 문화권 읽기. 북아프리카가 생기기 전(sphNA 없음)에 유럽을 모두 켜 둔 사람은 북아프리카도 켠다. 일부만 고른 사람은 그대로
const sphOf = (p) => (!Array.isArray(p?.sph) ? SPH_DEF : !p.sphNA && EUROPE.every((x) => p.sph.includes(x)) ? SPH_ALL.filter((x) => x === '북아프리카' || p.sph.includes(x)) : SPH_ALL.filter((x) => p.sph.includes(x)));
const NATIONS = ['잉글랜드', '포르투갈', '에스파냐', '네덜란드', '프랑스', '베네치아', '오스만'];
const expOf = (v) => (Number.isFinite(+v) && +v > 0 ? Math.max(1, Math.min(1440, Math.round(+v))) : 180);
let pick = { goods: [], server: 'auto', ns: true, ally: true, min: 100, show: true, exp: 180, nbExp: 180, sph: SPH_DEF, sphNA: true, nat: NATIONS, natAlly: true, natNpc: true, pref: true };
const expTxt = (m) => (m % 60 ? `${m}분` : `${m / 60}시간`);
let favs = [...DEFAULT_FAVS];
let hits = [];
let cur = -1;

const iconUrl = (g) => {
  if (!g || g.o === undefined || !icons) return null;
  if (!urls.has(g.n)) urls.set(g.n, URL.createObjectURL(new Blob([icons.subarray(g.o, g.o + g.l)], { type: 'image/png' })));
  return urls.get(g.n);
};
const iconEl = (g) => {
  const u = iconUrl(g);
  if (!u) return null;
  const img = document.createElement('img');
  img.className = 'ic';
  img.alt = '';
  img.src = u;
  return img;
};

const save = async () => {
  try {
    await storage.batch({ operations: [{ kind: 'set', key: 'map.pick', value: { ...pick, t: Date.now() } }] });
  } catch (e) {
    stat.className = 'status warn';
    stat.textContent = `저장 실패 · ${e?.code || e}`;
  }
};
const saveFavs = () => { void storage.batch({ operations: [{ kind: 'set', key: 'map.favs', value: favs }] }).catch(() => {}); };

const btn = (cls, text, title, onClick) => {
  const b = document.createElement('button');
  b.type = 'button';
  b.className = cls;
  b.textContent = text;
  if (title) { b.title = title; b.setAttribute('aria-label', title); }
  b.addEventListener('click', onClick);
  return b;
};

const render = () => {
  $('pickN').textContent = pick.goods.length ? `${pick.goods.length}/${MAX_GOODS}` : '';
  picked.replaceChildren(...pick.goods.map((n) => {
    const g = byName.get(n);
    const chip = document.createElement('span');
    chip.className = 'chip on';
    const ic = iconEl(g);
    if (ic) chip.append(ic);
    chip.append(document.createTextNode(n));
    const fav = favs.includes(n);
    chip.append(btn(`star${fav ? ' on' : ''}`, fav ? '★' : '☆', fav ? '즐겨찾기에서 빼기' : '즐겨찾기에 더하기', () => toggleFav(n)));
    chip.append(btn('x', '×', `${n} 끄기`, () => togglePick(n)));
    return chip;
  }));
  if (!pick.goods.length) {
    const e = document.createElement('span');
    e.className = 'empty';
    e.textContent = '위에서 검색하거나 즐겨찾기를 눌러 고르세요';
    picked.append(e);
  }
  favsEl.replaceChildren(...favs.map((n) => {
    const g = byName.get(n);
    const on = pick.goods.includes(n);
    const b = btn(`chip fav${on ? ' on' : ''}`, '', on ? `${n} 끄기` : `${n} 켜기`, () => togglePick(n));
    b.setAttribute('aria-pressed', String(on));
    const ic = iconEl(g);
    if (ic) b.append(ic);
    b.append(document.createTextNode(n));
    return b;
  }));
};

const changed = () => {
  render();
  stat.className = 'status';
  stat.textContent = pick.goods.length ? '지도에 그리는 중…' : '지도 표시를 껐습니다.';
  top.replaceChildren();
  void save();
};

const togglePick = (name) => {
  if (pick.goods.includes(name)) pick = { ...pick, goods: pick.goods.filter((x) => x !== name) };
  else if (pick.goods.length >= MAX_GOODS) { stat.className = 'status warn'; stat.textContent = `교역품은 ${MAX_GOODS}개까지 고를 수 있습니다.`; return; }
  else pick = { ...pick, goods: [...pick.goods, name] };
  changed();
};

const toggleFav = (name) => {
  favs = favs.includes(name) ? favs.filter((x) => x !== name) : [...favs, name];
  saveFavs();
  render();
};

// 검색에서 고르면 더한다 (이미 있으면 그대로)
const choose = (name) => {
  q.value = '';
  closeSug();
  if (pick.goods.includes(name)) return;
  togglePick(name);
};

const closeSug = () => { sug.hidden = true; sug.replaceChildren(); hits = []; cur = -1; };

// 검색 (0.7.2, 사용자 "ㅁㅇㅅ 초성이나 adt 같은 알파벳을 쳐도 메이스가 나오게"):
// - 한글 자판 그대로 친 영어(두벌식)는 자모로 바꾼다: adt → ㅁㅇㅅ, apdltm → ㅁㅔㅇㅣㅅㅡ
// - 자음만 쳤으면 이름의 초성과 비교, 아니면 이름을 자모로 풀어 비교 (메ㅇ, 멩 처럼 치는 중인 글자도 맞음)
const KEY = { q: 'ㅂ', w: 'ㅈ', e: 'ㄷ', r: 'ㄱ', t: 'ㅅ', y: 'ㅛ', u: 'ㅕ', i: 'ㅑ', o: 'ㅐ', p: 'ㅔ', a: 'ㅁ', s: 'ㄴ', d: 'ㅇ', f: 'ㄹ', g: 'ㅎ', h: 'ㅗ', j: 'ㅓ', k: 'ㅏ', l: 'ㅣ', z: 'ㅋ', x: 'ㅌ', c: 'ㅊ', v: 'ㅍ', b: 'ㅠ', n: 'ㅜ', m: 'ㅡ', Q: 'ㅃ', W: 'ㅉ', E: 'ㄸ', R: 'ㄲ', T: 'ㅆ', O: 'ㅒ', P: 'ㅖ' };
const CHO = 'ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ';
const JUNG = ['ㅏ', 'ㅐ', 'ㅑ', 'ㅒ', 'ㅓ', 'ㅔ', 'ㅕ', 'ㅖ', 'ㅗ', 'ㅗㅏ', 'ㅗㅐ', 'ㅗㅣ', 'ㅛ', 'ㅜ', 'ㅜㅓ', 'ㅜㅔ', 'ㅜㅣ', 'ㅠ', 'ㅡ', 'ㅡㅣ', 'ㅣ'];
const JONG = ['', 'ㄱ', 'ㄲ', 'ㄱㅅ', 'ㄴ', 'ㄴㅈ', 'ㄴㅎ', 'ㄷ', 'ㄹ', 'ㄹㄱ', 'ㄹㅁ', 'ㄹㅂ', 'ㄹㅅ', 'ㄹㅌ', 'ㄹㅍ', 'ㄹㅎ', 'ㅁ', 'ㅂ', 'ㅂㅅ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ'];
// 따로 친 겹자모(ㅘ, ㄳ …)도 풀어서 비교
const SPLIT = { 'ㅘ': 'ㅗㅏ', 'ㅙ': 'ㅗㅐ', 'ㅚ': 'ㅗㅣ', 'ㅝ': 'ㅜㅓ', 'ㅞ': 'ㅜㅔ', 'ㅟ': 'ㅜㅣ', 'ㅢ': 'ㅡㅣ', 'ㄳ': 'ㄱㅅ', 'ㄵ': 'ㄴㅈ', 'ㄶ': 'ㄴㅎ', 'ㄺ': 'ㄹㄱ', 'ㄻ': 'ㄹㅁ', 'ㄼ': 'ㄹㅂ', 'ㄽ': 'ㄹㅅ', 'ㄾ': 'ㄹㅌ', 'ㄿ': 'ㄹㅍ', 'ㅀ': 'ㄹㅎ', 'ㅄ': 'ㅂㅅ' };
const jamo = (s) => {
  let o = '';
  for (const ch of s) {
    const c = ch.charCodeAt(0) - 0xac00;
    if (c >= 0 && c < 11172) o += CHO[Math.floor(c / 588)] + JUNG[Math.floor(c / 28) % 21] + JONG[c % 28];
    else o += SPLIT[ch] || ch.toLowerCase();
  }
  return o;
};
const chosung = (s) => {
  let o = '';
  for (const ch of s) {
    const c = ch.charCodeAt(0) - 0xac00;
    o += c >= 0 && c < 11172 ? CHO[Math.floor(c / 588)] : ch.toLowerCase();
  }
  return o;
};
const norm = (s) => s.replace(/\s+/g, '');
// 대문자는 Shift 겹자음(R → ㄲ). 다만 영어가 전부 대문자면 Caps Lock 으로 보고 소문자로 친다 (ADT → ㅁㅇㅅ)
const toKey = (s) => {
  if (/[A-Z]/.test(s) && !/[a-z]/.test(s)) s = s.toLowerCase();
  return [...s].map((c) => KEY[c] || KEY[c.toLowerCase()] || c).join('');
};
// 이름 한 개에 대해: 0 = 이름 그대로 앞부분, 1 = 앞부분(초성·자모·영타), 2 = 가운데, -1 = 안 맞음
const score = (name, t, tk, onlyCho, tj) => {
  const n = norm(name);
  if (n.toLowerCase().startsWith(t.toLowerCase())) return 0;
  const cs = onlyCho ? chosung(n) : null, nj = jamo(n);
  if ((cs && cs.startsWith(tk)) || nj.startsWith(tj)) return 1;
  if (n.toLowerCase().includes(t.toLowerCase()) || (cs && cs.includes(tk)) || nj.includes(tj)) return 2;
  return -1;
};
// 0.16.0: 남만 탭 '추천 여부 검색'도 같은 검색 (초성·영타). names 중 맞는 것을 맞는 순서대로
globalThis.__rtSearch = (query, names, limit = 8) => {
  const t = norm(String(query || ''));
  if (!t) return [];
  const tk = toKey(t), onlyCho = /^[ㄱ-ㅎ]+$/.test(tk), tj = jamo(tk);
  const by = [[], [], []];
  for (const n of names) { const s = score(n, t, tk, onlyCho, tj); if (s >= 0) by[s].push(n); }
  return by.flat().slice(0, limit);
};
const renderSug = () => {
  const t = norm(q.value);
  if (!t) { closeSug(); return; }
  const tk = toKey(t);                              // 영타 → 한글 자모
  const onlyCho = /^[ㄱ-ㅎ]+$/.test(tk);             // 자음만 → 초성 검색
  const tj = jamo(tk);
  const by = [[], [], []];
  for (const g of goods) {
    const s = score(g.n, t, tk, onlyCho, tj);
    if (s >= 0) by[s].push(g);
  }
  hits = by.flat().slice(0, 30);
  cur = hits.length ? 0 : -1;
  sug.replaceChildren(...hits.map((g, i) => {
    const li = document.createElement('li');
    if (i === cur) li.className = 'on';
    const ic = iconEl(g);
    if (ic) li.append(ic);
    li.append(document.createTextNode(g.n));
    if (g.c) { const s = document.createElement('small'); s.textContent = g.c; li.append(s); }
    li.addEventListener('mousedown', (e) => { e.preventDefault(); choose(g.n); });
    return li;
  }));
  if (!hits.length) {
    const li = document.createElement('li');
    li.textContent = '맞는 교역품이 없습니다';
    sug.append(li);
  }
  sug.hidden = false;
};

const moveCur = (d) => {
  if (!hits.length) return;
  cur = (cur + d + hits.length) % hits.length;
  [...sug.children].forEach((li, i) => li.classList.toggle('on', i === cur));
  sug.children[cur]?.scrollIntoView({ block: 'nearest' });
};

const agoText = (s) => (s < 60 ? '방금' : s < 3600 ? `${Math.floor(s / 60)}분` : `${Math.floor(s / 3600)}시간`);
const ARROW = { up: '↗', vup: '⇈', down: '↘', vdown: '⇊', flat: '→' };

// 0.16.2 (사용자 11-24 "클릭 자체가 안먹힘"): Navigator 지도 말풍선 클릭은 모듈에 안 와서, 패널 도시 줄 끝 버튼으로 옮긴다.
// 0.16.3 (사용자 "설명 없이도 직관적으로, 상하좌우 화살표를 다"): 줄마다 ▲▼◀▶ 네 개, 지금 방향이 금색. 목록 위에 '말풍선 위치' 머리말.
// storage map.bubbleDir 에 쓰면 service 가 다시 그림
const DIR_ORDER = ['up', 'down', 'left', 'right'];
const DIR_ARW = { up: '▲', down: '▼', left: '◀', right: '▶' };
const DIR_KO = { up: '위', down: '아래', left: '왼쪽', right: '오른쪽' };
const dirBtn = (city, dir) => {
  const g = document.createElement('span');
  g.className = 'dirGrp';
  const btns = {};
  const paint = (d) => { for (const k of DIR_ORDER) { btns[k].classList.toggle('on', k === d); btns[k].setAttribute('aria-pressed', String(k === d)); } };
  for (const k of DIR_ORDER) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'dirBtn';
    b.textContent = DIR_ARW[k];
    b.title = `${city} 말풍선을 도시 ${DIR_KO[k]}에`;
    b.setAttribute('aria-label', b.title);
    b.addEventListener('click', async () => {
      paint(k);
      try {
        const cur = await storage.get('map.bubbleDir');
        const v = { ...(cur && typeof cur === 'object' ? cur : {}), [city]: k };
        await storage.batch({ operations: [{ kind: 'set', key: 'map.bubbleDir', value: v }] });
      } catch { /* 다시 누르면 됨 */ }
    });
    btns[k] = b;
    g.append(b);
  }
  paint(dir);
  return g;
};

const showStatus = (s) => {
  if (!s) return;
  stat.className = 'status';
  top.replaceChildren();
  const srv = s.server || s.live;
  const which = pick.server === 'auto' ? `${srv ? `${srv}(접속한 서버)` : '접속한 서버'}` : pick.server;
  if (s.state === 'off') stat.textContent = '교역품을 검색하거나 즐겨찾기를 눌러 주세요.';
  else if (s.state === 'no-server') {
    stat.className = 'status warn';
    stat.textContent = '접속한 서버를 아직 모릅니다. 게임에 들어가거나 왼쪽에서 서버를 골라 주세요.';
  } else if (s.state === 'error') {
    stat.className = 'status warn';
    stat.textContent = `시세를 받지 못했습니다 · ${s.code || ''} (곧 다시 시도)`;
  } else if (s.state === 'shown') {
    // 지금 고른 것과 다른 (옛) 결과는 보이지 않는다
    if ((s.goods || []).join('|') !== pick.goods.filter((g) => byName.has(g)).join('|')) return;
    const none = (s.goods || []).filter((g) => !s.count?.[g]);
    stat.textContent = s.cities && s.hidden
      ? `${which} · ${pick.min}% 이상인 도시 ${s.cities}곳 · 지도 말풍선은 꺼 두었습니다 ('지도 말풍선'을 켜면 보임).`
      : s.cities
      ? `${which} · ${pick.min}% 이상인 도시 ${s.cities}곳을 지도에 표시했습니다.${s.realtime ? ' 실시간으로 바뀝니다.' : ''}`
        + (none.length ? ` (${none.join('·')}는 최근 ${expTxt(pick.exp)} 안에 ${pick.min}% 이상인 곳 없음)` : '')
        + (s.textOnly ? ' (그림 한도라 글자로 표시 중 · Navigator를 다시 켜면 아이콘으로)' : '')
      : `${which} · 최근 ${expTxt(pick.exp)} 안에 ${pick.min}% 이상인 시세가 없습니다.`;
    if ((s.top || []).some((r) => r.dir)) {
      const h = document.createElement('li');
      h.className = 'topHead';
      const a = document.createElement('span');
      a.className = 'tc';
      a.textContent = '도시';
      const b = document.createElement('span');
      b.textContent = '시세';
      const c = document.createElement('span');
      c.className = 'dirHead';
      c.textContent = '말풍선 위치 (상하좌우)';
      h.append(a, b, c);
      top.append(h);
    }
    for (const r of s.top || []) {
      const li = document.createElement('li');
      const a = document.createElement('span');
      a.className = 'tc';
      a.textContent = r.city;
      li.append(a);
      for (const c of r.cells || []) {
        const b = document.createElement('span');
        b.className = 'cell';
        if (c.age > 3600) b.classList.add('old');
        const ic = iconEl(byName.get(c.good));
        if (ic) { ic.title = c.good; b.append(ic); } else b.append(document.createTextNode(`${c.good} `));
        if (c.ns) { const n = document.createElement('i'); n.className = 'nsMark'; n.textContent = '내'; b.append(n); }
        const v = document.createElement('span');
        v.textContent = `${c.pct}%${ARROW[c.tr] || ''}`;
        if (/up/.test(c.tr)) v.className = 'up'; else if (/down/.test(c.tr)) v.className = 'down';
        b.append(v);
        b.title = `${c.good} ${c.pct}% · ${agoText(c.age)} 전${c.ns ? ' · 내성항' : ''}`;
        li.append(b);
      }
      if (r.dir) li.append(dirBtn(r.city, r.dir));
      top.append(li);
    }
  }
};

q.addEventListener('input', renderSug);
q.addEventListener('focus', () => { if (q.value) renderSug(); });
q.addEventListener('blur', () => setTimeout(closeSug, 100));
q.addEventListener('keydown', (e) => {
  if (e.key === 'ArrowDown') { e.preventDefault(); moveCur(1); }
  else if (e.key === 'ArrowUp') { e.preventDefault(); moveCur(-1); }
  else if (e.key === 'Enter') {
    e.preventDefault();
    const exact = byName.get(q.value.trim());
    if (hits[cur]) choose(hits[cur].n); else if (exact) choose(exact.n);
  } else if (e.key === 'Escape') closeSug();
});
sel.addEventListener('change', () => { pick = { ...pick, server: sel.value }; void save(); });
$('ns').addEventListener('change', (e) => { pick = { ...pick, ns: e.target.checked }; void save(); });
// 1.4.2 (2026-12-06 사용자 "국기도 내성항 표시처럼 켜고 끌 수 있게")
$('ally').addEventListener('change', (e) => { pick = { ...pick, ally: e.target.checked }; void save(); });
// 1.4.1 (2026-12-06 사용자 "네비에서 말주머니를 끄고 켜는 on off")
// 1.4.3: 설정 탭의 켜짐/꺼짐 스위치가 됨 (글자·흐리게도 같이)
const showSw = (on) => { const t = $('showTxt'); if (t) t.textContent = on ? '켜짐' : '꺼짐'; document.querySelector('.set')?.classList.toggle('bubOff', !on); };
$('show').addEventListener('change', (e) => { pick = { ...pick, show: e.target.checked }; showSw(e.target.checked); void save(); });
// 말풍선 기준 % (0.12.0): 50~300, 칸을 비우거나 이상한 값이면 100
// 1.4.7: 웹 설정과 같은 문화권·국가·사라지는 시간 (지도 서비스 pricemap.js 가 map.pick 에서 읽음)
const chipsHtml = (id, all, on) => `<button type="button" class="fchip all${on.length === all.length ? ' on' : ''}" data-all="${id}">모두</button>` + all.map((x) => `<button type="button" class="fchip${on.includes(x) ? ' on' : ''}" data-${id}="${x}" aria-pressed="${on.includes(x)}">${x}</button>`).join('');
const drawFilters = () => {
  $('sphChips').innerHTML = chipsHtml('sph', SPH_ALL, pick.sph); $('natChips').innerHTML = chipsHtml('nat', NATIONS, pick.nat);
  $('natAlly').checked = pick.natAlly; $('natNpc').checked = pick.natNpc; $('prefOnly').checked = pick.pref;
  if (document.activeElement !== $('expSell')) $('expSell').value = String(pick.exp);
  if (document.activeElement !== $('expNb')) $('expNb').value = String(pick.nbExp);
  globalThis.__rtNbExpM = pick.nbExp;   // 남만 탭(nanban.js)이 읽음
};
document.querySelector('.set').addEventListener('click', (e) => {
  const b = e.target.closest(".fchip"); if (!b) return;
  const k = b.dataset.all || (b.dataset.sph !== undefined ? 'sph' : b.dataset.nat !== undefined ? 'nat' : ''); if (!k) return;
  const all = k === 'sph' ? SPH_ALL : NATIONS, v = b.dataset[k];
  const next = b.dataset.all ? (pick[k].length === all.length ? [] : [...all]) : pick[k].includes(v) ? pick[k].filter((x) => x !== v) : all.filter((x) => x === v || pick[k].includes(x));
  pick = { ...pick, [k]: next }; drawFilters(); void save();
});
$('natAlly').addEventListener('change', (e) => { pick = { ...pick, natAlly: e.target.checked }; void save(); });
$('natNpc').addEventListener('change', (e) => { pick = { ...pick, natNpc: e.target.checked }; void save(); });
$('prefOnly').addEventListener('change', (e) => { pick = { ...pick, pref: e.target.checked }; void save(); });   // 웹 '우대 문화권만'
for (const [id, k] of [['expSell', 'exp'], ['expNb', 'nbExp']]) {
  let t = 0;
  $(id).addEventListener('input', (e) => { clearTimeout(t); t = setTimeout(() => { const m = expOf(e.target.value); if (m !== pick[k]) { pick = { ...pick, [k]: m }; globalThis.__rtNbExpM = pick.nbExp; void save(); } }, 400); });
  $(id).addEventListener('change', (e) => { e.target.value = String(expOf(e.target.value)); });
}
const minOf = (v) => (Number.isFinite(+v) && String(v).trim() !== '' ? Math.max(50, Math.min(300, Math.round(+v))) : 100);
let minT = 0;
$('min').addEventListener('input', (e) => {
  clearTimeout(minT);
  minT = setTimeout(() => { const m = minOf(e.target.value); if (m !== pick.min) { pick = { ...pick, min: m }; void save(); } }, 400);
});
$('min').addEventListener('change', (e) => { e.target.value = String(minOf(e.target.value)); });
$('clear').addEventListener('click', () => {
  if (!pick.goods.length) return;
  pick = { ...pick, goods: [] };
  changed();
});

try {
  const [g, b] = await Promise.all([resources.readJson('data/goods.json'), resources.readBytes('data/icons.bin')]);
  goods = g;
  byName = new Map(g.map((x) => [x.n, x]));
  icons = b;
  // 0.15.0: 남만 탭 추천 목록도 같은 아이콘을 쓴다 (nanban.js 는 이 파일이 다 읽은 뒤 import)
  globalThis.__rtGoodsIcon = (n) => iconUrl(byName.get(n));
  globalThis.__rtGoodsNames = () => [...byName.keys()];
  globalThis.__rtGoodsCat = (n) => byName.get(n)?.c || '';
} catch (e) {
  stat.className = 'status warn';
  stat.textContent = `교역품 목록을 읽지 못했습니다 · ${e?.code || e}`;
}

try {
  const snap = await storage.getSnapshot();
  const p = snap.values['map.pick'];
  if (p && typeof p === 'object') {
    const list = Array.isArray(p.goods) ? p.goods : p.good ? [p.good] : [];   // 0.7.x 는 { good } 하나
    pick = { goods: [...new Set(list.map(String))].slice(0, MAX_GOODS), server: String(p.server || 'auto'), ns: p.ns !== false, ally: p.ally !== false, show: p.show !== false, min: p.min == null ? 100 : minOf(p.min),
      exp: expOf(p.exp), nbExp: expOf(p.nbExp), sph: sphOf(p), sphNA: true, nat: Array.isArray(p.nat) ? NATIONS.filter((x) => p.nat.includes(x)) : NATIONS, natAlly: p.natAlly !== false, natNpc: p.natNpc !== false, pref: p.pref !== false };
  }
  const f = snap.values['map.favs'];
  if (Array.isArray(f)) favs = f.map(String);
  sel.value = pick.server;
  $('ns').checked = pick.ns;
  $('ally').checked = pick.ally !== false;
  $('show').checked = pick.show !== false;
  showSw(pick.show !== false);
  $('min').value = String(pick.min);
  drawFilters();
  render();
  showStatus(snap.values['map.status']);
} catch { drawFilters(); render(); }

let lastAt = 0;
const onStatus = (s) => { if (s && s.at !== lastAt) { lastAt = s.at; showStatus(s); } };
try {
  await storage.subscribe((s) => onStatus(s.values['map.status']));
} catch { /* 아래 poll 로 */ }
// storage 구독이 안 오는 경우를 대비해 2초마다 직접 읽음
setInterval(() => { void storage.get('map.status').then(onStatus).catch(() => {}); }, 2000);

// 0.11.3 (2026-11-24): 남만무역 탭은 시세 지도가 다 그려진 뒤 따로 불러온다. 예전엔 맨 위 import 라서
// 남만 쪽 오류 하나(자료 없는 도시 null.length)로 패널 전체가 멈춰 고른 교역품·즐겨찾기가 안 보였다 (지도 그리기는 service 라 계속 보임)
import('./nanban.js').catch((e) => {
  const at = document.getElementById('nbAt');
  if (at) { at.textContent = `남만무역 탭 오류 · ${e?.message || e}`; at.classList.add('warn'); }
});

// 0.13.0 (2026-11-24 사용자): 웹사이트 링크. 패널이 직접 열 수 없어 storage ui.openSite 에 누른 시각을 쓰면
// service → sidecar 가 기본 브라우저로 real-time-dho.web.app 을 연다
{
  const b = $('site');
  // 1.1.1: 한 번도 안 눌렀으면 빛이 지나감 (storage ui.siteSeen). 설정 탭은 빨간 점 + 빛 (ui.setSeen)
  const g = document.querySelector('.tabs .gear'), dot = $('setDot');
  void (async () => {
    let v = {};
    try { v = (await storage.getSnapshot()).values; } catch { /* */ }
    if (b && v['ui.siteSeen'] !== true) b.classList.add('fresh');
    if (g && v['ui.setSeen'] !== true) { g.classList.add('fresh'); if (dot) dot.hidden = false; }
  })();
  g?.addEventListener('click', () => {
    g.classList.remove('fresh');
    if (dot) dot.hidden = true;
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.setSeen', value: true }] }).catch(() => {});
  });
  if (b) b.addEventListener('click', () => {
    b.classList.remove('fresh');
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.siteSeen', value: true }] }).catch(() => {});
    b.disabled = true;
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.openSite', value: { page: 'home', t: Date.now() } }] }).catch(() => {});
    setTimeout(() => { b.disabled = false; }, 2000);
  });
}

// 0.14.0: 업데이트 알림 띠. service(update.js)가 storage ui.update 에 새 버전을 쓰면 패널 맨 위에 보이고,
// '업데이트' → sidecar 가 웹 설치 페이지(real-time-dho.web.app/module.html)를 연다
{
  const box = $('upd'), txt = $('updText'), btn = $('updBtn');
  const show = (u) => {
    if (!box) return;
    box.hidden = !(u && u.v);
    if (u && u.v) txt.textContent = `새 버전 ${u.v} 이 나왔어요 (지금 ${u.cur})`;
  };
  if (btn) btn.addEventListener('click', () => {
    btn.disabled = true;
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.openSite', value: { page: 'install', t: Date.now() } }] }).catch(() => {});
    setTimeout(() => { btn.disabled = false; }, 2000);
  });
  try { show((await storage.getSnapshot()).values['ui.update']); } catch { /* */ }
  try { await storage.subscribe((s) => show(s.values['ui.update'])); } catch { /* */ }
  setInterval(() => { void storage.get('ui.update').then(show).catch(() => {}); }, 5000);
}

// 0.15.0 (2026-11-24 사용자): 웹 커뮤니티 공지 한 줄 (공유 서버 community/notice = { text, at }).
// 실시간(network.stream)으로 받고, 안 되면 60초마다 다시 읽는다. 공지가 없거나 못 읽으면 숨김.
// 글을 누르면 펼치고, '커뮤니티 ↗'는 웹사이트를 연다 (커뮤니티는 지도 오른쪽 아래 말풍선 아이콘)
{
  const box = $('notice'), txt = $('noticeText'), more = $('noticeMore');
  const show = (n) => {
    const t = n && typeof n.text === 'string' ? n.text.trim() : '';
    box.hidden = !t;
    txt.textContent = t;
    if (n && n.at) txt.title = `${new Date(n.at * 1000).toLocaleString('ko-KR', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })} 공지 · 누르면 펼치기`;
  };
  txt.addEventListener('click', () => box.classList.toggle('open'));
  more.addEventListener('click', () => {
    more.disabled = true;
    void storage.batch({ operations: [{ kind: 'set', key: 'ui.openSite', value: { page: 'home', t: Date.now() } }] }).catch(() => {});
    setTimeout(() => { more.disabled = false; }, 2000);
  });
  const read = async () => {
    const path = '/community/notice.json';
    const r = typeof network.requestBytes === 'function'
      ? await network.requestBytes('rtdb', { path, method: 'GET' }).then((x) => ({ status: x.status, body: new TextDecoder().decode(x.bytes) }))
      : await network.request('rtdb', { path, method: 'GET' });
    if (r.status === 200) show(JSON.parse(r.body));
  };
  let live = false, tree = null;
  void read().catch(() => {});
  if (typeof network.openStream === 'function') {
    void network.openStream('rtdb', { path: '/community/notice.json' }, (m) => {
      if (m.kind === 'state') { live = m.state === 'open' && live; return; }
      if (m.event !== 'put' && m.event !== 'patch') return;
      let msg; try { msg = JSON.parse(m.data); } catch { return; }
      const p = String(msg.path || '/');
      if (p === '/') tree = m.event === 'put' ? msg.data : { ...(tree || {}), ...(msg.data || {}) };
      else { tree = { ...(tree || {}) }; const k = p.replace(/^\//, ''); if (msg.data === null) delete tree[k]; else tree[k] = msg.data; }
      live = true;
      show(tree);
    }).catch(() => {});
  }
  setInterval(() => { if (!live && !document.hidden) void read().catch(() => {}); }, 60000);
}

// 0.16.0: 지도 말풍선 위치 초기화 (service 가 storage map.bubbleDir 을 보고 다시 그림)
{
  const b = $('bubbleReset');
  if (b) b.addEventListener('click', () => { void storage.batch({ operations: [{ kind: 'set', key: 'map.bubbleDir', value: {} }] }).catch(() => {}); });
}


