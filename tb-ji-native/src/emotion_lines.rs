use crate::emotion::{Cue, Mood, Zone};

/// Picks a line from the matching group using a normalized `0..=1` draw.
pub(super) fn line(mood: Mood, cue: Cue, roll: f64) -> &'static str {
    let lines: &[&str] = match (cue, mood) {
        (Cue::Pet, _) => &["嗯，舒服多了。", "这样摸就好。", "再摸一小会儿。"],
        (Cue::Drag, _) => &["别老拖我嘛。", "让我站稳一下。", "我想自己待会儿。"],
        (Cue::Tap(Zone::Head), Mood::Happy) => &[
            "嘿嘿，摸到头啦。",
            "轻一点，头发要乱啦。",
            "头顶也喜欢被夸。",
        ],
        (Cue::Tap(Zone::Body), Mood::Happy) => &["哈哈，好痒。", "是来抱我的吗？", "被你戳到啦。"],
        (Cue::Tap(Zone::Feet), Mood::Happy) => {
            &["脚底好痒呀。", "看，我站得可稳啦。", "差点就跳起来啦。"]
        }
        (Cue::Tap(_), Mood::Shy) => &["别盯着我看呀。", "我脸有点烫。", "让我缓一下嘛。"],
        (Cue::Tap(_), Mood::Angry) => &["哼，先别碰我。", "让我静一会儿。", "别再戳啦。"],
        (Cue::Tap(_), Mood::Normal) => &["嗯？我在呢。", "怎么啦？", "找我有事吗？"],
    };
    lines[((roll * lines.len() as f64) as usize).min(lines.len() - 1)]
}

/// Marks preferred default autonomous actions without excluding any candidates.
pub(super) fn affinity(mood: Mood, id: &str) -> bool {
    match mood {
        Mood::Normal => false,
        Mood::Happy => matches!(id, "blink_smile" | "march" | "bubbles"),
        Mood::Shy => id == "daydream",
        Mood::Angry => id == "stretch",
    }
}
