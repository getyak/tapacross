# VeloTap

Control a USB-connected iPhone from a Mac by voice or text. Rust runs speech recognition and UI inspection concurrently, resolves a visible navigation target, taps it once, and checks the resulting selection. The speech model runs locally through whisper.cpp.

This experimental build understands short commands for **Clock and App Store navigation**. It can open an app, switch its bottom tabs by name, move one tab left or right and interrupt a sequence. It cannot interpret arbitrary requests or control arbitrary apps. No model key is needed.

[中文设计与实测](docs/design.md) · [Upstream projects](NOTICE.md) · [License](LICENSE)

## Run

Use a trusted Mac and a test phone. You need Rust 1.90+, Node.js, curl, and a working [iPhone Use](https://github.com/zhongerxin/iPhone-use) installation with a signed WebDriverAgent runner. The tested plugin version was 0.3.16. Follow its setup instructions, run READY and open the live preview once. VeloTap reads that installation's local configuration and uses the same WDA session and operation lock. It never creates or signs a new session.

Install whisper.cpp with Homebrew if needed. Run the launcher from the repository root.

```sh
brew install whisper.cpp
./scripts/start.sh
```

The first launch downloads the multilingual Whisper tiny model (~78 MB), checks SHA-256, and builds the Rust binary. Open [the local console](http://127.0.0.1:18280/) in Chrome. Use the exact loopback address. Keep the iPhone unlocked and in portrait orientation. Click 打开时钟, then 显示手机画面, then 开启语音 to grant microphone access. Try **打开秒表** and **世界时钟**. Press Esc to stop listening, hide the preview and cancel pending steps. A tap already in flight can still finish. Ctrl-C in the terminal shuts down the launcher.

Use the CLI directly for text. Quote each command. A single command joined by 再 is parsed in full before execution. Each step needs a verified result before the next one can begin.

```sh
cargo build --locked --release
./target/release/velotap '打开时钟，再打开秒表，再世界时钟'
./target/release/velotap '打开应用商店，再游戏，再今天，再打开时钟'
./target/release/velotap 'open clock' 'stopwatch' 'world clock'
```

With the speech server running, the CLI also accepts short, mono, 16 kHz PCM WAV files up to 512,000 bytes each.

```sh
./target/release/velotap voice command.wav
```

English aliases work for text. The included ASR settings target Mandarin. The UI accepts a new utterance after a short pause. Overlapping commands are rejected while a task is running, except for stop. No continuous visual model or background recording is required. Changing tabs in the browser suspends the UI and requests cancellation.

## Extend and test

Set `VELOTAP_PROFILE` to a JSON file following [the App Store example](profiles/store.json) to restrict the process to one app. The first string in each group is the display name. Other strings match commands or native tab labels. Only enabled buttons inside a native tab bar are eligible. Custom-drawn controls, unlabeled tabs, login sheets, and complex layouts may not work. Validate new profiles on a test device.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The optional [device benchmark](scripts/bench.py) requires a running default server, Clock selected, Python 3, ffmpeg, and the macOS Tingting voice. Running it **moves the real iPhone between Clock tabs**. It never starts a timer or edits an alarm. The test uses four fixed phrases, each repeated three times per input mode. Speech timing starts with the complete audio payload. It excludes speaking time, voice endpoint detection and the time a browser spends drawing the result.

## Local trust boundary

Use this only on a trusted single-user machine. Services bind to loopback on ports 18280 and 18281. Web requests require the expected Host, same Origin and a custom header. Local processes can still call the services. Do not expose them through a proxy or tunnel. The optional preview shows the whole iPhone display, including notifications. Hide it before handling sensitive information. Cross-app switches are opt-in through the app names. An unlocked phone and current foreground identity are checked before navigating. The browser microphone starts off. The Rust process holds the latest frame in memory and sends audio to the local speech server. Keep upstream tools and their own logging and telemetry settings in mind.

If the phone session expires or changes, re-run iPhone Use READY, then restart VeloTap. Inspect the device after a timeout. The program never retries a click. A progress signal is not proof of success. Only the foreground app or selected tab is verified.

### Browser latency

Run `node scripts/browser-bench.cjs` with Chrome and a resolvable `playwright-core` package in addition to the benchmark dependencies above. This test opens Clock on the connected phone. Chrome feeds a generated test track through its virtual microphone, including silence between commands. The reported browser_ms starts at the last detected voice block and ends when the page receives the verified response. Watch the phone while running the benchmark. Inspect raw events if an utterance splits, two commands merge or one is missing.

The console can prepare a command after two quiet audio blocks, but a matching confirmation is required after five quiet blocks. Input resuming before then cancels that preparation. A missing confirmation expires after 500 ms. CLI and file-based requests already contain a complete utterance. The browser's three server metrics use the start of processing, which can now overlap the final pause.
