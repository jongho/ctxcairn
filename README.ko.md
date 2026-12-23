<p align="center">
  <img src="src/assets/brand/ctxcairn-lockup.png" width="420" alt="CtxCairn">
</p>

<p align="center"><a href="README.md">English</a> | 한국어</p>

**AI 작업의 발자취를 한눈에.**

*CtxCairn*은 '컨텍스트 케언'으로 읽는다('씨티엑스 케언'도 된다). 케언(cairn)은 길을 표시하려고 쌓은 돌무더기다.

어떤 폴더든 열어 보고 고치고 Git으로 관리하는 가벼운 데스크톱 앱.
AI 코딩·문서 작업 에이전트 곁에 띄워 두고 실시간 변경 사항을 따라가며 무거운 IDE 없이 코드와 문서를 검토·수정해 원하는 부분만 안전하게 커밋 가능.
Windows, macOS, Linux에서 같은 모습으로 동작하며 아주 큰 저장소에서도 바로 반응하고 로그인 없이 사용 가능.

- **두 가지 모드**: **Git 모드**에서는 이력, 스테이징, 브랜치, 워크트리, 원격을 다루고 **편집 모드**에서는 파일을 다룬다.
  Markdown, HTML, JSON, XML, YAML, 이미지, PDF, Word·한글 문서, 폰트는 미리 보기를 제공한다.
- **CtxCairn Preview**: 함께 설치되는 작은 앱. 파일 관리자의 "다음으로 열기"로 파일 하나를 보기 전용으로 연다.
- **어떤 폴더든**: Git이 관리하지 않는 폴더도 바로 열리며 클릭 몇 번으로 Git 저장소로 전환한다.
- **목표**: 아주 큰 저장소도 빠르게 열고 부드럽게 스크롤하며 메모리를 적게 쓴다.
- **구조**: Tauri 2 앱 셸 + Rust 코어 + Solid UI.
- 속도가 중요한 읽기(커밋 그래프, 커밋 상세, diff, 파일 내용)는 gitoxide로 직접 처리한다.
  쓰기(커밋, 브랜치, 병합, 푸시 등)와 상태 조회(작업 폴더 상태, 무시 규칙, 파일 기록, 검색)는
  git CLI로 실행해 훅, 설정, credential helper가 터미널에서 쓰던 그대로 동작한다. 비밀번호가 필요하면 터미널 대신 앱 창이 뜬다.

> **참고:** 아직 배포 파일에 코드 서명이 없다.

## 스크린샷

GitHub 테마에 맞춰 라이트 또는 다크 화면으로 보인다.

**Git 모드**: 브랜치 그래프, 커밋 상세, diff

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/git-mode-dark.png">
  <img src="docs/screenshots/git-mode-light.png" alt="Git 모드">
</picture>

**편집 모드**: 파일 트리, 편집기, 미리 보기

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/edit-mode-dark.png">
  <img src="docs/screenshots/edit-mode-light.png" alt="편집 모드">
</picture>

## 할 수 있는 것

**Git 모드**

- 전체 브랜치와 태그를 한 그래프로 본다. `main`을 왼쪽에 고정하며 필터와 검색을 지원한다. 검색에는
  `author:`, `title:`, `id:`, `is:merge`, `after:`·`before:`(기간 입력 칸과 연동), `OR`, `-낱말`, `"구절"` 연산자를 쓸 수 있다.
- 아주 큰 저장소도 바로 열린다. 최신 커밋부터 먼저 그리고 오래된 커밋은 작업하는 동안 뒤에 붙는다.
  큰 저장소의 커밋 정보는 앱 캐시 폴더에 저장해 두므로(저장소 안에는 쓰지 않는다) 다시 열 때 더 빠르다.
- 커밋 상세, diff 뷰어(인라인·나란히 보기, 구문 강조), 파일 뷰어를 제공한다.
- 파일·블록·줄 단위로 스테이징하고 커밋과 amend를 실행한다.
- 브랜치 생성, 전환, 이름 바꾸기, 삭제와 fetch, pull, push를 지원한다.
- 워크트리를 만들고 열고 잠그거나 풀며 정리(prune), 복구(repair), 제거한다. 워크트리마다 무엇을 체크아웃했는지 그래프와 브랜치 목록에 표시된다.
  새 워크트리는 저장소 안 `.worktrees` 폴더에 만들고 `.git/info/exclude`로 Git이 이 폴더를 무시하게 한다(커밋되는 것은 없다).
  Git 무시 규칙을 따르지 않는 빌드 도구나 파일 감시 도구는 이 폴더 안까지 볼 수 있으므로 설정에서 저장소 옆 폴더나 직접 고른 폴더로 바꿀 수 있다.
