<p align="center">
  <img src="src/assets/brand/ctxcairn-lockup.png" width="420" alt="CtxCairn">
</p>

<p align="center"><a href="README.md">English</a> | 한국어</p>

CtxCairn은 폴더를 열어 파일을 보거나 수정하고 Git으로 버전을 관리하는 데스크톱 앱입니다. Git 저장소가 아닌 폴더에서도
사용할 수 있습니다. Windows, macOS, Linux 모두 지원합니다. 이름은 '컨텍스트 케언'이라고 읽습니다. 케언(cairn)은 길을
표시하려고 쌓아 둔 돌무더기를 뜻합니다.

설치 파일 하나로 앱 두 개가 설치됩니다.

| 앱 | 하는 일 |
|---|---|
| **CtxCairn** | Git 저장소나 일반 폴더를 엽니다. Git 모드에서는 커밋 이력과 작업 중인 변경을 다루고, 편집 모드에서는 파일을 보고 수정합니다. |
| **CtxCairn Preview** | 파일 관리자의 "다음으로 열기"에서 고른 파일 하나를 보여 주는 보기 전용 앱입니다. |

배포 파일에는 코드 서명이 없습니다. 자동 업데이트 기능도 없어서, 새 버전이 나오면 알림만 표시합니다.

## 차례

