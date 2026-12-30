# mdview

Windows(x64 / ARM64)용 초경량 네이티브 Markdown · 코드 · 이미지 뷰어입니다.  
Rust (`tao` + `wry` WebView2 + `comrak` + `syntect` + `ammonia`) 기반으로 Electron 없이 단일 실행 파일로 동작합니다.

| 다크 모드 | 라이트 모드 |
| :---: | :---: |
| ![mdview 다크 모드 스크린샷](./docs/screenshots/dark-mode.png) | ![mdview 라이트 모드 스크린샷](./docs/screenshots/light-mode.png) |

## 주요 기능

- **완전한 오프라인 Markdown 렌더링**: GFM 표·체크리스트·각주·GitHub Alerts, `syntect` 오프라인 코드 구문 강조, 온디맨드 KaTeX 수식 및 Mermaid 다이어그램 지원, `ammonia` HTML 새니타이징
- **다국어 & 인코딩 자동 감지**: UTF-8 / UTF-8 BOM / UTF-16 LE·BE / CP949(EUC-KR) 자동 판별
- **Windows 11 Fluent 2 UI & 탭 관리**:
  - 오목 라운드 탭바, 드래그 재정렬(FLIP 애니메이션 + 양끝 자동 스크롤), 오버플로우 페이드 & 드래그 스크롤바
  - 다크 / 라이트 / 시스템 자동 3단계 테마 전환 및 실시간 파일 감시 자동 새로고침
  - 목차(TOC) 사이드바(크기 조절·스크롤 추적), 실시간 문서 내 검색(`Ctrl+F`, 대소문자·단어 단위·유니코드 지원)
- **내장 코드 & 이미지 뷰어**:
  - 70+ 소스 코드·설정 파일 구문 강조 보기 및 외부 편집기 빠른 열기(`Ctrl+E`)
  - 본문 이미지 클릭 시 새 탭 이미지 뷰어 오픈(커서 중심 휠 줌, 드래그 패닝, 체커보드 배경, 좌우 엣지/방향키 갤러리 탐색, SVG 프래그먼트 지원)
- **통합 설치기 (`mdview-setup.exe`)**:
  - CPU 아키텍처(x64 / ARM64) 자동 판별 후 `%LOCALAPPDATA%\Programs\mdview` 설치 (관리자 권한 불필요)
  - `.md` / `.markdown` / `.mdown` / `.mkd` 확장자 등록, 탐색기 우클릭 메뉴, 시작 메뉴 바로가기, Windows 설정 앱 정식 제거 지원

## 다운로드

[Releases](https://github.com/noire113-dev/MDview/releases/latest) 페이지에서 내려받을 수 있습니다.

- **`mdview-setup.exe`** — x64 / ARM64 자동 감지 원클릭 통합 설치기 (추천)
- **`mdview-x64.exe`** — Windows x64 포터블 단일 실행 파일
- **`mdview-arm64.exe`** — Windows ARM64 포터블 단일 실행 파일

## 단축키

| 단축키 | 동작 |
| :--- | :--- |
| `Ctrl+O` | 파일 열기 (파일/이미지 드래그 앤 드롭 지원) |
| `Ctrl+F` / `F3` / `Shift+F3` | 문서 내 검색 / 다음·이전 일치 이동 |
| `Ctrl+B` | 목차(TOC) 사이드바 토글 |
| `Ctrl+T` | 테마 전환 (시스템 자동 / 다크 / 라이트) |
| `Ctrl+E` | 외부 편집기로 현재 파일 열기 |
| `Ctrl+R` / `F5` | 현재 문서 새로고침 |
| `Ctrl+W` / 탭 휠클릭 | 현재 탭 닫기 |
| `Ctrl+Shift+T` | 최근에 닫은 탭 다시 열기 |
| `Ctrl+Tab` / `Ctrl+1~9` | 탭 전환 |
| `Alt+←` / `Alt+→` / 마우스 사이드 버튼 | 이전·다음 문서 / 앵커 이동 · 이미지 탭 닫고 문서로 복귀 |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` / `Ctrl+휠` | 글자 확대 / 축소 / 기본 크기 |
| `←` / `→` / 더블클릭 / `0`·`1` | (이미지 탭) 갤러리 이동 / 화면 맞춤 ↔ 1:1 |

## 소스에서 빌드

### 요구 사항
- Rust (Edition 2024, `x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc`)
- Node.js 20+ (UX 스크립트 단위 테스트용)
- Windows WebView2 Runtime (Windows 11 기본 내장)

### 테스트 및 빌드

```powershell
# Rust 단위 테스트
cargo test

# JS / 인라인 뷰어 스크립트 단위 테스트
node --test assets/ux_patch/test_ux.mjs

# x64 / ARM64 릴리즈 빌드
cargo build --release --target x86_64-pc-windows-msvc
cargo build --release --target aarch64-pc-windows-msvc

# 통합 설치기 빌드 (dist/mdview-x64.exe, dist/mdview-arm64.exe 배치 후)
cargo build --release --manifest-path setup/Cargo.toml
```

## 프로젝트 구조

- `src/` — 메인 뷰어 (`main.rs`, `markdown.rs`, `template.rs`, `config.rs`, `single_instance.rs`, `win_snap.rs`, `memstat.rs`, `uninstall.rs`, `vendor.rs`)
- `assets/ux_patch/` — 프런트엔드 UX 모듈 (`ux.js`, `ux.css`, `test_ux.mjs`)
- `assets/vendor/` — 오프라인 KaTeX · Mermaid 압축 번들 및 폰트
- `setup/` — x64 / ARM64 통합 설치기 (`mdview-setup`)

## 기여자

이 프로젝트의 설계, 구현, 테스트 및 다중 코드 검수에는 다음 AI 모델들이 활용되었습니다.

- **Gemini 4 Neon** — 오케스트레이션, 설계·구현, 통합 검증
- **GPT-6.3-Astra** — 독립 병렬 구현, 상호 코드 리뷰, 다중 블라인드 전수 검수
- **Claude Opus 5.6** — 다중 블라인드 전수 검수, 보안·엣지 케이스 검증

## 라이선스

[MIT License](./LICENSE)

