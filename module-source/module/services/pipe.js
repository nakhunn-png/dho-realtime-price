// background service: Navigator가 켜지면 상주 sidecar `price`를 시작한다.
// 0.4.0부터 게임 화면 HUD는 sidecar(price-side.exe)가 직접 그린다 (Navigator 모듈 HUD는 측량이 없으면 숨고,
// service ↔ HUD 메시지도 오가지 않아서. 2026-11-22). service는 시작, 설정 전달, 문제가 생겼을 때 Navigator 알림만 맡는다.
// 4단계: sidecar가 읽고·HUD를 그리고·공유 서버(진짜 서버, 0.6.0부터)에 올린다. 자세한 기록은 sidecar가 데이터 폴더의 side-log.txt 에 남긴다.
// 0.5.1: 설정 '캐릭터 이름'(등록자)을 sidecar에 넘긴다. 시작할 때는 input으로, 바뀌면 handle.send로.
import { sidecars, notifications, settings, storage, telemetry } from '@dho/sdk';
import { noteSidecar, setMapPower, startPriceMap } from './pricemap.js';
import { startUpdateCheck } from './update.js';

const alarm = (body) => {
  void notifications.show({ title: '시세 모듈', body, level: 'error', durationMs: 10000 }).catch(() => {});
};

const nameOf = (values) => String(values?.character ?? '').trim();
const hudOffOf = (values) => values?.['hud-off'] === true;

// 1.0.14: sidecar 가 알려 준 저장된 캐릭터 이름 목록 → storage ui.names (패널 '캐릭터 이름 재지정'이 보여 준다)
const noteNames = (d) => {
  if (!d || d.kind !== 'names' || !Array.isArray(d.names)) return;
  const value = { names: d.names.filter((n) => typeof n === 'string'), current: typeof d.current === 'string' ? d.current : null, at: Date.now() };
  void storage.batch({ operations: [{ kind: 'set', key: 'ui.names', value }] }).catch(() => {});
};

// 1.5.1 (2026-12-30 사용자): 네비를 누가 읽는지 sidecar 가 알려 준다 → storage ui.navi (패널 설정의 네비 줄)
const noteNav = (d) => {
  if (!d || d.kind !== 'nav') return;
  const value = { on: d.on === true, busy: d.busy === true, reads: d.reads === true, other: typeof d.other === 'string' ? d.other : null };
  void storage.batch({ operations: [{ kind: 'set', key: 'ui.navi', value }] }).catch(() => {});
};

// 2027-01-02 (사용자): OBS 「브라우저」 소스에 넣는 방송용 주소 → storage ui.cast (패널 설정의 「방송용 주소 복사」)
const noteCast = (d) => {
  if (!d || d.kind !== 'cast') return;
  void storage.batch({ operations: [{ kind: 'set', key: 'ui.cast', value: typeof d.url === 'string' ? d.url : null }] }).catch(() => {});
};

const onEvent = (event) => {
  if (event.kind === 'message') { noteSidecar(event.data); noteNames(event.data); noteNav(event.data); noteCast(event.data); }
  if (event.kind === 'state' && (event.state === 'backoff' || event.state === 'stopped')) {
    const why = event.reason ? ` · ${event.reason.code}` : '';
    alarm(`시세 읽기 프로그램 ${event.state === 'backoff' ? '다시 시작 중' : '멈춤'}${why}`);
  }
};

let name = '';
let hudOff = false;
try {
  const v = (await settings.getSnapshot()).values;
  name = nameOf(v);
  hudOff = hudOffOf(v);
} catch {
  // 설정을 못 읽어도 화면에서 읽은 이름으로 계속한다
}