- [스크린샷](#스크린샷)
- [열 수 있는 대상](#열-수-있는-대상)
- [Git 모드](#git-모드)
- [편집 모드](#편집-모드)
- [파일 형식](#파일-형식)
- [CtxCairn Preview](#ctxcairn-preview)
- [공통 기능](#공통-기능)
- [지원하지 않는 기능](#지원하지-않는-기능)
- [설치](#설치)
- [필요한 것](#필요한-것)
- [빌드](#빌드)
- [구조](#구조)
- [라이선스](#라이선스)

## 스크린샷

GitHub 테마에 맞춰 라이트 화면이나 다크 화면이 표시됩니다.

**Git 모드**: 커밋 그래프, 커밋 상세, 변경 내용

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/git-mode-dark.png">
  <img src="docs/screenshots/git-mode-light.png" alt="Git 모드">
</picture>

**편집 모드**: 파일 트리, Markdown 원문과 렌더링 화면 나란히 보기

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/edit-mode-dark.png">
  <img src="docs/screenshots/edit-mode-light.png" alt="편집 모드">
</picture>

**CtxCairn Preview**: 창 하나에 파일 하나

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/preview-dark.png">
  <img src="docs/screenshots/preview-light.png" alt="CtxCairn Preview">
</picture>

## 열 수 있는 대상

| 대상 | 여는 방식 |
|---|---|
| Git 저장소, 워크트리 | Git 모드와 편집 모드를 모두 사용할 수 있습니다. |
| Git 저장소가 아닌 폴더 | 편집 모드만 사용할 수 있습니다. 폴더에 `.gitignore`가 있으면 그 규칙을 따릅니다. **Git 저장소로 만들기**를 실행하면 `.gitignore` 내용을 제안하고, 키 파일이나 `.env`, 아주 큰 파일이 있는지 미리 알려 줍니다. 첫 커밋은 건너뛰어도 됩니다. |
| 저장소 안의 하위 폴더 | 저장소 전체가 열립니다. 그 폴더만 따로 열 수도 있습니다. |
| 원격 저장소 주소 | Clone하지 않고 Git 모드에서 보기 전용으로 엽니다. 커밋 이력을 먼저 받아 오고, 파일 내용은 파일을 열 때 받아 옵니다. 수정하려면 Clone해야 합니다. |
| 파일 하나 | CtxCairn은 그 파일이 있는 폴더나 저장소를 열고 편집 모드에서 파일을 보여 줍니다. CtxCairn Preview는 그 파일만 엽니다. |

- 열기 창(`Ctrl/⌘ O`)에는 최근에 연 항목이 표시됩니다. 글자를 입력하면 이름이 일치하는 항목만 남습니다.
- 관리 창(`Ctrl/⌘ Shift O`)에서는 등록한 저장소와 폴더, 하위 저장소를 찾아 주는 상위 폴더, 현재 저장소의 Git 원격, 최근에
  연 원격 저장소를 관리합니다. 원격 저장소를 Clone하는 기능도 여기에 있습니다.
- 저장소를 여섯 개까지 메모리에 유지하므로, 이전에 열었던 저장소로 돌아갈 때 다시 읽지 않습니다.

## Git 모드

**이력**

- 모든 브랜치와 태그를 그래프 하나에 표시합니다. 현재 브랜치는 맨 왼쪽 줄에 놓입니다. 브랜치, 원격 브랜치, 태그를 하나씩
  골라 그래프에서 숨길 수 있습니다.
- 이력이 길면 최신 커밋부터 먼저 그리고 나머지는 앱을 사용하는 동안 이어서 읽습니다. 큰 저장소의 커밋 정보는 앱의 캐시
  폴더에 저장하며, 저장소 안에는 아무 파일도 만들지 않습니다.
- 제목, 작성자, 커밋 ID, 날짜 범위로 커밋을 검색하거나 그래프에 표시할 커밋을 걸러 냅니다. 검색 연산자로 `author:`,
  `title:`, `id:`, `is:merge`, `after:`, `before:`, `OR`, `-낱말`, `"구절"`을 지원합니다.
- 커밋 상세 정보와 변경된 파일(목록 또는 트리), diff(인라인 또는 나란히 보기, 구문 강조 적용)를 보여 줍니다. 이미지가 바뀐
  경우에는 이전 이미지와 이후 이미지를 나란히 보여 줍니다.
- 특정 커밋 시점의 파일 내용과 파일별 이력을 볼 수 있습니다.
- 단축키로 다음·이전 병합 커밋이나 브랜치가 갈라진 지점으로 이동합니다.

**작업 중인 변경**

- 파일, 블록(hunk), 줄 단위로 변경을 스테이징하거나 스테이징을 취소하고, 변경 내용을 버립니다. 여러 파일을 한꺼번에
  선택해 처리할 수도 있습니다.
- 커밋을 만들고, 마지막 커밋을 고칩니다(Amend).
- diff에 표시된 내용을 패치로 복사하거나 파일로 저장합니다. 커밋(`format-patch` 형식), 파일 하나, 작업 중인 변경이
  대상입니다.
- 패치를 적용합니다. 패치는 파일로 선택하거나, 붙여 넣거나, 창에 끌어다 놓습니다. 작업 폴더에만 적용할지, 스테이징까지
  할지, 커밋으로 만들지(`git am`) 선택합니다.

**브랜치와 원격**

- 브랜치를 만들고, 전환하고, 이름을 바꾸고, 삭제합니다. 그래프에서 커밋을 더블 클릭하면 해당 브랜치로 전환합니다.
- Fetch, Pull, Push를 실행합니다. 진행 상황이 표시되며 도중에 취소할 수 있습니다. 브랜치나 태그를 원하는 원격으로
  Push하고, 원격의 브랜치나 태그를 삭제합니다.
- 원격을 추가하고, 이름이나 주소를 바꾸고, 삭제합니다. 브랜치의 업스트림도 지정합니다.
- Merge와 Rebase를 실행합니다. 충돌이 발생하면 앱 안에서 해결합니다. 충돌한 부분마다 한쪽, 양쪽, 공통 조상 중 하나를
  선택하거나 결과를 직접 수정합니다.
- 비밀번호와 암호문(passphrase)은 앱 창에서 입력합니다. 입력한 값은 앱을 종료할 때까지 메모리에 기억해 둘 수 있으며,
  디스크에는 저장하지 않습니다.

**워크트리**

- 워크트리를 만들고, 열고, 잠그고, 잠금을 풀고, 정리(prune)하고, 복구(repair)하고, 제거합니다. 각 워크트리가 체크아웃한
  브랜치는 그래프와 브랜치 목록에 표시됩니다.
- 새 워크트리는 기본적으로 저장소의 `.worktrees` 폴더에 만들며, 이 폴더는 `.git/info/exclude`에 추가합니다. 설정에서
  저장소 옆 폴더나 직접 지정한 폴더로 위치를 바꿀 수 있습니다.

**저장소 안의 저장소**

- 서브모듈과 하위 폴더의 별도 저장소는 변경 목록에 한 줄로 표시되며, 다른 변경과 함께 스테이징되지 않습니다. 서브모듈의
  변경은 서브모듈이 가리키는 커밋이 어떻게 바뀌었는지로 보여 줍니다.
- 관리 창이나 단축키로 안쪽 저장소로 들어갔다가 돌아올 수 있습니다. 아직 체크아웃하지 않은 서브모듈은 앱에서
  체크아웃합니다.

**실행 취소**

- 앱에서 실행한 작업(스테이징, 커밋, 브랜치 변경, 병합)은 실행 취소하거나 다시 실행할 수 있습니다. 실행한 작업은 작업
  기록에서 확인합니다.
- 버린 변경 내용은 복구할 수 없습니다. 앱은 변경 내용을 버리기 전에 이 사실을 알려 줍니다.

## 편집 모드

- 작업 폴더를 파일 트리로 보여 줍니다. 디스크에서 바뀐 내용이 바로 반영되고, 파일마다 Git 상태가 표시됩니다. Git이
  무시하는 파일은 숨길 수 있습니다.
- 파일은 탭으로 열립니다. 파일을 한 번 클릭하면 미리 보기 탭으로 열리고, 다른 파일을 클릭하면 같은 탭에서 그 파일로
  바뀝니다. 더블 클릭하거나 내용을 편집하면 탭이 고정됩니다.
- 편집기(CodeMirror 6)는 구문 강조, 코드 접기, 찾기와 바꾸기, 커밋하지 않은 줄 표시를 지원합니다.
- 파일 이름으로 파일을 빠르게 열고(`Ctrl/⌘ P`), 여러 파일에서 문자열을 찾아 바꿉니다(`Ctrl/⌘ Shift F`). 대소문자 구분을
  켜지 않으면 대소문자, 악센트 부호, 전각·반각 문자를 구분하지 않고 찾습니다.
- 저장하지 않은 편집 내용은 따로 보관되어, 다음에 앱을 실행하면 이어서 편집할 수 있습니다. 디스크의 파일은 저장할 때만
  바뀝니다. 파일을 연 뒤에 디스크의 내용이 바뀌었다면 확인 없이 덮어쓰지 않습니다. 자동 저장은 설정에서 켭니다.
- EUC-KR, Shift_JIS, EUC-JP, GBK, Big5, windows-1251, KOI8-R, windows-1252 같은 예전 인코딩을 판별하고, 저장할 때도 같은
  인코딩을 유지합니다. 줄바꿈 방식(LF, CRLF, CR)도 판별하며 다른 방식으로 바꿀 수 있습니다.
- 파일이 마지막 커밋 이후 어떻게 바뀌었는지와 파일의 이력을 볼 수 있습니다.
- 파일과 폴더를 만들고, 이름을 바꾸고, 삭제합니다. 삭제한 항목은 시스템 휴지통으로 이동합니다.
- 파일을 시스템 기본 프로그램으로 열거나 파일 관리자에서 위치를 확인할 수 있습니다.

## 파일 형식

편집 모드의 보기 화면과 CtxCairn Preview는 파일을 다음과 같이 보여 줍니다. 편집 모드에서는 텍스트 파일의 원문을 수정할
수도 있습니다.

| 종류 | 확장자 | 보기 방식 |
|---|---|---|
| Markdown | `md`, `markdown`, `mdx` | 렌더링한 화면으로 보여 줍니다. 표, 체크 목록, 머리말(front matter), 복사 버튼이 있는 코드 블록, Mermaid 다이어그램, 위키 링크를 지원합니다. 편집 모드에서는 개요, 이 문서를 참조하는 문서 목록, 스크롤이 연동되는 나란히 보기도 제공합니다. |
| HTML | `html`, `htm`, `xhtml` | 읽기용 화면으로 보여 줍니다. 스크립트와 스타일은 제외하며, 인터넷에 있는 이미지는 불러오지 않습니다. |
| JSON | `json`, `jsonc`, `json5`, `jsonl`, `ndjson`, `geojson` 등 | 들여쓰기를 정리해서 보여 주며, 항목을 접을 수 있습니다. |
| XML | `xml`, `plist`, `xsd`, `csproj`, `rss` 등 | 들여쓰기를 정리해서 보여 주며, 항목을 접을 수 있습니다. |
| YAML | `yaml`, `yml` | 원문을 그대로 보여 주며, 구문 강조와 접기만 적용합니다. |
| 이미지 | `png`, `jpg`, `gif`, `webp`, `bmp`, `ico`, `avif`, `heic`, `heif`, `svg`, `icns` | 확대하거나 축소해서 볼 수 있습니다. HEIC와 HEIF는 앱이 직접 디코딩합니다. |
| PDF | `pdf` | 쪽 단위로 보여 줍니다. 확대·축소, 텍스트 선택과 찾기, 쪽 썸네일, 목차를 지원합니다. |
| 문서 | `docx`, `hwp`, `hwpx` | 쪽 단위로 보여 주며 수정할 수 없습니다. 확대·축소와 찾기를 지원합니다. 문서에 지정된 글꼴이 시스템에 없으면 앱에 내장된 글꼴(마루부리, Pretendard, Literata, Inter)로 대체합니다. |
| 폰트 | `ttf`, `otf`, `ttc`, `woff`, `woff2` | 견본 글을 원하는 크기로 보여 주고, 이름, 버전, 라이선스, 가변 축, 지원하는 문자 범위를 표시합니다. |
| 그 밖의 텍스트 | | 구문 강조를 적용해 보여 줍니다. 찾기, 줄 이동, 인코딩 선택을 지원합니다. |
| 그 밖의 바이너리 | | 판별한 형식, 헤더의 일부 항목, 파일 앞부분의 16진수 값을 보여 줍니다. |

파일 크기 제한은 다음과 같습니다. Markdown·HTML 렌더링은 8MB, 편집과 정리된 보기는 5MB, 이미지는 16MB, PDF와 문서는
32MB, 폰트는 64MB까지입니다. 텍스트 파일은 이보다 커도 열리며, 이때는 화면에 보이는 부분만 읽습니다.

## CtxCairn Preview

- 파일을 여는 방법은 세 가지입니다. 파일 관리자의 "다음으로 열기"에서 선택하거나, 창에 파일을 끌어다 놓거나, 앱의 파일
  열기 창에서 고릅니다. 파일마다 창이 하나씩 열리며, 이미 열려 있는 파일을 다시 열면 그 창이 앞으로 나옵니다.
- 보기 전용 앱입니다. 편집기가 없으며 파일을 변경하지 않습니다.
- 위 표에 있는 형식을 모두 보여 줍니다. 다만 Markdown과 HTML은 렌더링한 화면만 제공하고 원문은 보여 주지 않습니다.
- Markdown·HTML 문서에 들어 있는 이미지는 문서와 같은 폴더나 그 하위 폴더에 있는 것만 표시합니다.
- 열어 둔 파일이 디스크에서 바뀌면 창이 포커스를 받을 때 다시 읽습니다. `F5`를 눌러 다시 읽을 수도 있습니다.
- **CtxCairn에서 열기**를 누르면 CtxCairn이 그 파일을 편집 모드로 엽니다.
- 테마, 언어, 글꼴은 CtxCairn의 설정을 따릅니다.
- 설치해도 기존에 지정된 기본 앱은 바뀌지 않습니다. "다음으로 열기" 목록에만 추가됩니다.
- macOS는 `.ts` 파일을 동영상으로 인식하므로, `.ts` 파일의 "다음으로 열기" 목록에는 CtxCairn Preview가 나타나지 않습니다.
  macOS 26 이전 버전에서는 `.toml`, `.sql`, `.ini`, `.cfg` 파일도 마찬가지입니다. 이런 파일은 앱의 파일 열기 창에서 엽니다.

## 공통 기능

- 위쪽 막대의 버튼으로 Pull을 실행합니다. 자동 Pull은 폴더마다 따로 켭니다. 켜 두면 기본 5분 간격으로 원격을 확인하고,
  fast-forward가 가능할 때만 변경을 받아 옵니다. Merge나 Rebase는 실행하지 않습니다. 로컬 커밋이나 저장하지 않은 편집
  때문에 받아 올 수 없으면 이유를 알리고 중단합니다.
- 커맨드 팔레트(`Ctrl/⌘ K`)와 키보드 단축키 목록을 제공합니다. `Ctrl`/`⌘` 키를 누르고 있으면 화면에 단축키 힌트가
  표시됩니다. 단축키는 사용 중인 키보드 배열에 맞게 동작합니다.
- 화면 언어는 한국어와 영어를 지원합니다. 테마는 라이트, 다크, 시스템 설정 중에서 선택합니다. 화면은 70%에서 200%까지
  확대하거나 축소할 수 있고, 화면 글꼴과 문서 글꼴, 코드 글꼴을 각각 지정할 수 있습니다.
- 새 버전이 나오면 알림을 표시합니다. 앱을 시작할 때와 하루에 한 번 GitHub에서 새 버전을 확인합니다. 설치 파일을
  내려받지는 않으며, 이 기능은 설정에서 끌 수 있습니다.

## 지원하지 않는 기능

- Stash, Cherry-pick, Revert, Reset, 태그 만들기와 삭제
- Clone하지 않고 연 원격 저장소의 편집
- 자동 업데이트, 코드 서명
- Git LFS 파일의 내용(포인터 파일이 그대로 표시됩니다)

앱 셸은 Tauri 2, 코어는 Rust, 화면은 Solid로 만들었습니다. 이력, 커밋 상세, diff, 파일 내용은 gitoxide로 직접 읽습니다.
저장소를 변경하는 작업과 상태 조회는 모두 `git` 프로그램을 실행해 처리합니다. 따라서 훅, Git 설정, credential helper가
터미널에서 Git을 사용할 때와 똑같이 동작합니다.

## 설치

[Releases](../../releases)에서 사용하는 OS에 맞는 파일을 내려받습니다.

| OS | 파일 | 참고 |
|---|---|---|
| macOS (Apple Silicon, Intel) | `.dmg` | 두 앱을 모두 `Applications` 폴더로 끌어다 놓습니다. |
| Windows | `-setup.exe` 또는 `.msi` | 두 앱이 함께 설치됩니다. |
| Linux | `.deb` 또는 `.rpm` | 두 앱이 함께 설치됩니다. |
| Linux | `.AppImage` | CtxCairn만 들어 있습니다. |

배포 파일에 코드 서명이 없어서 처음 실행할 때 경고가 표시됩니다.

- macOS: Finder에서 앱을 마우스 오른쪽 버튼으로 클릭하고 **열기**를 선택합니다. 두 앱에서 각각 한 번씩 해야 합니다.
  그래도 열리지 않으면 **시스템 설정 → 개인정보 보호 및 보안**에서 **그래도 열기**를 누릅니다.
- Windows: SmartScreen 창에서 **추가 정보**를 누른 다음 **실행**을 누릅니다.

## 필요한 것

**앱을 사용할 때**

- [Git](https://git-scm.com/): Git 기능을 사용할 때 필요합니다. 모든 쓰기와 상태 조회는 git CLI로 실행하며, 일반 폴더를 열고
  편집하는 기능은 Git 없이도 동작합니다. 설정에 적은 경로를 먼저 사용하고, 없으면 `PATH`와 기본 설치 위치에서 찾습니다. 어디에도
  없으면 OS에 맞는 설치 방법을 보여 줍니다.
- Windows: WebView2(Windows 10·11에 들어 있습니다) / Linux: WebKitGTK

**앱을 빌드할 때**

- Rust 1.85 이상(edition 2024)
- Node.js와 [pnpm](https://pnpm.io/)
- Tauri CLI(`cargo install tauri-cli --locked`)와 OS별 [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)
- [`just`](https://github.com/casey/just)
- Git과 bash: 테스트가 이것으로 고정 저장소를 만듭니다

## 빌드

### 1. 도구 설치 (컴퓨터마다 한 번)

| 도구 | 설치 방법 |
|---|---|
| Rust (stable, 1.85 이상) | [rustup](https://rustup.rs/) (이후 주기적으로 `rustup update stable`) |
| Node.js 22 | [nodejs.org](https://nodejs.org/) 또는 패키지 관리자 |
| pnpm | `corepack enable`(Node.js에 들어 있습니다) 또는 [pnpm.io](https://pnpm.io/installation) 참고 |
| Tauri CLI | `cargo install tauri-cli --locked` |
| just | `cargo install just`, `brew install just`, `winget install Casey.Just` 중 하나 |
| Git과 bash | 테스트가 이것으로 고정 저장소를 만듭니다 (Windows는 Git for Windows에 bash가 들어 있습니다) |

Tauri가 사용하는 OS 라이브러리입니다 (전체 목록: [Tauri 사전 준비](https://v2.tauri.app/start/prerequisites/)):

- **macOS**: Xcode Command Line Tools (`xcode-select --install`)
- **Windows**: Microsoft C++ Build Tools("C++를 사용한 데스크톱 개발")와 WebView2(Windows 10·11에 이미 들어 있습니다)
- **Linux (Debian/Ubuntu)**:
  ```bash
  sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf build-essential
  ```

### 2. 코드와 UI 패키지 받기

```bash
git clone <저장소 URL> ctxcairn
cd ctxcairn
just setup                # pnpm install — package.json이 바뀌면 다시 실행합니다
```

### 3. 개발

```bash
just dev /path/to/repo    # 개발 모드 앱. UI를 고치면 바로 반영되고, Rust를 고치면 다시 빌드해 재시작합니다
just bridge               # 브라우저에서 UI만 작업할 때: 코어를 HTTP로 127.0.0.1:1430에 열고 …
just ui                   # … UI는 http://localhost:1420 (두 터미널에서 함께 실행합니다)
```

### 4. 확인

```bash
just test                 # Rust 테스트 전체. src/bindings의 TypeScript 타입도 다시 만듭니다
just check                # TypeScript 타입 검사와 clippy
just types                # UI로 보내는 Rust 타입을 바꾼 뒤 src/bindings만 다시 만들기
just bench /path/to/repo  # 저장소 열기 단계별 시간 재기 (릴리스 빌드)
```

`src/bindings`에 다시 만들어진 파일은 그 원인이 된 Rust 변경과 같은 커밋에 넣습니다.

### 5. 앱 빌드

```bash
just build                # 설치 파일 없이 릴리스 실행 파일만 — target/release/ctxcairn-app
just run /path/to/repo    # 빌드한 뒤 저장소를 열고 명령별 시간을 출력
just bundle               # 이 OS용 설치 파일. target/release/bundle/에 생깁니다
just app                  # macOS: CtxCairn.app만
just install              # macOS: CtxCairn.app을 만들어 ~/Applications로 옮깁니다
```

`just bundle`은 실행 중인 OS용 설치 파일을 만듭니다. macOS는 `.dmg`와 `.app`, Windows는 `.msi`와 `-setup.exe`,
Linux는 `.deb`, `.rpm`, `.AppImage`입니다. 다른 OS용은 만들 수 없으므로 아래 릴리스 워크플로를 사용합니다. 코드 서명은
하지 않습니다.

### 6. GitHub Actions 릴리스 빌드

버전 태그(`v*`)를 올리면 GitHub Actions에서 macOS, Windows, Linux를 빌드해 설치 파일을 초안 릴리스에 올립니다
(`.github/workflows/release.yml`). Actions 탭에서 수동으로 실행해 전체 OS 또는 원하는 OS 하나만 골라 빌드할 수도 있습니다.

### 디스크 공간

빌드 결과물은 금방 커집니다. `target/`에는 디버그·릴리스·테스트 빌드가 따로 쌓여 수 GB를 넘길 수 있고
`node_modules/`도 수백 MB를 차지합니다.

- `just size`로 `target/`, `node_modules/`, `dist/` 크기를 확인합니다.
- `just clean`은 `target/`과 `dist/`를 지웁니다(다음 빌드는 처음부터 합니다). `just clean-all`은 `node_modules/`까지 지웁니다.
- 빌드 결과물을 다른 디스크에 두려면 `CARGO_TARGET_DIR`을 그쪽 폴더로 지정합니다. `tmpfs`로 된 `/tmp`처럼 작거나
  메모리에 올라가는 폴더는 피합니다. 디스크가 차면 분명한 메시지 대신 이상한 링크 오류나 테스트 실패로 나타납니다.
- `just run`, `just bench`, `just bundle`은 디버그 빌드 옆에 릴리스 빌드를 하나 더 만들어 크기가 대략 두 배가 됩니다.

## 구조

```
crates/
  ctxcairn-graph/      이력 읽기 · 위상 정렬 · 레인 배치
  ctxcairn-read/       커밋 상세 · diff · 파일 읽기 · 구문 강조 · Markdown·HTML 렌더링
  ctxcairn-write/      git CLI 실행 · 상태 읽기 · 작업 기록 · 비밀번호 창
  ctxcairn-session/    저장소 세션 · 명령 분배 · UI 타입
  ctxcairn-devserver/  개발용 브리지 (브라우저에서 UI 개발)
src-tauri/             CtxCairn 앱 셸
src-preview/           CtxCairn Preview 앱 셸
src/                   UI (Solid + TypeScript), 두 앱이 함께 사용
packaging/             두 앱을 담는 설치 파일
fixtures/              고정된 테스트 저장소
```

## 라이선스

[GPL-3.0-or-later](LICENSE) © Jongho Lim
