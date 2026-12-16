# 搭手 0.3 实测

点输入条右侧的手机图标，Mac 右侧会出现 iPhone 画面。窗口上边显示手机正在用的应用，下边显示 Mac 的前台应用。请用语音或文字操作，镜像不接收点击。点右上角的 × 收起，或用菜单栏的「停止」同时关闭语音和预览。

先问「现在在哪」。如果电脑正在用 Chrome，手机停在秒表，搭手会分别报出 Chrome 和「时钟 · 秒表」。再问「手机底栏有什么」，它会从当前界面读取标签。可以说「手机点底栏的世界时钟」，也可以直接说「电脑打开计算器，同时手机打开秒表」。手机会停在秒表页，不会自动开始计时。

## 怎样听完一句话

旧版本把常用动作写进 Whisper 的提示词。测试中有一次，录音说「电脑当前应用」，模型返回「电脑打开计算器」。新版默认用本机的 [SenseVoice](https://k2-fsa.github.io/sherpa/onnx/sense-voice/pretrained.html)，不向模型提示可执行动作。这条录音仍然转写错了，但解析器没有把结果认成指令。

参考 Freefall 的[提前转写](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/audio/early.py)和[噪声估计](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/audio/vad.py)，搭手在停顿时并行转写和读取手机界面，等短句静音 320 毫秒、长句静音 512 毫秒才提交。中途接着说就丢掉旧结果。说话习惯里停顿更长时，按住 ⌥ 点击麦克风，录完再点上箭头。停止也可能听错，紧急时点停止键。已经下发的点击仍可能完成。

[Freefall 的本地指令](https://github.com/walidboulanouar/freefall/blob/e369e3ecf6733df6e6de389d2050f487c8f361cf/src/freefall/instant.py)适合开应用、切标签这类目标明确的动作。这里用 Rust 解析中文，Swift 获取 Mac 前台和焦点，iPhone Use 提供 USB 画面与操作通道。每次操作前核实当前页面。遇到重名、系统弹窗或画面和选中项不一致，搭手会等新画面或停止。它还不能根据任意屏幕内容规划工作。

## 真机结果

| 测试 | 结果 |
| --- | --- |
| [56 条转写对照](voice-asr.jsonl) | 旧版 22 条完全匹配，安装版 31 条。请求耗时中位数 143 → 99 毫秒，P95 为 1185 → 185 毫秒 |
| [原生语音回放](voice-native.jsonl) | 12 次全部选对，11 次在一秒内确认。中位数 895 毫秒，最慢 1405 毫秒 |
| [Chrome 虚拟麦克风](voice-browser.jsonl) | 12 次全部选对，11 次在一秒内确认。中位数 920 毫秒，最慢 1003 毫秒。[旧版](browser-installed.jsonl)为 895 和 1416 毫秒 |
| [一句话并行操作两台设备](voice-dual.jsonl) | 两次都确认了 Mac 计算器和 iPhone 秒表。从尾音到结果分别为 2889 和 1638 毫秒 |
| Mac 独立 Chrome 测试窗口 | 安装版切到下一个标签页用时 74 毫秒。测试页测得向下移动 700 像素，搭手自己未能确认距离，因此提示人工核对并停止后续动作 |

测试用系统合成的普通话和真实 iPhone。没有录用户的声音。转写对照按相同音频的 SHA-256 配对，忽略标点、空白和部分繁简字差异，包含 curl 调用开销。基础组两版都是 17/28，扩展组从 5/28 变成 14/28。Eddy 快速语音仍有明显误识别。首次开发服务测试的识别请求最慢达 3423 毫秒，安装版数据不代表冷启动。

短句测试在时钟的四个标签间来回切换。计时从最后一个有声采样块开始，收到选中结果时结束。分位数采用最近秩。原生测试把音频按 32 毫秒的节奏送进 Swift 采样函数，跳过物理麦克风。第一轮用主队列延时批量调度，出现四次确认超时和一次点击结果未知，部分回执计时还混入了下一句。换用独立线程按时送样、按请求编号记录尾音后得到表中结果。这轮复测不能排除机器忙时的超时。

## 复现和配置

运行 `scripts/install-speech.sh` 安装本机语音模型。启动后可运行 `python3 scripts/speech-bench.py .local/base --engine sensevoice` 和 `python3 scripts/speech-bench.py .local/extra --engine sensevoice --extended`。旧版数据取自 6833c78 的 Whisper tiny 服务。转写脚本不操作设备。运行 `node scripts/browser-bench.cjs` 会操作真机，请先看 [README](../README.md) 里的环境要求。

Mac 切换浏览器标签和翻页需要为搭手开启「隐私与安全性 → 辅助功能」。应用列表来自当前手机的 iPhone Use 安装缓存。可以在 `~/.config/sidehand/phone-names.json` 为已经安装的应用加中文别名，格式为 `{"org.example.Reader":["阅读器"]}`，重启后说「手机打开阅读器」。这份配置只用于本机匹配，不会训练模型。