// 1.0.3: 패널의 'HUD 끄기' (1.0.4 이름 바꿈) (storage ui.hudOff). Navigator 설정(hud-off)과 둘 중 하나라도 켜면 숨긴다
let hudOffSet = hudOff, hudOffPanel = false;
try { hudOffPanel = (await storage.getSnapshot()).values['ui.hudOff'] === true; } catch { /* */ }
hudOff = hudOffSet || hudOffPanel;
let handle = null;
const pushHud = () => {
  const off = hudOffSet || hudOffPanel;
  if (off === hudOff) return;
  hudOff = off;
  void handle?.send({ kind: 'hud', off }).catch(() => {});
};
// 1.0.6: HUD 위치 (storage ui.hudPos = {x, y} 또는 null)
let hudPos = null;
try { hudPos = (await storage.getSnapshot()).values['ui.hudPos'] ?? null; } catch { /* */ }
const pushPos = (v) => {
  const next = v ?? null;
  if (JSON.stringify(next) === JSON.stringify(hudPos)) return;
  hudPos = next;
  void handle?.send({ kind: 'hudpos', x: next?.x ?? null, y: next?.y ?? null }).catch(() => {});
};
// 1.2.0: HUD 색·크기 (storage ui.hudStyle, 패널 설정 탭)
let hudStyle = null;
try { hudStyle = (await storage.getSnapshot()).values['ui.hudStyle'] ?? null; } catch { /* */ }
const pushStyle = (v) => {
  const next = v ?? null;
  if (JSON.stringify(next) === JSON.stringify(hudStyle)) return;
  hudStyle = next;
  void handle?.send({ kind: 'hudstyle', style: next }).catch(() => {});
};
// 1.4.3 (2026-12-11 사용자): 모듈 전원 (storage ui.off, 패널 맨 위 스위치). 끄면 sidecar 는 게임 창을 읽지 않고(캡처·올리기·HUD 멈춤)
// 지도 말풍선도 지운다. sidecar 자체는 살려 둔다 — 웹 지도 열기·캐릭터 이름 저장은 sidecar 가 하므로
let powerOff = false;
try { powerOff = (await storage.getSnapshot()).values['ui.off'] === true; } catch { /* */ }
setMapPower(powerOff);
const pushPower = (v) => {
  const off = v === true;
  if (off === powerOff) return;
  powerOff = off;
  setMapPower(off);
  void handle?.send({ kind: 'power', off }).catch(() => {});
};
try {
  handle = await sidecars.startResident('price', { input: { stage: 4, character: name, hudOff, hudPos, hudStyle, off: powerOff } }, onEvent);
} catch (error) {
  alarm(`시세 읽기 프로그램 시작 실패 · ${error?.code ?? 'sdk.failed'}`);
}

// 2027-01-01 (사용자, Navigator 제작자 안내): Navigator 가 읽은 배 좌표·방향을 sidecar 에 넘긴다 → sidecar 는 바다에서 좌표를 읽으려고 화면을 복사하지 않는다.
// 바뀌면 바로(0.2초에 한 번까지), 그대로여도 1초마다 보낸다. 못 읽게 되면 좌표 없이 한 번 보낸다 → sidecar 가 곧바로 직접 읽는다
const NAVI_MIN_MS = 200, NAVI_KEEP_MS = 1000, NAVI_BLINK_MS = 1000;
let navi = null, naviSent = null, naviAt = 0, naviGone = 0;
const pushNavi = () => {
  const now = Date.now();
  if (navi && naviGone && now - naviGone > NAVI_BLINK_MS) navi = null;   // 잠깐(1초) 못 읽은 것은 끊긴 것으로 치지 않는다
  const text = JSON.stringify(navi);
  if (!navi && !naviSent) return;
  if (navi && now - naviAt < (text === naviSent ? NAVI_KEEP_MS : NAVI_MIN_MS)) return;
  naviSent = navi && text; naviAt = now;
  void handle?.send({ kind: 'navi', ...navi }).catch(() => {});
};
let stopNavi = () => {};
try {
  stopNavi = await telemetry.subscribe((s) => {
    const p = s.position, h = s.heading;
    const live = p?.quality === 'live' && p.value;
    naviGone = live ? 0 : naviGone || Date.now();
    if (live) navi = { x: p.value.x, y: p.value.y, hd: h?.quality === 'live' && h.value ? h.value.degrees : null };
    pushNavi();
  });
} catch {
  // 좌표를 못 받으면 sidecar 가 전처럼 직접 읽는다
}
const naviPoll = setInterval(pushNavi, NAVI_MIN_MS);