- 병합, rebase와 충돌 해결을 지원한다.
- 실행 취소·다시 실행과 작업 이력을 제공한다.
- 열기 창(`Ctrl/⌘ O`, 글자를 치면 거름)에서 빠르게 오간다. 관리 창(`Ctrl/⌘ Shift O`)에서 저장소와 폴더, 안의 저장소를 찾아 주는
  상위 폴더를 등록하고 Clone한다.
- 열린 저장소 안의 저장소(서브모듈, 하위 폴더에 받아 둔 별도 저장소)는 따로 다룬다. 변경 목록에 저장소마다 한 줄로 나오고
  실수로 스테이징되지 않으며, 서브모듈 변경은 가리키는 커밋으로 보여 준다. 관리 창의 현재 작업 구역에서 들어온 경로와 안의 저장소를 보고,
  마우스나 키로 들어갔다가 돌아올 수 있다(`Ctrl/⌘ Shift Backspace`는 바깥으로).
  여러 저장소가 든 폴더는 저장소마다 브랜치, 마지막 커밋, 변경 수를 보여 주고, 그 폴더를 저장소로 만들 때 안의 저장소를 `.gitignore`에 넣을지 묻는다.

**편집 모드**

- 작업 폴더 파일 트리를 실시간으로 감시하며 빠른 열기(`Ctrl/⌘ P`)와 편집기 여백의 변경 표시선을 제공한다.
- Markdown, HTML 미리 보기(스크롤 동기화 나란히 보기, 문서 목차, 역링크와 위키링크, 코드 블록 복사 버튼, HTML 읽기 보기)와
  JSON, JSONL/NDJSON, XML, YAML 정리·접기 보기를 지원한다.
- 이미지와 PDF를 파일 뷰어에서 확대·축소하며 본다. PDF는 글자를 선택, 복사, 검색하며 옆 패널에서
  페이지 썸네일과 문서 목차를 확인한다. HEIC·HEIF 사진은 앱이 직접 풀어서 모든 운영체제에서 보인다.
- Word(DOCX)와 한글(HWP, HWPX) 문서를 쪽 단위로 확대·축소하고 찾으며 본다(보기 전용). 문서에 쓰인 글꼴이 시스템에 없으면 앱에 넣은
  명조·고딕 글꼴(마루부리, Pretendard, Literata, Inter)로 대신한다. 설정에서 앱 글꼴을 먼저 쓰게 하면 어느 컴퓨터에서나
  같은 모양으로 보인다. 문서와 PDF는 폭에 맞춰 열되 125%보다 크게 열지는 않는다.
- 폰트 파일(TTF, OTF, WOFF, WOFF2, TTC)을 원하는 크기의 견본 문장으로 본다. 가변 폰트 축을 조절하고 폰트 이름, 버전,
  라이선스와 문자별 지원 범위(라틴, 키릴, 가나, KS X 1001을 포함한 한글, JIS X 0208·GB 2312·Big5·KS X 1001 한자)를 확인한다.
  한자가 있는 폰트는 같은 한자를 언어별 모양으로 나란히 보여 주고 세로쓰기 견본도 보여 준다.
- 내장 편집기(CodeMirror 6)로 파일을 고치며 폴더 전체 찾기·바꾸기, 줄 끝(LF/CRLF/CR) 감지·변환, 보기 배경 설정을 지원한다.
  대소문자 구분을 켜지 않으면 대소문자, 악센트, 전각/반각 차이를 무시하고 찾는다.
- 폴더 안의 저장소는 트리에 표시하고, 커밋하지 않은 변경이 있으면 점을 찍는다. 그 안의 파일도 평소처럼 열고 저장하지만
  파일 기록과 변경 표시는 그 저장소의 몫으로 남긴다. 폴더 전체 찾기에 포함할 수 있고(그 결과는 바꾸지 않는다),
  빠른 열기에서 `저장소이름/`으로 시작하면 그 저장소 안을 찾는다. 아직 받지 않은 서브모듈은 받을 수 있다.
- 옛 인코딩(Shift_JIS, EUC-JP, GBK, Big5, EUC-KR, windows-1251, KOI8-R, windows-1252 등) 파일을 사용자
  언어에 맞춰 알아보고 저장할 때도 같은 인코딩으로 저장한다.
- 저장하지 않은 편집은 앱을 종료해도 초안으로 남으며 실제 파일은 저장할 때만 바뀐다.
- 파일별 변경 기록을 본다.
- Git 저장소가 아닌 폴더도 열어 편집하고 검색한다(`.gitignore` 규칙은 그대로 따른다). 저장소 안의 폴더를 열면
  그 저장소가 열리며 원하면 그 폴더만 따로 열 수도 있다.
