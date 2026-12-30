# mdview 렌더링 검증 문서

한글 줄바꿈, **굵은 글씨**, *기울임*, ~~취소선~~, `인라인 코드`, <kbd>Ctrl</kbd>+<kbd>O</kbd> 렌더링 테스트 문서입니다.

> [!TIP]
> 파일이 수정되면 스크롤 위치를 유지한 채 자동으로 새로고침됩니다.

## 1. 로컬 상대경로 이미지

![로컬 SVG 배지](./sample-badge.svg)

## 2. 넓은 표 (가로 스크롤 깨짐 방지)

| 아키텍처 | 타깃 트리플 | 실행 방식 | 한글 렌더링 | 인코딩 지원 |
| --- | --- | --- | --- | --- |
| ARM64 | `aarch64-pc-windows-msvc` | Windows ARM64 네이티브 | 깨짐 없음 | UTF-8 / BOM / CP949 / UTF-16 |
| x64 | `x86_64-pc-windows-msvc` | Windows x64 네이티브 | 깨짐 없음 | UTF-8 / BOM / CP949 / UTF-16 |

## 3. 체크리스트 & 코드 하이라이팅

- [x] GFM 표 & 체크리스트
- [x] 오프라인 Rust `syntect` 구문 강조
- [x] 다크 / 라이트 / 시스템 자동 테마 연동

```rust
fn main() {
    let msg = "한글과 코드 모두 선명하게 렌더링됩니다.";
    println!("{msg}");
}
```

<details>
<summary>접기/펼치기 태그 테스트</summary>

안전한 HTML 태그(`<details>`, `<kbd>`, `<br>`)는 유지하고 `<script>` 같은 위험 태그는 차단합니다.

</details>
