# Install TapAcross with a local agent

Use this runbook when a user asks you to install TapAcross on their Mac. The base target is a working menu bar app, one successful typed request and optional local voice. Add browser automation and USB phone control when requested. A build alone is incomplete. Keep results per capability.

## 1. Inspect before installing

- Use the user's Mac account. Reuse a checkout of `https://github.com/getyak/tapacross.git` or clone it in a new directory. Inspect `git remote -v`, `git status --short`, [setup.sh](scripts/setup.sh) and the scripts it invokes. Keep local modifications intact. Report the revision from `git rev-parse --short HEAD`.
- Check for an existing installation in `~/Applications/Sidehand.app`. If it exists, run `python3 scripts/doctor.py` and use the [update procedure](README.md#updating) only if an update was requested. A running process on port 18280 or 18281 is not permission to terminate it.
- Verify macOS, Git, a Swift toolchain and either [Homebrew](https://brew.sh/) or the dependencies listed in the [build section](README.md#build). For a new toolchain use `xcode-select --install`. Let the owner complete any OS prompts. Run `./scripts/setup.sh --check`, adding `--extras` if requested. Review missing packages and the account used by Codex. Never print environment dumps, access tokens, mobile identifiers or private screen content.

## 2. Install and verify the Mac

From the checkout run **one** command. Use `./scripts/setup.sh --install-deps` for base, or `./scripts/setup.sh --install-deps --extras` for the demo dependencies. Omit `--install-deps` if packages are already managed. If interrupted, check whether the destination exists before retrying. Use the reported failing component to [recover](README.md#troubleshooting). Preserve working caches.

Let the owner sign in to Codex with ChatGPT. No transcription API key is required. Keep the microphone off during setup. Leave existing speech preferences intact. For local speech tests select **Speech recognition → Local · SenseVoice**. Explain that the general agent can send text and requested tool evidence to ChatGPT. Never request credentials in chat or change system privacy settings silently.

Run `python3 scripts/doctor.py --wait`. The controller, registry and local recognizer must respond. Use the [first-run check](README.md#first-run) to test the planner. If the owner only asked to install, avoid making external changes, opening private material or submitting a public reply. For browser control, check the selected build's Accessibility permission and test a public page. Never claim a successful model turn from a port check.

## 3. Add the iPhone when requested

Follow [Connect a physical iPhone](README.md#connect-a-physical-iphone). If the iPhone Use plugin already exists, check setup status first. Reuse a healthy runner or a pending build. Follow that plugin's setup skill and keep the signing information local. If a host restart is required, tell the owner how to resume from this step with the same checkout.

Use the owner's chosen phone and development team. Hand off Apple login, trust, Developer Mode, device unlock and authentication prompts. Do not replace an existing phone configuration to resolve an ambiguous device choice. Require a fresh READY response, then restart TapAcross after session changes. Verify the mirror and a read-only Clock observation before attempting navigation. Skip the notebook companion unless requested.

## 4. Report the result

Return the checkout path, commit, installed app path, actual checks, and any pending owner steps. Separate Mac typing, microphone, browser, local model, phone control and frame preview. Mark untested features explicitly. If the owner wants to use TapAcross as tools in an external agent, follow [MCP over stdio](README.md#mcp-over-stdio) and verify tool discovery in that client. Installing the app alone does not register a tool server.