- Git이 관리하지 않는 폴더도 클릭 몇 번으로 Git 저장소로 만든다. `.gitignore`를 추천하고 커밋하지 않는 편이 나은 파일(키, `.env`,
  아주 큰 파일)을 먼저 알려 주며 첫 커밋은 선택해 만든다. 새 폴더도 처음부터 저장소로 만들 수 있다.

**CtxCairn Preview**

- 파일 관리자의 "다음으로 열기", 끌어다 놓기, 파일 열기 창으로 연 파일을 창마다 하나씩 보여 주는 보기 전용 앱. 파일을 고치지 않는다.
- Markdown과 HTML은 렌더링해서, JSON과 XML은 들여쓰기를 맞춰서, YAML은 그대로 색과 접기를 넣어 보여 준다. 코드와 텍스트는 구문을
  강조하고, 이미지, PDF, Word·한글 문서, 폰트는 파일 뷰어와 같은 모습으로 보여 준다.
- 문서 안의 이미지는 그 문서의 폴더와 그 아래에 있는 것만 보여 준다.
- 테마, 언어, 글꼴은 CtxCairn을 따르고, **CtxCairn에서 열기**를 누르면 편집할 수 있게 연다.
- 이미 정해 둔 기본 앱은 바꾸지 않는다. macOS는 `.ts`를 동영상으로 보므로 이 파일은 "다음으로 열기"에 나오지 않는다. macOS 26 이전 버전에서는 `.toml`, `.sql`, `.ini`, `.cfg`도 나오지 않는다.

**공통**

- 두 모드 모두 상단 바에서 pull하거나 폴더별로 자동 Pull을 켤 수 있다. 자동 Pull을 켠 폴더는 기본 5분마다 원격을 확인해
  새 커밋이 오면 fast-forward로 받는다. 다른 곳에서 push하거나 병합한 작업을 곧바로 따라가고 싶을 때 유용하다.
  병합이나 rebase를 하거나 비밀번호를 묻지는 않으며 내 커밋이나 미저장 편집이 걸리면 멈추고 이유를 알려 준다.
- 한국어·영어(날짜와 숫자는 언어에 맞는 형식), 라이트·다크 테마, 명령 팔레트, 화면 배율, 보조 키를 길게 눌러 보는
  단축키 힌트를 지원한다. 단축키는 어떤 자판 배열에서도 동작한다.

## 설치

[Releases](../../releases)에서 OS에 맞는 파일을 받는다.

| OS | 파일 |
|---|---|
| macOS (Apple Silicon·Intel) | `.dmg` (두 앱을 모두 `Applications`로 끌어다 놓는다) |
| Windows | `-setup.exe` 또는 `.msi` |
| Linux | `.deb`, `.rpm`, `.AppImage` 중 하나 (`.AppImage`에는 CtxCairn Preview가 없다) |

아직 코드 서명이 없어 처음 실행할 때 경고가 뜬다.

- macOS: Finder에서 앱을 우클릭하고 **열기**를 고른다. 그래도 막히면 **시스템 설정 → 개인정보 보호 및 보안**에서
  **그래도 열기**를 누른다.
- Windows: SmartScreen 창에서 **추가 정보 → 실행**을 누른다.

앱은 시작할 때와 하루에 한 번 GitHub에서 새 릴리스가 나왔는지 확인하고 있으면 도구 막대에 릴리스 페이지로 가는
"새 버전" 버튼을 보여 준다. 내려받기는 하지 않는다. **설정 → 일반 → 새 버전 알림**에서 끌 수 있다.

## 필요한 것

**사용할 때**

