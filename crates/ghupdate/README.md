# ghupdate

GitHub 릴리스로 자체 업데이트를 하는 작은 크레이트입니다. 새 버전 확인, 내려받기, 해시 검증, 실행 파일 교체까지 맡고 egui용 알림 카드를 함께 제공합니다.

통신에는 운영체제에 들어 있는 `curl`을 써서 TLS 라이브러리를 따로 끌어오지 않습니다. 의존성은 `serde_json` 하나이고 카드를 쓸 때만 `egui`가 추가됩니다.

## 릴리스 규칙

- 태그는 `v1.2.3` 형식
- 자산은 실행 파일(`MyApp.exe`)과 해시 파일(`MyApp.exe.sha256`, 첫 낱말이 16진 SHA-256)

해시 파일이 없거나 값이 다르면 설치하지 않습니다. 자동 설치는 Windows와 macOS에서 하고 다른 운영체제에서는 릴리스 페이지를 열도록 앱이 처리합니다.

한 릴리스에 운영체제별 파일을 함께 올릴 때는 이름을 달리하고(`MyApp.exe`, `MyApp-macos-arm64`) 앱이 `Source::asset`을 운영체제에 맞게 고릅니다.

## 쓰는 법

```toml
ghupdate = { git = "https://github.com/civilian7/DiskCleaner", features = ["egui"] }
```

```rust
const SOURCE: ghupdate::Source = ghupdate::Source { repo: "owner/MyApp", asset: "MyApp.exe" };

ghupdate::sweep();                                  // 시작할 때: 지난 업데이트가 남긴 파일 치우기
let found = ghupdate::check(&SOURCE, "1.0.0");      // 뒤쪽 스레드에서 부른다

// 화면(egui): 무엇을 눌렀는지만 돌려준다
match ghupdate::card::show(ctx, &card) {
    Some(ghupdate::card::Choice::Update) => { ghupdate::install(&SOURCE, &release).ok(); /* 성공하면 창을 닫는다 */ }
    Some(ghupdate::card::Choice::Later) => { /* 카드 닫기 */ }
    Some(ghupdate::card::Choice::Skip) => { /* 이 버전 기억해 두고 다시 알리지 않기 */ }
    Some(ghupdate::card::Choice::Notes) => { /* release.page 열기 */ }
    None => {}
}
```

실제 연결 예는 이 저장소의 `src/update.rs`와 `src/app.rs`(`update_card`)에 있습니다.

## 버전을 건너뛰는 업데이트

1.0, 1.1, 1.2, 1.3이 차례로 나왔을 때 1.0을 쓰던 사용자는 1.3으로 한 번에 갑니다. 중간 버전은 거치지 않습니다.

- **확인**: GitHub의 최신 릴리스 하나만 봅니다. 현재 버전보다 높으면 그 버전을 제안합니다.
- **설치**: 최신 릴리스의 실행 파일 전체를 받아 통째로 교체합니다. 차이분을 순서대로 적용하지 않으므로 중간 릴리스가 필요 없습니다.
- **이전 릴리스**: 지워도 됩니다. 최신 릴리스 하나만 남겨 두어도 어떤 옛 버전이든 바로 최신으로 올라옵니다.
- **건너뛰기**: 사용자가 건너뛴 버전만 다시 알리지 않습니다. 1.2를 건너뛰었어도 1.3이 나오면 다시 알려야 하므로 앱은 건너뛴 버전 문자열 하나만 기억하고 그 값과 같을 때만 카드를 숨깁니다.

이 방식을 쓰는 앱이 지켜야 할 것이 두 가지 있습니다.

1. **설정 파일은 아주 오래된 것도 읽을 수 있어야 합니다.** 중간 버전이 해 주던 변환 단계가 없습니다. 모르는 항목은 무시하고 없는 항목은 기본값으로 채우세요. 형식을 바꿀 때는 새 버전이 옛 형식을 직접 읽어야 합니다.
2. **릴리스 규칙을 바꾸지 마세요.** 설치는 옛 버전의 코드가 합니다. 자산 이름(`<asset>`, `<asset>.sha256`), 해시 파일 형식, 태그 형식(`v1.2.3`)을 바꾸면 이미 배포된 버전은 새 릴리스를 설치하지 못합니다. 꼭 바꿔야 한다면 옛 이름의 자산도 함께 올려 두세요.

릴리스에는 실행 파일과 해시 파일 두 개가 필요합니다. 해시 파일이 없으면 `Release::has_sum`이 거짓이 되고 앱은 자동 설치 대신 릴리스 페이지를 열어야 합니다.
