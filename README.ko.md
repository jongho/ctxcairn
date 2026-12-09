<p align="center">
  <img src="src/assets/brand/ctxcairn-lockup.png" width="420" alt="CtxCairn">
</p>

<p align="center"><a href="README.md">English</a> | 한국어</p>

**AI 작업의 길동무.**

어떤 폴더든 열어 보고, 고치고, Git 으로 관리하는 가벼운 데스크톱 앱이다.
Windows · macOS · Linux 에서 같은 모습으로 돌고, 아주 큰 저장소에서도 바로 반응하며, 로그인 없이 쓴다.

- 두 가지 모드 — **Git 모드**에서는 이력 · 스테이징 · 브랜치 · 원격을, **편집 모드**에서는 파일을 다룬다.
  마크다운 · HTML · JSON · XML · 그림 · PDF · 폰트는 미리 보기로 보여 준다
- 어떤 폴더든 — Git 이 관리하지 않는 폴더도 열리고, 몇 번의 클릭으로 Git 저장소로 만들 수 있다
- 목표 — 아주 큰 저장소도 빠르게 열고, 부드럽게 스크롤하며, 메모리를 적게 쓴다
- 구조 — Tauri 2 앱 셸 + Rust 코어 + Solid UI
- 속도가 중요한 읽기(커밋 그래프 · 커밋 상세 · diff · 파일 내용)는 gitoxide 로 직접 한다.
  쓰기(커밋 · 브랜치 · 병합 · 푸시 등)와 상태류 조회(작업 폴더 상태 · 무시 규칙 · 파일 기록 · 찾기)는
  git CLI 로 해서 훅 · 설정 · credential helper 가 터미널에서 쓰던 그대로 동작한다. 암호를 물을 때는 앱의 창이 뜬다

> **참고:** 아직 배포 파일에 코드 서명이 없다.

## 스크린샷

GitHub 테마에 맞춰 라이트 또는 다크 화면으로 보인다.

**Git 모드** — 브랜치 그래프, 커밋 상세, diff

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/git-mode-dark.png">
  <img src="docs/screenshots/git-mode-light.png" alt="Git 모드">
</picture>

**편집 모드** — 파일 트리, 편집기, 미리 보기

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/edit-mode-dark.png">
  <img src="docs/screenshots/edit-mode-light.png" alt="편집 모드">
</picture>

## 할 수 있는 것

**Git 모드**

- 전체 브랜치 · 태그를 한 그래프로 본다. main 을 왼쪽에 고정하고, 필터 · 검색을 할 수 있다. 검색에는
  `author:`, `title:`, `id:`, `is:merge`, `after:` · `before:`, `OR`, `-낱말`, `"구절"` 연산자를 쓸 수 있다
- 아주 큰 저장소도 바로 열린다. 최신 커밋부터 그리고, 오래된 커밋은 작업하는 동안 뒤에 붙는다.
  큰 저장소의 커밋 정보는 앱 캐시 폴더에 저장해 두므로(저장소 안에는 쓰지 않는다) 다시 열 때 더 빠르다
- 커밋 상세, diff 뷰어(한 줄 · 나란히, 구문 강조), 파일 뷰어
- 파일 · 묶음 · 줄 단위 스테이징, 커밋 · amend
- 브랜치 만들기 · 전환 · 이름 바꾸기 · 지우기, fetch · pull · push
- 워크트리를 만들고 · 열고 · 잠그고 · 제거한다. 워크트리마다 무엇을 체크아웃했는지 그래프와 브랜치 목록에서 보인다.
  새 워크트리는 저장소 안 `.worktrees` 폴더에 만들고, `.git/info/exclude` 로 Git 이 이 폴더를 무시하게 한다(커밋되는 것은 없다).
  Git 무시 규칙을 따르지 않는 빌드 도구나 파일 감시 도구는 이 폴더 안까지 볼 수 있으므로, 설정에서 저장소 옆 폴더나 직접 고른 폴더로 바꿀 수 있다
- 병합 · rebase 와 충돌 해결
- 실행 취소 · 다시 실행, 작업 이력
- 저장소와 폴더를 등록해 두고 오간다

**편집 모드**

- 작업 폴더 파일 트리, Markdown · HTML 보기(HTML은 읽기 좋게 정리해 표시), JSON · XML 정리해 보기
- 이미지 · PDF 를 파일 뷰어에서 확대 · 축소하며 보기. PDF 는 글자를 선택 · 복사 · 검색할 수 있고, 옆 패널에서
  페이지 썸네일과 문서 목차를 본다
- 폰트 파일(TTF · OTF · WOFF · WOFF2 · TTC)을 견본 문장으로 보기. 크기와 가변 폰트 축을 바꿔 보고, 폰트 이름 · 버전 ·
  라이선스와 문자별 지원 범위(라틴 · 키릴 · 가나 · 한글, JIS X 0208 · GB 2312 · Big5 · KS X 1001 한자)를 본다.
  한자가 있는 폰트는 같은 한자를 언어별 모양으로 나란히 보여 주고, 세로쓰기 견본도 보여 준다