- [Git](https://git-scm.com/): Git 기능을 쓸 때 필요하다(모든 쓰기와 상태 조회는 git CLI로 실행하며 일반 폴더 열기·편집은 Git 없이도 동작한다).
  설정에 적은 경로를 먼저 쓰고 없으면 `PATH`와 기본 설치 위치에서 찾는다. 어디에도 없으면 OS에 맞는 설치 방법을 보여 준다.
- Windows: WebView2(Windows 10·11에 들어 있다) / Linux: WebKitGTK.

**빌드할 때**

- Rust 1.85 이상(edition 2024)
- Node.js와 [pnpm](https://pnpm.io/)
- Tauri CLI(`cargo install tauri-cli --locked`)와 OS별 [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)
- [`just`](https://github.com/casey/just)
- Git과 bash: 테스트가 이것으로 고정 저장소를 만든다

## 빌드

### 1. 도구 설치 (컴퓨터마다 한 번)

| 도구 | 설치 방법 |
|---|---|
| Rust (stable, 1.85 이상) | [rustup](https://rustup.rs/) (이후 주기적으로 `rustup update stable`) |
| Node.js 22 | [nodejs.org](https://nodejs.org/) 또는 패키지 관리자 |
| pnpm | `corepack enable`(Node.js에 들어 있다) 또는 [pnpm.io](https://pnpm.io/installation) 참고 |
| Tauri CLI | `cargo install tauri-cli --locked` |
| just | `cargo install just`, `brew install just`, `winget install Casey.Just` 중 하나 |
| Git과 bash | 테스트가 이것으로 고정 저장소를 만든다 (Windows는 Git for Windows에 bash가 들어 있다) |

Tauri가 쓰는 OS 라이브러리 (전체 목록: [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)):

- **macOS**: Xcode Command Line Tools (`xcode-select --install`)
- **Windows**: Microsoft C++ Build Tools("C++를 사용한 데스크톱 개발")와 WebView2(Windows 10·11에 이미 들어 있다)
- **Linux (Debian/Ubuntu)**:
  ```bash
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf build-essential
  ```

### 2. 코드와 UI 패키지 받기

```bash
git clone <저장소 URL> ctxcairn
cd ctxcairn
just setup                # pnpm install — package.json이 바뀌면 다시 돌린다
```

### 3. 개발

```bash
just dev /path/to/repo    # 개발 모드 앱. UI를 고치면 바로 반영되고, Rust를 고치면 다시 빌드해 재시작한다
just bridge               # 브라우저에서 UI만 작업할 때: 코어를 HTTP로 127.0.0.1:1430에 열고 …
just ui                   # … UI는 http://localhost:1420 (두 터미널에서 함께 돌린다)
```

### 4. 확인

```bash
just test                 # Rust 테스트 전체. src/bindings의 TypeScript 타입도 다시 만든다
just check                # TypeScript 타입 검사와 clippy
just types                # UI로 보내는 Rust 타입을 바꾼 뒤 src/bindings만 다시 만들기
just bench /path/to/repo  # 저장소 열기 단계별 시간 재기 (릴리스 빌드)
```

`src/bindings`에 다시 만들어진 파일은 그 원인이 된 Rust 변경과 같은 커밋에 넣는다.

### 5. 앱 빌드

```bash
just build                # 설치 파일 없이 릴리스 실행 파일만 — target/release/ctxcairn-app
just run /path/to/repo    # 빌드한 뒤 저장소를 열고 명령별 시간을 출력
just bundle               # 이 OS용 설치 파일, target/release/bundle/에 생긴다
just app                  # macOS: CtxCairn.app만
just install              # macOS: CtxCairn.app을 만들어 ~/Applications로 옮긴다
```

`just bundle`은 실행 중인 OS용 설치 파일을 만든다. macOS는 `.dmg`와 `.app`, Windows는 `.msi`와 `-setup.exe`,
Linux는 `.deb`, `.rpm`, `.AppImage`다. 다른 OS용은 만들 수 없으니 아래 릴리스 워크플로를 쓴다. 코드 서명은 하지 않는다.

### 6. GitHub Actions 릴리스 빌드

버전 태그(`v*`)를 올리면 GitHub Actions에서 macOS, Windows, Linux를 빌드해 설치 파일을 초안 릴리스에 올린다
(`.github/workflows/release.yml`). Actions 탭에서 수동으로 실행해 전체 OS 또는 원하는 OS 하나만 골라 빌드할 수도 있다.

### 디스크 공간

빌드 결과물은 금방 커진다. `target/`에는 디버그·릴리스·테스트 빌드가 따로 쌓여 수 GB를 넘길 수 있고
`node_modules/`도 수백 MB를 차지한다.

- `just size`로 `target/`, `node_modules/`, `dist/` 크기를 본다.
- `just clean`은 `target/`과 `dist/`를 지운다(다음 빌드는 처음부터 한다). `just clean-all`은 `node_modules/`까지 지운다.
- 빌드 결과물을 다른 디스크에 두려면 `CARGO_TARGET_DIR`을 그쪽 폴더로 정한다. `tmpfs`로 된 `/tmp`처럼 작거나
  메모리에 올라가는 폴더는 피한다. 디스크가 차면 분명한 메시지 대신 이상한 링크 오류나 테스트 실패로 나타난다.
- `just run`, `just bench`, `just bundle`은 디버그 빌드 옆에 릴리스 빌드를 하나 더 만들어 크기가 대략 두 배가 된다.

## 구조

```
crates/
  ctxcairn-graph/      이력 탐색 · 위상 정렬 · 레인 배정
  ctxcairn-read/       커밋 상세 · diff · 파일 읽기 · 구문 강조
  ctxcairn-write/      git CLI 실행기 · 상태 읽기 · 작업 로그
  ctxcairn-session/    저장소 세션 · 명령 처리 · UI 타입
  ctxcairn-devserver/  개발용 브리지 (브라우저에서 UI를 만들 때)
src-tauri/             앱 셸
src/                   UI (Solid + TypeScript)
fixtures/              테스트용 고정 저장소
```

## 라이선스

[GPL-3.0-or-later](LICENSE) © Jongho Lim
