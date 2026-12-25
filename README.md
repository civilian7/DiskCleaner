# DiskCleaner

**한국어** | [English](README.en.md)

디스크를 채우는 빌드 산출물, 캐시, 임시 파일, 중복 파일을 찾아 정리하는 프로그램입니다. Windows와 macOS에서 동작하고 설치 없이 실행 파일 하나로 씁니다.

자세한 사용법은 [사용설명서](docs/manual.md)에 있습니다.

## 내려받기

[최신 릴리스](https://github.com/civilian7/DiskCleaner/releases/latest)에서 받아 실행합니다. 새 버전이 나오면 창 위쪽의 제품 이름이 깜빡이고 눌러서 바로 업데이트할 수 있습니다.

| 운영체제 | 파일 |
|---|---|
| Windows | `DiskCleaner.exe` |
| macOS (Apple Silicon) | `DiskCleaner-macos-arm64` |

코드 서명이 없어서 처음 실행할 때 Windows가 경고를 띄울 수 있습니다.

macOS에서는 받은 파일에 실행 권한을 주고 격리 표시를 지운 뒤 실행합니다. Intel 맥용 파일은 없어서 아래 방법으로 직접 빌드해야 합니다.

```
chmod +x DiskCleaner-macos-arm64
xattr -d com.apple.quarantine DiskCleaner-macos-arm64
./DiskCleaner-macos-arm64
```

## 기능

- **폴더 용량**: 드라이브와 폴더별 사용량을 원 그래프와 히트맵으로 보여 줍니다. 목록은 이름, 날짜, 크기로 정렬합니다.
- **파일 정리**: 개발 도구와 AI 에이전트가 남기는 빌드 산출물과 캐시(Rust `target`, `node_modules`, Gradle, Xcode, Android, Delphi 등), 임시 파일, 덤프, 큰 파일을 찾습니다.
- **중복 파일**: 내용이 같은 파일과 `파일명-최종`, `파일명 (2)`처럼 이름이 비슷한 파일을 찾습니다. 지우는 대신 하드 링크로 합쳐 공간만 되찾을 수도 있습니다.
- **Git 압축**: 드라이브에 있는 Git 저장소를 찾아 `git gc`로 한꺼번에 압축합니다.
- **휴지통 비우기**와 Windows 디스크 정리 실행.
- **내 규칙**: 정리 대상과 제외 폴더를 직접 추가합니다. "Git 저장소 안에서만" 같은 조건을 걸 수 있습니다.
- 한국어와 영어, 밝은 테마와 어두운 테마.

## 지우기 전에 확인하는 것

잘못 지우는 것이 못 지우는 것보다 위험하다는 원칙으로 만들었습니다.

- 검사는 찾기만 하고 아무것도 지우지 않습니다.
- 확실히 지워도 되는 것만 「추천」이고 나머지는 「확인」으로 표시합니다. 지우면 되돌릴 수 없는 것에는 ⚠가 붙습니다.
- 기본 방식은 휴지통으로 보내기입니다. 영구 삭제는 버튼을 누른 뒤 10초 안에 한 번 더 눌러야 실행됩니다.
- 검사한 뒤에 바뀐 폴더, 안의 프로그램이 실행 중인 폴더, 정션과 심볼릭 링크 너머는 지우지 않습니다.
- `Windows`, `Program Files` 같은 시스템 폴더와 `.git` 안은 검사하지 않습니다.
- 네트워크 드라이브는 정리 대상에서 뺍니다.

## 빌드

Rust가 필요합니다.

```
cargo build --release
```

실행 파일은 `target/release/DiskCleaner.exe`(macOS는 `target/release/DiskCleaner`)에 생깁니다.

## 설정 파일

설정과 내 규칙은 Windows에서는 `%APPDATA%\DiskCleaner`, macOS에서는 `~/Library/Application Support/DiskCleaner`에 저장합니다.

## 업데이트 크레이트

GitHub 릴리스로 자체 업데이트를 하는 부분은 [`crates/ghupdate`](crates/ghupdate)로 분리해 두어 다른 프로그램에서도 쓸 수 있습니다.