- 편집기(CodeMirror 6)로 고치기, 찾기 · 바꾸기. 대소문자 구분을 켜지 않으면 대소문자 · 악센트 · 전각/반각 차이를
  무시하고 찾는다
- 옛 인코딩(Shift_JIS · EUC-JP · GBK · Big5 · EUC-KR · windows-1251 · KOI8-R · windows-1252 등) 파일을 사용자의
  언어에 맞춰 알아보고, 저장할 때도 같은 인코딩으로 저장한다
- 저장하지 않은 편집 보존 — 앱을 종료해도 남고, 파일은 저장할 때만 바뀜
- 파일별 기록
- Git 저장소가 아닌 폴더도 열어 편집 · 검색할 수 있다(`.gitignore` 규칙은 그대로 따른다). 저장소 안의 폴더를 열면
  그 저장소가 열리고, 그 폴더만 따로 열 수도 있다
- 그런 폴더를 몇 번의 클릭으로 Git 저장소로 만든다. `.gitignore`를 추천하고, 커밋하지 않는 편이 나은 파일(키 · `.env` ·
  아주 큰 파일)을 먼저 알려 주며, 첫 커밋은 골라서 만든다. 새 폴더도 처음부터 저장소로 만들 수 있다

**공통**

- 두 모드 모두 상단 바에서 pull 하고, 자동 Pull 을 켤 수 있다. 자동 Pull 을 켠 폴더는 기본 5분마다 원격을 확인해
  새 커밋이 오면 fast-forward 로 받는다 — 다른 곳에서 push 하거나 병합한 작업을 곧 받아 보고 싶을 때 쓴다.
  병합 · rebase 를 하거나 비밀번호를 묻지는 않는다. 내 커밋이나 편집이 걸리면 멈추고 이유를 보여 준다
- 한국어 · 영어(날짜 · 숫자는 언어에 맞는 형식), 라이트 · 다크 테마, 명령 팔레트, 화면 배율.
  단축키는 어떤 자판 배열에서도 동작한다

## 설치

[Releases](../../releases) 에서 OS 에 맞는 파일을 받는다.

| OS | 파일 |
|---|---|
| macOS (Apple Silicon · Intel) | `.dmg` |
| Windows | `-setup.exe` 또는 `.msi` |
| Linux | `.AppImage`, `.deb`, `.rpm` 중 하나 |

아직 코드 서명이 없어 처음 실행할 때 경고가 뜬다.

- macOS: Finder 에서 앱을 우클릭하고 **열기** 를 고른다. 그래도 막히면 **시스템 설정 → 개인정보 보호 및 보안** 에서
  **그래도 열기** 를 누른다.
- Windows: SmartScreen 창에서 **추가 정보 → 실행** 을 누른다.

앱은 시작할 때와 하루에 한 번 GitHub 에서 새 릴리스가 나왔는지 확인하고, 있으면 도구 막대에 릴리스 페이지로 가는
"새 버전" 버튼을 보여 준다. 내려받기는 하지 않는다. **설정 → 새 버전 알림** 에서 끌 수 있다.

## 필요한 것

**사용할 때**

