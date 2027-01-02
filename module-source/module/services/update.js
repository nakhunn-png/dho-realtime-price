// 0.14.0 (2026-11-24 사용자): 업데이트 알림. Navigator는 모듈 버전을 비교하지도, 새 버전을 알려 주지도 않는다.
// 웹(real-time-dho.web.app)에 같이 배포하는 /module/latest.json 을 켤 때와 6시간마다 읽어,
// 이 모듈보다 새 버전이면 storage `ui.update` 에 쓰고(패널 맨 위 띠) Navigator 알림을 버전마다 한 번 띄운다.
// 설치는 패널 버튼 → sidecar가 웹 설치 페이지(/module.html)를 연다 (원클릭 설치 링크가 거기 있음).
import { network, notifications, storage } from '@dho/sdk';

export const VERSION = '1.5.6';   // manifest.json version 과 같아야 함 (module-release.mjs 가 확인)
const EVERY_MS = 6 * 60 * 60 * 1000;

const num = (v) => String(v || '').split('.').map((x) => parseInt(x, 10) || 0);
export const newer = (a, b) => {   // a 가 b 보다 새 버전인가
  const x = num(a), y = num(b);
  for (let i = 0; i < Math.max(x.length, y.length); i++) if ((x[i] || 0) !== (y[i] || 0)) return (x[i] || 0) > (y[i] || 0);
  return false;
};

const readLatest = async () => {
  const path = '/module/latest.json';
  if (typeof network.requestBytes === 'function') {
    const r = await network.requestBytes('site', { path, method: 'GET' });
    if (r.status !== 200) return null;
    return JSON.parse(new TextDecoder().decode(r.bytes));
  }
  const r = await network.request('site', { path, method: 'GET' });
  return r.status === 200 ? JSON.parse(r.body) : null;
};

const check = async () => {
  let latest = null;
  try { latest = await readLatest(); } catch { return; }   // 못 읽으면 다음에
  const v = latest && typeof latest.version === 'string' ? latest.version : null;
  const has = !!v && newer(v, VERSION);
  const snap = (await storage.getSnapshot()).values;
  const value = has ? { v, cur: VERSION, note: String(latest.note || '').slice(0, 120), at: Date.now() } : null;
  const old = snap['ui.update'] ?? null;
  if ((old && old.v) !== (value && value.v)) {
    await storage.batch({ operations: [value ? { kind: 'set', key: 'ui.update', value } : { kind: 'remove', key: 'ui.update' }] });
  }
  if (has && snap['ui.updateTold'] !== v) {
    await storage.batch({ operations: [{ kind: 'set', key: 'ui.updateTold', value: v }] });
    void notifications.show({ title: '타이거냥이 시세공유 및 남만 모듈', body: `새 버전 ${v} 이 나왔어요 (지금 ${VERSION}). 패널 맨 위 '업데이트' 버튼으로 설치하세요.`, level: 'info', durationMs: 12000 }).catch(() => {});
  }
};

export const startUpdateCheck = () => {
  void check().catch(() => {});
  const id = setInterval(() => { void check().catch(() => {}); }, EVERY_MS);
  return () => clearInterval(id);
};
