<img src="assets/icon.png" width="96" align="right" alt="">

# Voice Translate

A small always-on-top widget for Windows and Mac. Click a text field in any
app, press the microphone, speak – and the text appears in that field.

| Mode | You speak | It types |
| --- | --- | --- |
| Bangla → Bangla | Bangla | the same words |
| English → Bangla | English | the Bangla translation |
| Bangla → English | Bangla | the English translation |

There is no account, no API key and no subscription. The program is small
and written in Rust. It uses the Google Chrome you already have to open the normal
Google Translate page, and that page does the listening and translating.

**You need:** Windows 10 or 11 (64-bit) or macOS 12 or newer (Apple or Intel chip),
[Google Chrome](https://www.google.com/chrome/),
an internet connection and a microphone.

## Install on Windows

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

## Install on a Mac

1. Download `voice-translate-mac.zip` from the
   [latest release](https://github.com/phpcarry32/voice-translate/releases/latest)
   and open it.
2. Move **Voice Translate** to the *Applications* folder and open it.
3. The app is not signed with a paid Apple certificate, so macOS blocks it the
   first time. If you trust the download, go to **System Settings → Privacy &
   Security**, scroll down and choose **Open Anyway**. You can compare the ZIP
   file with the published checksum first:

   ```bash
   shasum -a 256 ~/Downloads/voice-translate-mac.zip
   ```
4. macOS asks for two permissions, and the app needs both:
   - **Microphone**, so that you can be heard.
   - **Accessibility**, so that the text can be typed into other apps. Turn on
     *Voice Translate* in the list that opens.

There is no Dock icon for the widget; it lives in the menu bar. After an update
macOS asks for the permissions again, because it ties them to the exact program.

To uninstall, turn off *Open at login*, quit, and delete the app and the folder
`~/Library/Application Support/VoiceTranslate`.

## Use

On a Mac the start shortcut is <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Space</kbd>; the
rest is the same.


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
new keys. The start shortcut needs Ctrl, Alt or Win (on a Mac Ctrl, Option
or Cmd), or an F key such as
<kbd>F9</kbd>, because it is active in every app. The finish shortcut can be any key.

- With more than one microphone, choose one under **Settings → Microphone**. Until
  then the default of the system is used.
- If you switch to another window meanwhile, nothing is typed. The text stays in
  the widget with a **Copy text** button.
- Drag the widget to move it and drag its edges to resize it. The buttons at the top
  open the settings, keep it on top, switch to the compact view and hide it.
- The icon in the tray or menu bar shows the state. Left click shows or hides the widget, right
  click opens the menu.
- If Google shows a consent, sign-in or "are you a robot" page, its window comes
  to the front. Answer it yourself; the widget never does that for you.
- Windows does not let a normal program type into apps that run as
  administrator. The text can be copied instead.
- On a Mac a second Chrome icon is in the Dock while the widget uses Chrome, and
  for a minute afterwards. A link you open from another app in that time may open
  in that Chrome.

## Update

The widget asks GitHub once a day whether there is a newer release and tells you.
Nothing is installed until you press **Update**. The download comes from this
repository only, over HTTPS, and its SHA-256 checksum is verified before the old
version is replaced. If anything fails, the old version stays. The daily check can be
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

**Voice Translate** উইন্ডোজ ও ম্যাকের জন্য ছোট একটি ভয়েস টাইপিং ও অনুবাদ উইজেট।

- **যা লাগবে:** Windows 10/11 অথবা macOS 12 বা তার নতুন, Google Chrome, ইন্টারনেট ও মাইক্রোফোন।
- **উইন্ডোজে ইনস্টল:** [সর্বশেষ রিলিজ](https://github.com/phpcarry32/voice-translate/releases/latest)
  থেকে `voice-translate.exe` নামিয়ে নিজের কোনো ফোল্ডারে রেখে চালু করুন। SmartScreen
  সতর্কতা দেখালে **More info → Run anyway** চাপুন।
- **ম্যাকে ইনস্টল:** একই পাতা থেকে `voice-translate-mac.zip` নামিয়ে খুলুন, অ্যাপটি
  *Applications* ফোল্ডারে রেখে চালু করুন। প্রথমবার macOS আটকালে **System Settings →
  Privacy & Security → Open Anyway** চাপুন। এরপর **Microphone** ও **Accessibility**
  অনুমতি দিন; Accessibility ছাড়া লেখা অন্য অ্যাপে বসবে না।
- **ব্যবহার:** যেখানে লিখতে চান সেখানে ক্লিক করে `Ctrl+Alt+Space` (ম্যাকে `Ctrl+Shift+Space`) চাপুন, বোতাম **লাল**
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

On a Mac, with Rust and the Xcode command line tools, this builds the app for both
chips into the folder `dist`:

```bash
scripts/package-mac.sh
```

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
  logic with unit tests. `src/engine.rs` drives Chrome. `src/ui.rs` draws the
  widget, `src/win/` talks to Windows and `src/mac/` to macOS.
- `cargo test --test engine -- --ignored --test-threads 1` runs the engine with
  Chrome against a stand-in page (needs Python and OpenSSL).
- `cargo run --example shots -- pictures` renders every state to PNG files.
- The **Live check** workflow speaks to the finished program through a virtual
  audio cable and checks what it types.

To release, set the version in `Cargo.toml`, merge, and push a matching tag such
as `v0.1.0`. GitHub Actions builds both programs and publishes them with their checksums.

## License

[MIT](LICENSE)