- [Git](https://git-scm.com/) — 쓰기(커밋 · 브랜치 · 병합 · 푸시 등)는 모두 git CLI 로 한다. 설정에 적은 경로를 먼저 쓰고,
  없으면 `PATH` 와 흔히 설치되는 위치에서 찾는다. 어디에도 없으면 OS 에 맞는 설치 방법을 보여 준다
- Windows: WebView2(Windows 10 · 11 에 들어 있다) · Linux: WebKitGTK

**빌드할 때**

- Rust 1.85 이상(edition 2024)
- Node.js 와 [pnpm](https://pnpm.io/)
- Tauri CLI(`cargo install tauri-cli`)와 OS 별 [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)
- [`just`](https://github.com/casey/just)
- Git 과 bash — 시험이 이것으로 고정 저장소를 만든다

## 빌드

### 1. 도구 설치 (컴퓨터마다 한 번)

| 도구 | 설치 방법 |
|---|---|
| Rust (stable, 1.85 이상) | [rustup](https://rustup.rs/) — 이후 가끔 `rustup update stable` |
| Node.js 22 | [nodejs.org](https://nodejs.org/) 또는 패키지 관리자 |
| pnpm | `corepack enable`(Node.js 에 들어 있다) 또는 [pnpm.io](https://pnpm.io/installation) 참고 |
| Tauri CLI | `cargo install tauri-cli --locked` |
| just | `cargo install just`, `brew install just`, `winget install Casey.Just` 중 하나 |
| Git 과 bash | 시험이 이것으로 고정 저장소를 만든다 (Windows 는 Git for Windows 에 bash 가 들어 있다) |

Tauri 가 쓰는 OS 라이브러리 (전체 목록: [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)):

- **macOS**: Xcode Command Line Tools — `xcode-select --install`
- **Windows**: Microsoft C++ Build Tools("C++를 사용한 데스크톱 개발")와 WebView2(Windows 10 · 11 에 이미 들어 있다)
- **Linux (Debian/Ubuntu)**:
  ```bash
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf build-essential
  ```

### 2. 코드와 UI 패키지 받기

```bash
git clone <저장소 URL> ctxcairn
cd ctxcairn
just setup                # pnpm install — package.json 이 바뀌면 다시 돌린다
```

### 3. 개발

```bash
just dev /path/to/repo    # 개발 모드 앱. UI 를 고치면 바로 반영되고, Rust 를 고치면 다시 빌드해 재시작한다
just bridge               # 브라우저에서 UI 만 작업할 때: 코어를 HTTP 로 127.0.0.1:1430 에 열고 …
just ui                   # … UI 는 http://localhost:1420 (두 터미널에서 함께 돌린다)
```

### 4. 확인

```bash
just test                 # Rust 시험 전체. src/bindings 의 TypeScript 타입도 다시 만든다
just check                # TypeScript 타입 검사와 clippy
just types                # UI 로 보내는 Rust 타입을 바꾼 뒤 src/bindings 만 다시 만들기
just bench /path/to/repo  # 저장소 열기 단계별 시간 재기 (릴리스 빌드)
```

`src/bindings` 에 다시 만들어진 파일은 그 원인이 된 Rust 변경과 같은 커밋에 넣는다.

### 5. 앱 빌드

```bash
just build                # 설치 파일 없이 릴리스 실행 파일만 — target/release/ctxcairn-app
just run /path/to/repo    # 빌드한 뒤 저장소를 열고 명령별 시간을 출력
cargo tauri build         # 이 OS 용 설치 파일, target/release/bundle/ 에 생긴다
just app                  # macOS: CtxCairn.app 만
just install              # macOS: CtxCairn.app 을 만들어 ~/Applications 로 옮긴다
```

`cargo tauri build` 는 돌리는 OS 의 설치 파일을 만든다. macOS 는 `.dmg` 와 `.app`, Windows 는 `.msi` 와 `-setup.exe`,
Linux 는 `.deb` · `.rpm` · `.AppImage` 이다. 다른 OS 용은 만들 수 없으니 아래 릴리스 워크플로를 쓴다. 코드 서명은 하지 않는다.

### 6. GitHub Actions 릴리스 빌드

버전 태그(`v*`)를 올리면 GitHub Actions 에서 macOS · Windows · Linux 를 빌드해 설치 파일을 초안 릴리스에 올린다
(`.github/workflows/release.yml`). Actions 탭에서 손으로 돌릴 수도 있고, 이때는 한 OS 만 고를 수 있다.

### 디스크 공간

빌드 결과물은 금방 커진다. `target/` 에는 디버그 · 릴리스 · 시험 빌드가 따로 쌓여 수 GB 를 넘길 수 있고,
`node_modules/` 도 수백 MB 를 차지한다.

- `just size` 로 `target/` · `node_modules/` · `dist/` 크기를 본다.
- `just clean` 은 `target/` 과 `dist/` 를 지운다(다음 빌드는 처음부터 한다). `just clean-all` 은 `node_modules/` 까지 지운다.
- 빌드 결과물을 다른 디스크에 두려면 `CARGO_TARGET_DIR` 을 그쪽 폴더로 정한다. `tmpfs` 로 된 `/tmp` 처럼 작거나
  메모리에 올라가는 폴더는 피한다. 디스크가 차면 분명한 메시지 대신 이상한 링크 오류나 시험 실패로 나타난다.
- `just run` · `just bench` · `cargo tauri build` 는 디버그 빌드 옆에 릴리스 빌드를 하나 더 만들어 크기가 대략 두 배가 된다.

## 구조

```
crates/
  ctxcairn-graph/      이력 걷기 · 위상 정렬 · 레인 배정
  ctxcairn-read/       커밋 상세 · diff · 파일 읽기 · 구문 강조
  ctxcairn-write/      git CLI 실행기 · 상태 읽기 · 작업 로그
  ctxcairn-session/    저장소 세션 · 명령 창구 · UI 타입
  ctxcairn-devserver/  개발용 브리지 (브라우저에서 UI 를 만들 때)
src-tauri/             앱 셸
src/                   UI (Solid + TypeScript)
fixtures/              시험용 고정 저장소
```

## 라이선스

[GPL-3.0-or-later](LICENSE) © Jongho Lim
