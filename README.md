# TapAcross · 搭手

Control your Mac, browser and USB-connected iPhone by voice from the macOS menu bar.

> “电脑打开计算器，手机切到秒表，先别计时。”
>
> “手机底下还有哪几个标签？”
>
> “切回世界时钟。”

TapAcross keeps the conversation going across devices. A Rust controller sends the confirmed transcript and live app context to ChatGPT. The model chooses tools and reads their results. A native Swift panel shows progress and lets you interrupt the current turn.

[中文使用指南](docs/live.md) · [How it works](#how-a-turn-works) · [Privacy](#data-and-access) · [Credits](NOTICE.md) · [MIT](LICENSE)

## What you can try

| Say this | What happens |
| --- | --- |
| “这页讲的是什么？” | Reads the active browser tab through macOS Accessibility. |
| “总结这个 YouTube 视频，标出时间。” | Fetches public captions and shows a timestamped summary in a side panel. |
| “让我看看手机。” | Opens a live USB preview of the iPhone on your Mac. |
| “手机上翻到下一个视频。” | Sends a swipe and reads the resulting screen with local OCR on the Mac. |

**Prototype 0.5.2.** Speech recognition is tuned for Mandarin. Voice and mirror frames stay on your Mac. Requested screen text and captions can reach ChatGPT. Actions can affect real accounts. Start with a test phone and the Clock app.

## Run on macOS

Install Rust 1.90+, Xcode command-line tools, uv, Node.js with npm, Chrome and the Codex CLI. Use ChatGPT sign-in. The prototype uses the experimental dynamic tools protocol tested with Codex 0.163.0. The current default is gpt-6.1-terra with low reasoning effort and priority service. Check your account's available models and [Fast mode usage](https://developers.openai.com/codex/speed/). Override SIDEHAND_MODEL and SIDEHAND_TIER in the controller environment if necessary.

The app still builds as `Sidehand.app` and uses the original Sidehand settings and cache paths. The Rust package is named `velotap`.

```sh
git clone https://github.com/getyak/tapacross.git
cd tapacross
codex login status
cargo build --release --locked
./scripts/install-speech.sh
./scripts/install-browser.sh
./scripts/native.sh
open target/release/Sidehand.app
```

The native build is locally signed. Install it at its final location before granting Accessibility. A changed development signature may require removing that entry and adding the new build in System Settings. Enable the microphone when prompted. Click the microphone once to keep listening across replies. Option-click records a single manual clip of about 16 seconds maximum. Control–Option–Space toggles the panel. The stop button interrupts the current turn, ends listening and closes the preview. An action already dispatched can still finish. Use 新对话 for a fresh model thread. The Chrome workspace persists separately.

For phone actions, set up [iPhone Use](https://github.com/zhongerxin/iPhone-use) and its signed WebDriverAgent, get a successful READY and open its preview. Keep the phone unlocked. TapAcross reuses the existing session, device cache and operation lock. If the session changes, restart TapAcross. To run just the web UI instead of the native app, use ./scripts/start.sh and visit [the local console](http://127.0.0.1:18280/). Run one controller at a time.

## How a turn works

* Local SenseVoice prepares a transcript during a pause. Resuming speech revokes the provisional turn. Only a confirmed transcript reaches the model. Native continuous listening joins multiple recognition windows for long utterances.
* Rust collects foreground names concurrently. A warm [Codex app-server](https://developers.openai.com/codex/app-server/) thread receives the original words and available context. The tool registry in src/agent.rs supplies iphone, computer, youtube, browser, together and pause_listening. Profiles map observed UI elements and installed app names to device operations. There is no command phrase parser.
* The model can answer, chain calls or run independent Mac and phone actions concurrently. Each call has an ID. Receipts distinguish execution evidence from a request that was only dispatched. The model can still make mistakes. Inspect the screen after an uncertain action. New confirmed speech can interrupt a pending response.
* Native controls depend on accessible labels and roles. Custom-drawn views may be invisible. For the foreground browser tab, computer.page reads the active accessibility web area and extracts static body text, links and headings. It omits browser chrome and form input values. It does not perform OCR. The independent browser worker uses Playwright with a separate Chrome profile in ~/.cache/sidehand/chrome. It cannot inherit logins from personal Chrome. The phone preview is read-only. CLI calls return mirror instructions without a window to display them.

## Video and phone tools

* YouTube uses the selected browser window via macOS Accessibility. The system opens links in the running browser according to its tab preferences. Choose from live video links, then ask for comments or a timed summary. When the browser is in the background, read-only caption requests can follow one unambiguous selected video. The comments tool reports page readability and confirmed scrolling separately. Keep the browser in front for clicks and scrolling.
* Install [yt-dlp](https://github.com/yt-dlp/yt-dlp#subtitle-options) in ~/.local/bin or the app PATH for public captions. No browser cookies are imported. The native panel shows the final answer after a successful caption read. The last transcript stays in memory for the same video and language until replaced or reset. A missing track, a network error or a different selected video can prevent a summary.
* The phone tool supplies live element keys to distinguish repeated labels. For animated feeds, local Vision OCR reads a fresh USB frame. Its coordinates are thousandths of the viewport, separate from accessibility points. A press or flick checks the app, uses a shallow WDA snapshot during dispatch, then restores the previous depth before releasing the shared lock. Inspect the returned frame text for the outcome. A successful gesture alone does not prove the content changed. For custom editors the keys operation can tap English letters and spaces on the observed iOS keyboard. Always check the reply target and draft before sending.
* Spoken app names are compared against installed names and aliases. The model sees the original transcription plus matching suggestions. A match cannot trigger an action by itself. To measure latency, separate ASR, time to first tool call, device dispatch, observation and the final model reply. Cloud inference, subtitle retrieval and device rendering have different latencies.

## Data and access

The app starts a model warm-up turn at launch. ChatGPT receives confirmed text, conversation history, foreground app names and requested tool results. These can include installed apps, control labels, form contents, requested phone OCR text, captions or page text. Microphone audio and mirror frames stay local. Use a trusted Mac and a test device. Keep the preview hidden around sensitive data. The localhost services on 18280 and 18281 must not be proxied. Web requests require the expected Host, Origin and custom header. Local processes can still invoke the controller. Provider policies and browser history apply independently of the ephemeral thread.

## Verify

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
swiftc native/Audio.swift tests/main.swift -o target/gatecheck
target/gatecheck
```

Optional integration checks on macOS use the locally installed speech model and a temporary Chrome profile. The Chrome test requires Accessibility and briefly brings a synthetic page to the foreground. It checks both computer.page and computer.read for body content, isolation of the inactive tab and exclusion of form data.

```sh
~/.cache/sidehand/asr/bin/python -B tests/speech.py
NODE_PATH="$HOME/.cache/sidehand/node_modules" node tests/page.cjs
```

With the app running and Clock in front on a test iPhone, python3 scripts/bench.py sends a synthetic Mandarin clip, follows up by text, switches real Clock tabs and interrupts a response. Requires ffmpeg and the macOS Tingting voice. The test uses model allowance. It checks the observed tool sequence, so alternative plans can fail the assertion. A file upload excludes speech endpointing. The older browser stress fixture uses a virtual microphone and fixed intervals. Earlier local-router times in docs are historical and do not measure ChatGPT.
