// 공유 서버(Firebase) 설정. 비워 두면 이 PC의 실시간감시 데이터만 보여준다.
// apiKey 는 공개용 값이라 웹에 그대로 두어도 된다 (쓰기 권한은 database.rules.json 이 막는다).
window.DHO_CONFIG = {
  apiKey: "AIzaSyA_AjVrTcsBaQu6235rCyXSgXa-vBkJRUY",
  databaseURL: "https://real-time-dho-default-rtdb.asia-southeast1.firebasedatabase.app",
  // 복제 DB (2026-12-05 사용자: 무료 DB 동시 연결은 100개까지 → 같은 내용을 담은 무료 프로젝트 4개를 더 만들어 500명까지).
  // 감지기·모듈은 위 databaseURL(A)과 아래 모두에 같은 시세를 동시에 올린다 (감지기·모듈은 이 파일을 사이트에서 받아 목록을 고침).
  // 웹은 A에 먼저 붙고, A가 꽉 차서 거절하면 아래로 넘어간다. 커뮤니티·패치노트·관리자·접속자 수는 A에만.
  // "apiKey|databaseURL" (apiKey 는 위와 같이 공개용 값)
  mirrors: [
    "AIzaSyAL7PvJ-TGFW4rv08igbVB4_3a6xiYtuFc|https://real-time-dho-2-default-rtdb.asia-southeast1.firebasedatabase.app",
    "AIzaSyADE75dYQbYDAA8PAbUe565E5ivcGWKiCg|https://real-time-dho-3-default-rtdb.asia-southeast1.firebasedatabase.app",
    "AIzaSyD9tt5in0F602UW8qPdNAp_oYdRD6XQ0vY|https://real-time-dho-4-default-rtdb.asia-southeast1.firebasedatabase.app",
    "AIzaSyDkYO5142jnJMIcDtQrxEAnpVXtfFnzfUU|https://real-time-dho-5-default-rtdb.asia-southeast1.firebasedatabase.app",
  ],
  // 왼쪽 아래 서버 선택 메뉴에 항상 보일 서버 (데이터가 들어온 다른 서버도 자동으로 추가됨)
  servers: ["헬레네", "폴라리스", "에이레네"],
  // 크로스 월드가 없는 단독 서버: 등록자(캐릭터)를 읽지 않는다. 실시간감시는 이 서버를 '원래 서버' 후보에서 뺀다
  solo: ["에이레네"],
  // 게임 서버 접속 주소 → 서버 (실시간감시가 지금 들어가 있는 서버를 아는 데 씀. 2026-11-11 확인)
  // 실시간감시 최신 버전: 지도를 연 PC의 실시간감시가 이보다 낮으면(또는 버전을 안 보내는 옛 exe면) "최신버전이 아닙니다. (최신버전 3.1)"
  latest: { "감지기": "3.57", "에이레네": "3.57", "모듈": "1.5.3" },   // "에이레네"는 3.55까지의 에이레네용 감지기에 새 버전을 알리려고 둔다 (3.56부터 감지기 하나) · 2026-12-21 사용자 "전부 다 즉시 배포": 3.54·1.4.7 (minVer 는 그대로, 구버전 안내 필요 없음) · 2026-12-14 사용자: 3.53·1.4.6 (구버전 안내·버전 기록·가격 유지) → 아니면 "최신버전으로 업데이트" 안내
  // 이보다 낮은 감지기·모듈은 웹이 다운로드 칸만 남기고 어둡게 + "최신버전(x)으로 다운로드하여 주세요." (하루동안 뜨지 않기). 최신이 아니라 최소 버전: 3.54~ 가 나와도 3.53 은 안 뜸
  minVer: { "감지기": "3.53", "에이레네": "3.53", "모듈": "1.4.6" },
  // 2026-11-21 사용자: 구글 드라이브 배포 중단 → download(드라이브 폴더) 뺌. 받기는 GitHub 릴리즈만
  // GitHub 릴리즈 바로 받기 (2026-11-20 사용자: 크롬·구글 드라이브 없이도). latest = 늘 마지막 릴리즈라 새 버전도 이 주소 그대로.
  // 파일 이름은 영어여야 함 (GitHub가 한글 이름을 default.exe로 바꿈). 릴리즈 페이지에는 '헬폴 감지기.exe' 같은 한글 이름표가 보임
  release: {
    page: "https://github.com/nakhunn-png/dho-realtime-price/releases/latest",
    // 3.56부터 감지기 하나로 세 서버 (2026-12-31 사용자). 예전 주소의 HelPol-·Eirene-Gamjigi.exe 도 같은 파일로 함께 올린다
    감지기: "https://github.com/nakhunn-png/dho-realtime-price/releases/latest/download/Gamjigi.exe",
  },
  // 2026-11-27 사용자 "돈은 절대 내기 싫어, 트래픽은 늘리고 싶어": 큰 지도 그림은 Firebase Hosting(월 10GB) 대신
  // GitHub 공개 저장소의 assets/ 를 jsDelivr(무료 CDN)로 받는다. 못 받으면 이 사이트의 map/ 그대로 (app.js setLayer)
  cdn: "https://cdn.jsdelivr.net/gh/nakhunn-png/dho-realtime-price@main/assets/",
  // 지도 왼쪽 아래 초록 불 옆 "건의사항 / 오류신고 (관리자 오픈카톡)" 링크
  kakao: "https://open.kakao.com/o/sX4V90Uc",
  addrs: { "203.242.208.218:9067": "헬레네", "203.242.208.228:9066": "폴라리스" },
  // 게임 서버 IP 대역 → 서버 (같은 서버도 접속할 때·해역을 옮길 때 IP와 포트가 바뀐다. 2026-11-12 로그로 확인한 대역)
  ranges: { "203.242.208.216-219": "헬레네", "203.242.208.226-229": "폴라리스" },
};
