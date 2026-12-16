use crate::intent::{Action, Profile};
use anyhow::{Context, Result, ensure};
#[derive(Debug, Default)]
pub struct Stage {
    pub mac: Option<String>,
    pub phone: Option<(usize, Action)>,
}
fn desktop_installed(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\r', '\n']) {
        return false;
    }
    [
        "/Applications",
        "/System/Applications",
        "/System/Applications/Utilities",
    ]
    .iter()
    .filter_map(|root| std::fs::read_dir(root).ok())
    .flatten()
    .flatten()
    .any(|f| {
        let p = f.path();
        p.extension().is_some_and(|s| s == "app")
            && p.file_stem()
                .is_some_and(|s| s.to_string_lossy().to_lowercase().replace(' ', "") == name)
    })
}
fn normalize(text: &str) -> String {
    let mut s = text.to_lowercase().replace(
        ['，', '。', '、', ',', '！', '!', '?', '？', ' ', '\n', '.'],
        "",
    );
    for (a, b) in [
        ("電腦", "电脑"),
        ("手機", "手机"),
        ("打開", "打开"),
        ("計算器", "计算器"),
        ("秒錶", "秒表"),
        ("鬧鐘", "闹钟"),
        ("計時器", "计时器"),
        ("幫我", "帮我"),
        ("時鐘", "时钟"),
        ("然後", "再"),
        ("然后再", "再"),
        ("然后", "再"),
        ("接着", "再"),
        ("並且", "同时"),
        ("同時", "同时"),
        ("并且", "同时"),
        ("同事手机", "同时手机"),
        ("同时在手机", "同时手机"),
        ("同时电脑上", "同时电脑"),
        ("打开一下", "打开"),
        ("切换一下到", "切换到"),
        ("切换至", "切换到"),
        ("秒标", "秒表"),
        ("计算机上的", "电脑上的"),
        ("计算机上", "电脑上"),
        ("电脑端", "电脑"),
        ("手机端", "手机"),
        ("苹果手机", "手机"),
        ("世界时间", "世界时钟"),
        ("世界十钟", "世界时钟"),
        ("别动了", "停止"),
        ("停一下", "停止"),
        ("停下来", "停止"),
        ("停止操作", "停止"),
    ] {
        s = s.replace(a, b)
    }
    for prefix in ["", "帮我", "请帮我", "麻烦你"] {
        for device in ["手机上", "电脑上"] {
            if let Some(tail) = s.strip_prefix(&format!("{prefix}再{device}")) {
                return format!("{prefix}在{device}{tail}");
            }
        }
    }
    s
}
fn trim(mut s: &str) -> &str {
    for pre in [
        "那个",
        "麻烦你",
        "可以",
        "能不能",
        "请",
        "麻烦",
        "帮我",
        "给我",
        "在",
        "把",
        "的",
        "帮我",
        "给我",
        "先",
    ] {
        s = s.strip_prefix(pre).unwrap_or(s)
    }
    for tail in [
        "好不好",
        "可以吗",
        "行吗",
        "好吗",
        "谢谢",
        "一下",
        "一下吧",
        "吧",
        "嘛",
        "吗",
        "一下",
    ] {
        s = s.strip_suffix(tail).unwrap_or(s)
    }
    s
}
pub fn plan(profiles: &[Profile], text: &str, initial: usize) -> Result<Vec<Stage>> {
    // Preserve literal content, including punctuation, case and sequencing words.
    if let Some(body) = text
        .trim()
        .strip_prefix("电脑新建草稿「")
        .and_then(|v| v.strip_suffix('」'))
    {
        ensure!(
            !body.trim().is_empty() && !body.contains(['「', '」']),
            "请提供一段完整的草稿"
        );
        return Ok(vec![Stage {
            mac: Some(format!("draft {}", serde_json::to_string(body)?)),
            phone: None,
        }]);
    }
    let phrase = normalize(text);
    if matches!(
        phrase.as_str(),
        "我现在在哪"
            | "现在在哪"
            | "当前环境"
            | "现在什么环境"
            | "现在是什么环境"
            | "看一下当前环境"
            | "两边都打开了什么"
            | "现在在哪个应用"
    ) {
        return Ok(vec![Stage {
            mac: Some("front".into()),
            phone: Some((initial, Action::Current)),
        }]);
    }
    ensure!(
        ![
            "不要",
            "别打开",
            "不打开",
            "不用",
            "不需要",
            "不想",
            "别点",
            "不能"
        ]
        .iter()
        .any(|bad| phrase.contains(bad))
            || phrase == "别点了",
        "听到否定语气，未执行"
    );
    let mut index = initial;
    let mut stages = vec![];
    for group in phrase.split('再') {
        let mut stage = Stage::default();
        for piece in group.split("同时") {
            let s = trim(piece);
            let mac = ["电脑上", "电脑里", "电脑", "mac上", "mac"]
                .iter()
                .find_map(|p| s.strip_prefix(p));
            let phone = ["手机上", "手机里", "手机", "iphone上", "iphone"]
                .iter()
                .find_map(|p| s.strip_prefix(p));
            let part = trim(mac.or(phone).unwrap_or(s));
            let requested = part
                .strip_prefix("打开")
                .or_else(|| part.strip_prefix("启动"))
                .or_else(|| part.strip_prefix("open"))
                .or_else(|| part.strip_prefix("切到"))
                .or_else(|| part.strip_prefix("切换到"));
            let name = requested.unwrap_or(part);
            if phone.is_some() {
                let op = match part {
                    "底栏有什么" | "有哪些标签" | "底部有什么" | "底栏有哪些" | "有哪些选项" => {
                        Some(Action::Options)
                    }
                    "当前应用"
                    | "当前页面"
                    | "当前界面"
                    | "现在在哪"
                    | "什么页面"
                    | "哪个应用"
                    | "在哪"
                    | "哪"
                    | "在什么页面"
                    | "现在是什么页面"
                    | "在哪个应用"
                    | "现在在哪个应用"
                    | "现在打开了什么"
                    | "打开了什么"
                    | "现在是什么应用"
                    | "现在是什么界面" => Some(Action::Current),
                    "返回桌面" | "回到主屏幕" | "回到主屏" | "回桌面" | "回到桌面" | "回主屏幕"
                    | "回到首页面" => Some(Action::Home),
                    "往下滑" | "向下滑" | "下滑" | "往下滚" | "向下滚动" | "往下翻" | "向下翻"
                    | "下翻一页" | "往下翻一页" | "往下滑一页" | "往下看" => {
                        Some(Action::Scroll(true))
                    }
                    "往上滑" | "向上滑" | "上滑" | "往上滚" | "向上滚动" | "往上翻" | "向上翻"
                    | "上翻一页" | "往上翻一页" | "往上滑一页" | "往上看" => {
                        Some(Action::Scroll(false))
                    }
                    _ => [
                        "点一下底栏的",
                        "点一下下面的",
                        "点击下面的",
                        "点下面的",
                        "点击底栏的",
                        "点底栏的",
                        "点底部的",
                        "点一下底部的",
                        "切换到底栏的",
                        "切到底栏的",
                        "点击底部的",
                    ]
                    .iter()
                    .find_map(|p| part.strip_prefix(p))
                    .filter(|s| !s.is_empty())
                    .map(|s| Action::VisibleTab(s.to_owned())),
                };
                if let Some(op) = op {
                    ensure!(stage.phone.is_none(), "同一台手机请分步操作");
                    stage.phone = Some((index, op));
                    continue;
                }
                if requested.is_some() {
                    let matches = profiles
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| {
                            p.names
                                .iter()
                                .any(|n| n.to_lowercase().replace(' ', "") == name)
                        })
                        .collect::<Vec<_>>();
                    ensure!(matches.len() < 2, "应用重名，未执行");
                    if let Some((i, p)) = matches.first() {
                        ensure!(stage.phone.is_none(), "同一台手机请分步操作");
                        stage.phone = Some((*i, Action::Open));
                        if !p.tabs.is_empty() {
                            index = *i
                        }
                        continue;
                    }
                }
            }
            let cmd = match name {
                "计算器" | "計算機" | "calculator" => Some("calculator"),
                "访达" | "finder" => Some("finder"),
                "浏览器" | "safari" => Some("safari"),
                "谷歌浏览器" | "chrome" => Some("chrome"),
                "文本编辑" | "textedit" => Some("textedit"),
                "下载文件夹" | "下载目录" | "downloads" => Some("downloads"),
                "当前应用"
                | "前台应用"
                | "front"
                | "现在在哪"
                | "现在是什么应用"
                | "现在打开了什么"
                | "什么应用"
                | "哪个应用"
                | "哪"
                | "在什么应用"
                | "现在在哪个应用" => Some("front"),
                "下一个标签页" | "下一个标签" | "下一标签页" if mac.is_some() => {
                    Some("browserNext")
                }
                "上一个标签页" | "上一个标签" | "上一标签页" if mac.is_some() => {
                    Some("browserPrevious")
                }
                "往下滑" | "往下翻" | "向下滚动" | "往下翻一页" if mac.is_some() => {
                    Some("pageDown")
                }
                "往上滑" | "往上翻" | "向上滚动" | "往上翻一页" if mac.is_some() => {
                    Some("pageUp")
                }
                "隐藏计算器" => Some("hideCalculator"),
                "时钟" | "時鐘" | "clock" if mac.is_some() => Some("clock"),
                "应用商店" | "appstore" if mac.is_some() => Some("store"),
                _ => None,
            };
            if mac.is_some() && cmd.is_none() && requested.is_some() && desktop_installed(name) {
                ensure!(stage.mac.is_none(), "同一台电脑请分步操作");
                stage.mac = Some(format!("launch {name}"));
                continue;
            }
            if phone.is_none()
                && let Some(op) = cmd
            {
                ensure!(stage.mac.is_none(), "同一台电脑的操作请用「再」连接");
                stage.mac = Some(op.to_owned());
            } else {
                ensure!(mac.is_none() && stage.phone.is_none(), "设备或指令不明确");
                let part = if part.starts_with("启动") {
                    format!("打开{name}")
                } else {
                    part.to_owned()
                };
                let (i, action) = if let Ok(mut plan) = crate::intent::plan(profiles, &part, index)
                {
                    plan.pop().context("指令为空")?
                } else {
                    let mut found =
                        profiles
                            .iter()
                            .enumerate()
                            .filter_map(|(i, p)| match p.parse(&part) {
                                Ok(Action::Tab(n)) => Some((i, Action::Tab(n))),
                                _ => None,
                            });
                    let only = found.next().context("无法确认目标")?;
                    ensure!(found.next().is_none(), "目标不唯一");
                    only
                };
                ensure!(
                    !profiles[i].tabs.is_empty() || phone.is_some() && requested.is_some(),
                    "请明确说手机打开哪个应用"
                );
                index = i;
                stage.phone = Some((i, action));
            }
        }
        stages.push(stage);
    }
    ensure!(
        !stages
            .iter()
            .any(|s| matches!(s.phone, Some((_, Action::Stop))))
            || (stages.len() == 1 && stages[0].mac.is_none()),
        "停止需要单独说"
    );
    Ok(stages)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Result<Vec<Stage>> {
        let profiles = [
            serde_json::from_str(include_str!("../profiles/clock.json"))?,
            serde_json::from_str(include_str!("../profiles/store.json"))?,
        ];
        plan(&profiles, s, 0)
    }
    #[test]
    fn conversational_device_commands() {
        let p = parse("帮我在电脑上打开一下计算器，同时在手机上打开秒表吧。").unwrap();
        assert_eq!(p[0].phone, Some((0, Action::Tab(2))));
        assert_eq!(p[0].mac.as_deref(), Some("calculator"));
        assert!(matches!(
            parse("手机上点底栏的收藏").unwrap()[0].phone,
            Some((_, Action::VisibleTab(_)))
        ));
        assert_eq!(
            parse("请帮我在手机上往下翻一页").unwrap()[0].phone,
            Some((0, Action::Scroll(true)))
        );
        assert_eq!(
            parse("手机底栏有什么").unwrap()[0].phone,
            Some((0, Action::Options))
        );
        assert_eq!(
            parse("帮我再手机上打开秒表").unwrap()[0].phone,
            Some((0, Action::Tab(2)))
        );
        assert_eq!(
            parse("手机在哪个应用").unwrap()[0].phone,
            Some((0, Action::Current))
        );
        assert!(parse("不要帮我打开计算器").is_err());
        assert!(parse("手机别打开秒表").is_err());
        assert_eq!(parse("现在在哪").unwrap()[0].mac.as_deref(), Some("front"));
        assert!(parse("电脑打开未知应用并发送").is_err());
    }
    #[test]
    fn names_require_unique_device_and_explicit_verb() {
        let mut profiles =
            vec![serde_json::from_str(include_str!("../profiles/clock.json")).unwrap()];
        profiles.push(Profile {
            bundle: "test.local".into(),
            names: vec!["Demo".into(), "示例".into()],
            tabs: vec![],
        });
        assert!(plan(&profiles, "示例", 0).is_err());
        assert!(plan(&profiles, "打开示例", 0).is_err());
        assert_eq!(
            plan(&profiles, "手机打开示例", 0).unwrap()[0].phone,
            Some((1, Action::Open))
        );
        profiles.push(Profile {
            bundle: "test.other".into(),
            names: vec!["示例".into()],
            tabs: vec![],
        });
        assert!(plan(&profiles, "手机打开示例", 0).is_err());
        assert!(plan(&profiles, "不要打开示例", 0).is_err());
    }
    #[test]
    fn draft_is_literal() {
        let plan = parse("电脑新建草稿「Hello，再打开时钟」").unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].mac.as_deref(), Some(r#"draft "Hello，再打开时钟""#));
        assert!(parse("电脑新建草稿「」").is_err());
        assert!(parse("电脑新建草稿「a」再手机打开秒表").is_err());
    }
    #[test]
    fn parallel_and_ordered() {
        let p = parse("电脑打开计算器，同时手机打开秒表，再打开应用商店，然后今天").unwrap();
        assert_eq!(p[0].mac.as_deref(), Some("calculator"));
        assert_eq!(p[0].phone, Some((0, Action::Tab(2))));
        assert_eq!(p[2].phone, Some((1, Action::Tab(0))));
        assert!(parse("手机打开时钟，同时电脑打开时钟").is_ok());
        assert!(
            parse("电脑打开计算器，再手机打开秒表").unwrap()[0]
                .phone
                .is_none()
        );
    }
    #[test]
    fn reject_wrong_device_before_dispatch() {
        for s in [
            "手机打开计算器",
            "电脑打开秒表",
            "手机打开闹钟同时打开秒表",
            "电脑打开访达再发送",
            "停止同时打开计算器",
            "打开计算器再停止",
            "不要打开计算器",
            "电脑打开计算器同时电脑打开访达",
            "再计算器",
            "",
        ] {
            assert!(parse(s).is_err(), "{s}")
        }
    }
}
