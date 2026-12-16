use crate::intent::{Action, Profile};
use anyhow::{Context, Result, ensure};
#[derive(Debug, Default)]
pub struct Stage {
    pub mac: Option<String>,
    pub phone: Option<(usize, Action)>,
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
    let phrase = text
        .to_lowercase()
        .replace(['，', '。', '、', ',', '！', '!', '?', '？', ' ', '\n'], "")
        .replace("然後", "再")
        .replace("然后", "再")
        .replace("接着", "再")
        .replace("並且", "同时")
        .replace("同時", "同时");
    let mut index = initial;
    let mut stages = vec![];
    for group in phrase.split('再') {
        let mut stage = Stage::default();
        for piece in group.split("同时") {
            let mut s = piece;
            for pre in ["请", "帮我", "在"] {
                s = s.strip_prefix(pre).unwrap_or(s)
            }
            let mac = ["电脑", "電腦", "mac"]
                .iter()
                .find_map(|p| s.strip_prefix(p));
            let phone = ["手机", "手機", "iphone"]
                .iter()
                .find_map(|p| s.strip_prefix(p));
            let part = mac.or(phone).unwrap_or(s);
            let name = part
                .strip_prefix("打开")
                .or_else(|| part.strip_prefix("打開"))
                .or_else(|| part.strip_prefix("open"))
                .unwrap_or(part);
            let cmd = match name {
                "计算器" | "計算機" | "calculator" => Some("calculator"),
                "访达" | "finder" => Some("finder"),
                "浏览器" | "safari" => Some("safari"),
                "谷歌浏览器" | "chrome" => Some("chrome"),
                "文本编辑" | "textedit" => Some("textedit"),
                "下载文件夹" | "下载目录" | "downloads" => Some("downloads"),
                "当前应用" | "前台应用" | "front" => Some("front"),
                "隐藏计算器" => Some("hideCalculator"),
                "时钟" | "時鐘" | "clock" if mac.is_some() => Some("clock"),
                "应用商店" | "appstore" if mac.is_some() => Some("store"),
                _ => None,
            };
            if phone.is_none()
                && let Some(op) = cmd
            {
                ensure!(stage.mac.is_none(), "同一台电脑的操作请用「再」连接");
                stage.mac = Some(op.to_owned());
            } else {
                ensure!(mac.is_none() && stage.phone.is_none(), "设备或指令不明确");
                let (i, action) = crate::intent::plan(profiles, part, index)?
                    .pop()
                    .context("指令为空")?;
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
