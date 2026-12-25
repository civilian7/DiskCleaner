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
