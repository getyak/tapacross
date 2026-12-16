# 搭手 · Sidehand

A local command bar for a Mac and its USB-connected iPhone. Type a command or speak Mandarin. The Mac and phone can work concurrently. The Rust controller checks the response from each device before starting dependent steps. The native AppKit overlay and the browser console share the same local controller.

[语音与镜像实测](docs/voice-context.md) · [中文使用说明与双端实测](docs/sidehand.md) · [Initial phone experiments](docs/design.md) · [Credits](NOTICE.md) · [MIT](LICENSE)

## Quick start on macOS

Use Rust 1.90+, Xcode command-line tools, curl and uv. Node.js and a ready [iPhone Use](https://github.com/zhongerxin/iPhone-use) installation with signed WebDriverAgent are required for phone commands. The Mac worker also works without a phone. This prototype supports a finite vocabulary. It has no general visual planner, cloud model or remote access.

```sh
brew install uv
cargo build --release --locked
./scripts/install-speech.sh
./scripts/native.sh
open target/release/Sidehand.app
```

The app runs in the menu bar. Click the phone icon for a floating read-only USB mirror. The title shows the current phone app and the footer tracks the Mac foreground app. Close it with ×. Use Control–Option–Space to toggle the panel. Press Return to submit text. Click the microphone to opt in to voice. Option-click it to record one utterance up to approximately 16 seconds and click the blue arrow to submit. Click the stop button to cancel or use the menu. A dispatched action can finish. Quit the panel from its menu to end services it started. For a browser-only session run `./scripts/start.sh` instead. Use one controller at a time. The development CLI and model directory retain the original VeloTap names for compatibility. The app is signed locally for development.

| Try | Result |
| --- | --- |
| 现在在哪 | Read both foreground apps and the selected phone tab when available |
| 手机底栏有什么 | List accessible tabs from the current screen |
| 手机点底栏的世界时钟 | Check and tap the named tab only on the current screen |
| 手机往下翻一页 | Swipe and check for a change in the visible rows |
| 电脑下一个标签页 | Switch browser tabs with Accessibility permission and verify a title change |
| 电脑当前应用 | Report the foreground application |
| 电脑打开计算器，同时手机打开秒表 | Activate Calculator and select Stopwatch in Clock concurrently |
| 电脑隐藏计算器，再手机世界时钟 | Hide Calculator, then switch to World Clock |
| 电脑新建草稿「My first draft」 | Save a unique plaintext file in `~/Library/Application Support/Sidehand/Drafts` and request TextEdit. Text only. |
| 手机打开时钟，再秒表 | Open Clock and select Stopwatch |
| 停止 | Cancel remaining operations on both devices |

A parallel stage can partially succeed. Check the result before trying again. Each worker accepts fixed operations only. Mac activation checks the frontmost bundle, opening Downloads checks Finder activation, draft creation verifies file contents. No arbitrary OS commands are accepted. The controller, speech process and UI must run on a trusted Mac. Preparing speech can briefly inspect a connected phone before the target is known. The overlay does not record your Mac desktop.

## iPhone and browser setup

The tested iPhone Use version was 0.3.16. Follow its setup instructions, run READY and open the live preview once. Sidehand reads that installation's local configuration and uses the same WDA session and operation lock. It never creates or signs a new phone session.

The speech installer pins and verifies the SenseVoice model (~239 MB) under `~/.cache/sidehand`. It creates a private Python environment using uv. For the optional Whisper tiny backend, install whisper.cpp, run `./scripts/model.sh` and set `SIDEHAND_ASR=whisper` when launching the service. Allow Accessibility for Sidehand in System Settings only if browser navigation is needed. Open [the local console](http://127.0.0.1:18280/) in Chrome. Use the exact loopback address. Keep the iPhone unlocked and in portrait orientation. Click 打开时钟, then 显示手机画面, then 开启语音 to grant microphone access. Try **打开秒表** and **世界时钟**. Press Esc to stop listening, hide the preview and cancel pending steps. A tap already in flight can still finish. Ctrl-C in the terminal shuts down the launcher.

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

If the phone session expires or changes, re-run iPhone Use READY, then restart Sidehand. Inspect the device after a timeout. The program never retries a click. A progress signal is not proof of success. Only the foreground app or selected tab is verified.

### Browser latency

Run `node scripts/browser-bench.cjs` with Chrome and a resolvable `playwright-core` package in addition to the benchmark dependencies above. This test opens Clock on the connected phone. Chrome feeds a generated test track through its virtual microphone, including silence between commands. The reported browser_ms starts at the last detected voice block and ends when the page receives the verified response. Watch the phone while running the benchmark. Inspect raw events if an utterance splits, two commands merge or one is missing.

The console can prepare a command after two quiet audio blocks, but a matching confirmation is required after five quiet blocks. Input resuming before then cancels that preparation. A missing confirmation expires after 500 ms. CLI and file-based requests already contain a complete utterance. The browser's three server metrics use the start of processing, which can now overlap the final pause.
