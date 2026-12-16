// Vision returns [text, x, y] rows in thousandths of the phone viewport.
// A moving picture alone says nothing about whether a swipe changed items.
use serde_json::Value;

struct Card<'a> {
    bundle: &'a str,
    nav: Vec<(u64, String)>,
    counts: Vec<(u64, String)>,
    author: Option<String>,
    captions: Vec<String>,
}

fn card(screen: &Value) -> Option<Card<'_>> {
    if screen["verified"] != true {
        return None;
    }
    let bundle = screen["bundle"].as_str().filter(|s| !s.is_empty())?;
    let (mut nav, mut counts, mut author, mut captions) = (vec![], vec![], None, vec![]);
    for row in screen["ocr"].as_array()? {
        let (s, x, y) = (row[0].as_str()?.trim(), row[1].as_u64()?, row[2].as_u64()?);
        let text = s
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        if text.is_empty() {
            continue;
        }
        match (x, y) {
            (0..=1000, 912..=980) => nav.push((x, text)),
            (880..=985, 390..=865)
                if text.starts_with(|c: char| c.is_ascii_digit())
                    && s.chars()
                        .all(|c| c.is_ascii_digit() || ".,万萬亿億kKmMbB".contains(c)) =>
            {
                counts.push((y, text))
            }
            (0..=510, 610..=905) if s.starts_with(['@', '＠']) => {
                // A frame with two visible authors may still be mid-transition.
                if author.replace(text).is_some() {
                    return None;
                }
            }
            (0..=750, 695..=905) if text.chars().count() >= 4 => captions.push(text),
            _ => (),
        }
    }
    let spread = |v: &[(u64, String)], gap| {
        v.iter()
            .any(|(a, _)| v.iter().any(|(b, _)| a.abs_diff(*b) >= gap))
    };
    if !spread(&nav, 350)
        || counts.is_empty()
        || captions.is_empty()
        || (author.is_none() && (!spread(&counts, 55) || captions.len() < 2))
    {
        return None;
    }
    counts.sort_unstable_by_key(|row| row.0);
    Some(Card {
        bundle,
        nav,
        counts,
        author,
        captions,
    })
}

pub fn feed(screen: &Value) -> bool {
    card(screen).is_some()
}

pub fn changed(before: &Value, after: &Value) -> bool {
    match (before.get("seq"), after.get("seq")) {
        (None, None) => (),
        (Some(a), Some(b)) if matches!((a.as_u64(),b.as_u64()), (Some(x),Some(y)) if y>x) => (),
        _ => return false,
    }
    let (Some(a), Some(b)) = (card(before), card(after)) else {
        return false;
    };
    if a.bundle != b.bundle || (a.author.is_some() && a.author == b.author) {
        return false;
    }
    let common_nav = a
        .nav
        .iter()
        .filter(|(x, label)| b.nav.iter().any(|(u, s)| x.abs_diff(*u) < 25 && label == s))
        .count();
    // One fluctuating like count amid otherwise unchanged controls is weak
    // evidence. Only compare pairs sharing a control position.
    let mut matches = 0;
    let mut votes = 0;
    for (y, count) in &a.counts {
        if let Some((_, other)) = b.counts.iter().find(|(v, _)| y.abs_diff(*v) < 22) {
            matches += 1;
            votes += if count == other { -1 } else { 1 };
        }
    }
    let caption_retained = a.captions.iter().any(|old| {
        b.captions
            .iter()
            .any(|new| old.contains(new) || new.contains(old))
    });
    // A card with a sound row can shift the entire rail. Accept a translated
    // rail only when at least three ordered controls move together, all of
    // their values change, and none of the old values survive in another row.
    let translated = || {
        if a.counts.len() < 3 || a.counts.len() != b.counts.len() {
            return false;
        }
        let offset = b.counts[0].0 as i64 - a.counts[0].0 as i64;
        (22..=65).contains(&offset.abs())
            && a.counts.iter().zip(&b.counts).all(|((y, count), (v, _))| {
                (*v as i64 - *y as i64 - offset).abs() <= 8
                    && !b.counts.iter().any(|(_, new)| new == count)
            })
    };
    // One incidental cross-row match cannot anchor a dense rail.
    let aligned = matches >= a.counts.len().min(b.counts.len()).div_ceil(2) && votes > 0;
    common_nav >= 2 && !caption_retained && (aligned || translated())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({"verified":true,"bundle":"example.feed","seq":1,"ocr":[
            ["Friends",295,932],["Inbox",697,932],["Me",901,932],
            ["13.1万",923,515],["4047",926,595],["2.2万",927,677],["7.1万",924,763],
            ["@river",112,741],["A boat on the river",345,781],["#river",380,804]
        ]})
    }

    #[test]
    fn shifted_rail_requires_consistent_geometry_and_new_values() {
        let old = sample();
        let mut new = sample();
        new["seq"] = json!(2);
        new["ocr"][7][0] = json!("@hill");
        new["ocr"][8][0] = json!("A walk among trees");
        new["ocr"][9][0] = json!("#forest");
        for (i, y) in [562, 643, 724, 810].into_iter().enumerate() {
            new["ocr"][i + 3][2] = json!(y);
        }
        assert!(!changed(&old, &new));
        for i in 3..7 {
            new["ocr"][i][0] = json!((i * 100).to_string());
        }
        assert!(changed(&old, &new));
        new["ocr"][4][2] = json!(660);
        assert!(!changed(&old, &new));
        new["ocr"][4][2] = json!(643);
        new["ocr"][4][0] = old["ocr"][5][0].clone();
        assert!(!changed(&old, &new));
    }

    #[test]
    fn sparse_counts_and_missing_author() {
        let old = sample();
        let mut new = json!({"verified":true,"bundle":"example.feed","seq":2,"ocr":[
            ["Friends",295,932],["Inbox",697,932],["Me",901,932],
            ["10",926,676],["@earth",112,770],["Around the world",386,810],["#travel",491,831]
        ]});
        assert!(feed(&new) && changed(&old, &new));
        new["ocr"][4] = json!(["2", 932, 515]);
        assert!(feed(&new) && changed(&old, &new));
        assert!(!changed(&new, &old));
        new["bundle"] = json!("other.feed");
        assert!(!changed(&old, &new));
    }

    #[test]
    fn animation_counter_drift_and_partial_sheets_are_not_proof() {
        let old = sample();
        let mut now = old.clone();
        now["seq"] = json!(2);
        now["ocr"][3][0] = json!("13.2万");
        now["ocr"][8][0] = json!("Animated subtitle");
        assert!(!changed(&old, &now));
        now["ocr"][7][0] = json!("@other");
        now["ocr"][4][0] = json!("106");
        now["ocr"][5][0] = json!("3210");
        assert!(!changed(&old, &now)); // One caption still matches.
        now["ocr"][9][0] = json!("Foreign landscape");
        assert!(changed(&old, &now));
        now["ocr"][4][0] = json!("4047");
        now["ocr"][5][0] = json!("2.2万");
        assert!(!changed(&old, &now)); // Only one counter changed.
        now["ocr"].as_array_mut().unwrap().drain(0..3);
        assert!(!feed(&now));
        assert!(!feed(
            &json!({"bundle":"example.feed","verified":true,"ocr":[null]})
        ));
    }
}