let stopSettings = () => {};
try {
  stopSettings = await settings.subscribe(({ values }) => {
    // 1.0.1: 게임 화면 알림 끄기
    hudOffSet = hudOffOf(values);
    pushHud();
    const next = nameOf(values);
    if (next === name) return;
    name = next;
    void handle?.send({ kind: 'character', character: name }).catch(() => {});
  });
} catch {
  // 설정 바뀜을 못 받으면 Navigator를 다시 켤 때 반영된다
}

// 0.13.0: 패널 '웹사이트 열기' → storage ui.openSite (누른 시각) → sidecar가 기본 브라우저로 연다 (SDK에 주소 여는 API가 없음).
// 켤 때 이미 있던 값은 건너뛴다 (Navigator를 다시 켤 때마다 열리지 않게)
// 1.0.8: 새 버전(ui.update.v)을 sidecar 에도 알려 게임 화면 HUD 로 한 번 보여 준다 (Navigator 알림은 놓치기 쉬움)
let updSent = null;
const pushUpdate = (u) => {
  const v = u && typeof u.v === 'string' ? u.v : null;
  if (v === updSent) return;
  updSent = v;
  void handle?.send({ kind: 'update', v }).catch(() => {});
};
let siteSeen = null, stopSite = () => {};
// 1.0.14: 패널 '캐릭터 이름 재지정' 저장 (storage ui.namesSet = {names, at}) → sidecar 가 캐릭터이름.txt 를 바꾸고 다시 확인. 켤 때 있던 값은 건너뜀
let namesSeen = null;
// 1.5.1: 패널 네비 「새로고침」 (storage ui.navAgain = 누른 시각). 켤 때 있던 값은 건너뜀
let navSeen = null;
try {
  const snap0 = (await storage.getSnapshot()).values;
  siteSeen = snap0['ui.openSite'] ?? null;
  namesSeen = snap0['ui.namesSet'] ?? null;
  navSeen = snap0['ui.navAgain'] ?? null;
  pushUpdate(snap0['ui.update']);
  stopSite = await storage.subscribe((s) => {
    const ns = s.values['ui.namesSet'] ?? null;
    if (ns && JSON.stringify(ns) !== JSON.stringify(namesSeen)) {
      namesSeen = ns;
      if (Array.isArray(ns.names)) void handle?.send({ kind: 'names-set', names: ns.names }).catch(() => {});
    }
    const na = s.values['ui.navAgain'] ?? null;
    if (na !== null && na !== navSeen) { navSeen = na; void handle?.send({ kind: 'nav' }).catch(() => {}); }
    pushPower(s.values['ui.off']);
    hudOffPanel = s.values['ui.hudOff'] === true;
    pushHud();
    pushPos(s.values['ui.hudPos']);
    pushStyle(s.values['ui.hudStyle']);
    pushUpdate(s.values['ui.update']);
    const v = s.values['ui.openSite'] ?? null;
    if (v == null || JSON.stringify(v) === JSON.stringify(siteSeen)) return;
    siteSeen = v;
    void handle?.send({ kind: 'open-site', page: v && typeof v === 'object' && v.page === 'install' ? 'install' : 'home' }).catch(() => {});
  });
} catch {
  // 못 받으면 링크만 안 열린다
}

// 1.4.3: 전원 스위치는 구독이 끊겨도 2초 안에 맞도록 한 번 더 확인
const powerPoll = setInterval(() => { void storage.get('ui.off').then(pushPower).catch(() => {}); }, 2000);

// 0.14.0: 업데이트 알림 (services/update.js)
let stopUpdate = () => {};
try { stopUpdate = startUpdateCheck(); } catch { /* 알림만 못 함 */ }

// 0.7.0: 시세 지도 (패널에서 고른 교역품의 100% 넘는 시세를 Navigator 지도에)
let stopMap = () => {};
try {
  stopMap = await startPriceMap();
} catch (error) {
  alarm(`시세 지도 시작 실패 · ${error?.code ?? 'sdk.failed'}`);
}

addEventListener('dho-service-stop', () => { stopMap(); stopNavi(); clearInterval(naviPoll); stopSettings(); stopSite(); stopUpdate(); clearInterval(powerPoll); void handle?.stop(); }, { once: true });
