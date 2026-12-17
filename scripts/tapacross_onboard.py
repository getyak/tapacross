#!/usr/bin/env python3
"""Click-to-run first-time setup for a local TapAcross checkout.

The Install TapAcross.command file calls this.  It keeps existing credentials,
asks only for the selected provider's key/base URL/model, writes the private
planner config, starts the installed app through LaunchServices, and lets the
app show its drag-to-System-Settings permission guide.
"""
import getpass
import json
import os
import shutil
import subprocess
import sys
import urllib.error
import urllib.request


ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
HOME = os.path.expanduser("~")
CONFIG = os.path.join(HOME, ".config/sidehand/planner.json")
BRIDGE = os.path.join(ROOT, "scripts/tapacross_api_planner.py")
APP = os.path.join(HOME, "Applications/Sidehand.app")
DEFAULTS = {
    "openai": {
        "kind": "responses",
        "base_url": "https://api.openai.com/v1",
        "model": "gpt-6.1-terra",
        "reasoning_effort": "low",
    },
    "deepseek": {
        "kind": "chat_completions",
        "base_url": "https://api.deepseek.com/v1",
        "model": "deepseek-v4-pro",
    },
}


def pause(text="按回车继续……"):
    try:
        input(text) if sys.stdin.isatty() else None
    except EOFError:
        pass


def load_config():
    if os.path.isfile(CONFIG):
        with open(CONFIG, encoding="utf-8") as handle:
            return json.load(handle)
    return {"active": "openai", "bridge": BRIDGE, "providers": {}}


def save_config(config):
    os.makedirs(os.path.dirname(CONFIG), exist_ok=True)
    config["bridge"] = BRIDGE
    temporary = CONFIG + ".tmp"
    with open(temporary, "w", encoding="utf-8") as handle:
        json.dump(config, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
    os.chmod(temporary, 0o600)
    os.replace(temporary, CONFIG)


def ensure_installed():
    if os.path.isfile(os.path.join(APP, "Contents/MacOS/Sidehand")):
        return True
    print("未找到已安装的 TapAcross。")
    answer = input("现在从当前源码构建并安装？[Y/n] ").strip().lower()
    if answer == "n":
        return False
    print("正在构建（scripts/setup.sh --build-only）……")
    result = subprocess.run(["bash", os.path.join(ROOT, "scripts/setup.sh"), "--build-only"])
    if result.returncode != 0:
        print("构建失败。请查看上面的错误。")
        return False
    built = os.path.join(ROOT, "target/release/Sidehand.app")
    if not os.path.isdir(built):
        print("构建成功但没有找到 target/release/Sidehand.app")
        return False
    os.makedirs(os.path.dirname(APP), exist_ok=True)
    target = APP + ".new"
    if os.path.exists(target):
        shutil.rmtree(target)
    subprocess.run(["ditto", built, target], check=True)
    if os.path.exists(APP):
        backup = os.path.join(ROOT, ".backup", "Sidehand.app.before-onboard")
        os.makedirs(os.path.dirname(backup), exist_ok=True)
        if not os.path.exists(backup):
            subprocess.run(["ditto", APP, backup], check=True)
        shutil.rmtree(APP)
    os.replace(target, APP)
    subprocess.run(["codesign", "--verify", "--deep", "--strict", APP], check=True)
    return True


def validate(provider, base_url, api_key):
    url = base_url.rstrip("/") + "/models"
    request = urllib.request.Request(url, headers={"Authorization": "Bearer " + api_key})
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            print("API key 验证成功（HTTP %s）。" % response.status)
            return True
    except Exception as error:
        print("验证没有通过：%s" % error)
        return False


def configure():
    config = load_config()
    providers = config.setdefault("providers", {})
    print("\n可用后端：")
    choices = ["openai", "deepseek"]
    for index, name in enumerate(choices, 1):
        print("  %d. %s" % (index, name))
    print("  3. 其他 OpenAI 兼容 API")
    selected = input("选择模型后端 [1]: ").strip() or "1"
    if selected == "2":
        name = "deepseek"
    elif selected == "3":
        name = input("后端代号（例如 custom）: ").strip() or "custom"
    else:
        name = "openai"
    defaults = dict(DEFAULTS.get(name, {}))
    current = dict(providers.get(name, {}))
    merged = defaults | current
    key = getpass.getpass("API key（留空保留现有值）: ").strip()
    if not key:
        key = current.get("api_key") or merged.get("api_key")
    if not key:
        print("没有 API key，取消配置。")
        return False
    base_url = input("Base URL [%s]: " % merged.get("base_url", "https://api.openai.com/v1")).strip()
    base_url = base_url or merged.get("base_url", "https://api.openai.com/v1")
    model = input("模型 [%s]: " % merged.get("model", "gpt-6.1-terra")).strip()
    model = model or merged.get("model", "gpt-6.1-terra")
    kind = merged.get("kind") or ("responses" if name == "openai" else "chat_completions")
    if not validate(name, base_url, key):
        if input("仍然保存？[y/N] ").strip().lower() != "y":
            return False
    entry = {"kind": kind, "base_url": base_url, "api_key": key, "model": model}
    if merged.get("reasoning_effort"):
        entry["reasoning_effort"] = merged["reasoning_effort"]
    providers[name] = entry
    config["active"] = name
    save_config(config)
    print("已保存到 %s（权限 0600，active=%s）。" % (CONFIG, name))
    return True


def main():
    print("TapAcross 首次安装与配置")
    print("仓库：", ROOT)
    if not ensure_installed():
        pause()
        return 1
    ok = configure()
    if ok:
        # LaunchServices is required for macOS to attribute Accessibility to
        # Sidehand.app rather than to this terminal or Python.
        subprocess.run(["open", "-na", APP, "--args", "--show-phone"], check=False)
        print("\nTapAcross 已打开。若权限缺失，会出现拖拽引导：")
        print("  将 TapAcross 图标直接拖入 系统设置 → 隐私与安全性 → 辅助功能 / 屏幕录制 的列表。")
        print("  不需要点列表左下角的 ＋。")
    pause("\n完成，按回车关闭……")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
