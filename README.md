<img src="assets/icon.png" width="96" align="right" alt="">

# Voice Translate

A small always-on-top widget for Windows 10 and 11. Click a text field in any
app, press the microphone, speak – and the text appears in that field.

| Mode | You speak | It types |
| --- | --- | --- |
| Bangla → Bangla | Bangla | the same words |
| English → Bangla | English | the Bangla translation |
| Bangla → English | Bangla | the English translation |

There is no account, no API key and no subscription. The program is one `.exe`
written in Rust. It uses the Google Chrome you already have to open the normal
Google Translate page, and that page does the listening and translating.

**You need:** Windows 10 or 11 (64-bit), [Google Chrome](https://www.google.com/chrome/),
an internet connection and a microphone.

## Install

1. Download `voice-translate.exe` from the
   [latest release](https://github.com/phpcarry32/voice-translate/releases/latest).
2. Put it in a folder of your own, for example `Documents\VoiceTranslate`.
   Updates replace the file there, so avoid `C:\Program Files`.
3. Start it.

The program is not code-signed, so Windows SmartScreen may show "Windows
protected your PC". Choose **More info → Run anyway** if you trust the download.
You can compare it with the published checksum first:

```powershell
Get-FileHash .\voice-translate.exe -Algorithm SHA256
```

To uninstall, turn off *Start with Windows*, quit, and delete the `.exe` and the
folder `%LOCALAPPDATA%\VoiceTranslate`.

## Use

1. Click the text field you want to fill.
2. Press <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Space</kbd>, or click the microphone.
   The first time takes a few seconds, because Chrome has to start.
3. Speak when the button is **red**.
4. Press <kbd>Space</kbd>, or click the microphone again. The text is typed once
   the translation is complete.

No mouse is needed: start, speak, finish, move to the next field and start again.

| Shortcut | Does | Works |
| --- | --- | --- |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Space</kbd> | starts, and also finishes | always |
| <kbd>Space</kbd> | finishes and types the text | only while recording |
| <kbd>Esc</kbd> | cancels | only while recording |

The first two can be changed in the settings: click the shortcut, then press the
new keys. The start shortcut needs Ctrl, Alt or Win, or an F key such as
<kbd>F9</kbd>, because it is active in every app. The finish shortcut can be any key.

- With more than one microphone, choose one under **Settings → Microphone**. Until
  then the Windows default is used.
- If you switch to another window meanwhile, nothing is typed. The text stays in
  the widget with a **Copy text** button.
- Drag the widget to move it and drag its edges to resize it. The buttons at the top
  open the settings, keep it on top, switch to the compact view and hide it.
- The tray icon shows the state. Left click shows or hides the widget, right
  click opens the menu.
- If Google shows a consent, sign-in or "are you a robot" page, its window comes
  to the front. Answer it yourself; the widget never does that for you.
- Windows does not let a normal program type into apps that run as
  administrator. The text can be copied instead.

## Update

The widget asks GitHub once a day whether there is a newer release and tells you.
Nothing is installed until you press **Update**. The download comes from this
repository only, over HTTPS, and its SHA-256 checksum is verified before the old
file is replaced. If anything fails, the old version stays. The daily check can be
turned off in the settings.

## Privacy

Your speech is recorded by Chrome and processed by Google, under
[Google's privacy policy](https://policies.google.com/privacy). The page runs in a
separate Chrome profile that does not touch your normal one, and only Google
Translate gets access to the microphone there. The widget itself sends nothing
anywhere, except the update check to GitHub. Settings are stored on your computer;
recent texts are kept in memory only and are gone when you quit.

## Please note

This project is not affiliated with or endorsed by Google. It operates the public
Google Translate web page automatically, which may be subject to
[Google's terms](https://policies.google.com/terms); please check that your use is
allowed. Google can change the page at any time, and the widget may then need an
update.

## বাংলা

**Voice Translate** উইন্ডোজের জন্য ছোট একটি ভয়েস টাইপিং ও অনুবাদ উইজেট।

- **যা লাগবে:** Windows 10/11, Google Chrome, ইন্টারনেট ও মাইক্রোফোন।
- **ইনস্টল:** [সর্বশেষ রিলিজ](https://github.com/phpcarry32/voice-translate/releases/latest)
  থেকে `voice-translate.exe` নামিয়ে নিজের কোনো ফোল্ডারে রেখে চালু করুন। SmartScreen
  সতর্কতা দেখালে **More info → Run anyway** চাপুন।
- **ব্যবহার:** যেখানে লিখতে চান সেখানে ক্লিক করে `Ctrl+Alt+Space` চাপুন, বোতাম **লাল**
  হলে কথা বলুন, শেষে `Space` চাপুন। লেখা নিজে থেকেই ওই ঘরে বসে যাবে। বাতিল করতে `Esc`।
- **শর্টকাট ও মাইক্রোফোন:** Settings থেকে শুরু ও শেষের শর্টকাট বদলানো যায় এবং একাধিক
  মাইক্রোফোন থাকলে বেছে নেওয়া যায়।
- **মোড:** বাংলা → বাংলা, ইংরেজি → বাংলা, বাংলা → ইংরেজি।
- **আপডেট:** নতুন ভার্সন এলে উইজেট জানাবে; **Update** চাপলেই ইনস্টল হবে।
- **গোপনীয়তা:** আপনার কথা Chrome-এর মাধ্যমে Google প্রক্রিয়া করে। কোনো API key লাগে না।
  প্রকল্পটির সঙ্গে Google-এর কোনো সম্পর্ক নেই।

## Build from source

On Windows, with [Rust](https://rustup.rs) and the Visual Studio C++ build tools:

```powershell
cargo build --release
```

The program is `target\release\voice-translate.exe`.

## Contributing

Issues and pull requests are welcome. Before opening one, please run:

```powershell
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

- `src/page.rs` holds everything that depends on Google's page. If the widget says
  "Google changed its page", that is the file to repair.
- `src/state.rs`, `settle.rs`, `layout.rs`, `settings.rs` and `update.rs` are plain
  logic with unit tests. `src/engine.rs` drives Chrome. `src/win/` talks to Windows.
- `cargo test --test engine -- --ignored --test-threads 1` runs the engine with
  Chrome against a stand-in page (needs Python and OpenSSL).
- `cargo run --example shots -- pictures` renders every state to PNG files.
- The **Live check** workflow speaks to the finished program through a virtual
  audio cable and checks what it types.

To release, set the version in `Cargo.toml`, merge, and push a matching tag such
as `v0.1.0`. GitHub Actions builds the program and publishes it with its checksum.

## License

[MIT](LICENSE)
