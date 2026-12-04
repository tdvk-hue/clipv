use clipv_proto::search::fuzzy_token_score;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiCategory {
    All,
    Smileys,
    Gestures,
    Work,
    Symbols,
    Hearts,
}

impl EmojiCategory {
    pub const ALL: [EmojiCategory; 6] = [
        EmojiCategory::All,
        EmojiCategory::Smileys,
        EmojiCategory::Gestures,
        EmojiCategory::Work,
        EmojiCategory::Symbols,
        EmojiCategory::Hearts,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EmojiCategory::All => "All",
            EmojiCategory::Smileys => "Smileys",
            EmojiCategory::Gestures => "Hands",
            EmojiCategory::Work => "Work",
            EmojiCategory::Symbols => "Symbols",
            EmojiCategory::Hearts => "Hearts",
        }
    }
}

pub struct EmojiEntry {
    pub glyph: &'static str,
    pub name: &'static str,
    pub keywords: &'static str,
    pub category: EmojiCategory,
}

pub const ENTRIES: &[EmojiEntry] = &[
    // Smileys
    EmojiEntry { glyph: "😀", name: "Grinning Face", keywords: "smile happy grin", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😄", name: "Smiling Eyes", keywords: "happy smile laugh", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😁", name: "Beaming Face", keywords: "grin happy teeth", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😂", name: "Joy", keywords: "laugh lol tears funny", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🤣", name: "ROFL", keywords: "laugh funny floor", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😊", name: "Blush Smile", keywords: "warm friendly happy", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😉", name: "Wink", keywords: "wink playful", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😍", name: "Heart Eyes", keywords: "love adore crush", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🥰", name: "Smiling Hearts", keywords: "love warm cute", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😎", name: "Sunglasses", keywords: "cool epic chill", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🤩", name: "Star Struck", keywords: "wow amazing excited", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🤔", name: "Thinking", keywords: "hmm wonder think", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🤨", name: "Raised Eyebrow", keywords: "skeptic suspect hmm", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😐", name: "Neutral", keywords: "meh poker face", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😏", name: "Smirk", keywords: "smug sly", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🙄", name: "Eye Roll", keywords: "annoyed whatever", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😅", name: "Sweat Smile", keywords: "phew awkward relief", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😮", name: "Surprised", keywords: "wow oh shocked", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🤯", name: "Mind Blown", keywords: "boom wow crazy", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😴", name: "Sleeping", keywords: "tired sleep zzz", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "🥳", name: "Party", keywords: "celebrate birthday congrats", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😢", name: "Sad Tear", keywords: "cry sad", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😤", name: "Triumph", keywords: "mad hmph steam", category: EmojiCategory::Smileys },
    EmojiEntry { glyph: "😬", name: "Grimace", keywords: "oops awkward yikes", category: EmojiCategory::Smileys },
    // Gestures
    EmojiEntry { glyph: "👍", name: "Thumbs Up", keywords: "yes ok approve good like", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "👎", name: "Thumbs Down", keywords: "no dislike bad", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "👋", name: "Wave", keywords: "hello hi bye", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "👏", name: "Clap", keywords: "bravo applause congrats", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🙌", name: "Raised Hands", keywords: "yay celebrate hooray", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🙏", name: "Please / Thanks", keywords: "pray thank you", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🤝", name: "Handshake", keywords: "deal agree partner", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "👌", name: "OK Hand", keywords: "ok perfect nice", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "✌️", name: "Victory", keywords: "peace two", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🤞", name: "Crossed Fingers", keywords: "luck hope", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "💪", name: "Muscle", keywords: "strong power gym", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "👀", name: "Eyes", keywords: "look see watch", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🫡", name: "Salute", keywords: "respect aye", category: EmojiCategory::Gestures },
    EmojiEntry { glyph: "🫶", name: "Heart Hands", keywords: "love support", category: EmojiCategory::Gestures },
    // Work & Tech
    EmojiEntry { glyph: "🚀", name: "Rocket", keywords: "launch ship fast deploy", category: EmojiCategory::Work },
    EmojiEntry { glyph: "⚡", name: "Lightning", keywords: "fast zap power energy", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🔥", name: "Fire", keywords: "hot lit awesome", category: EmojiCategory::Work },
    EmojiEntry { glyph: "✨", name: "Sparkles", keywords: "new polish magic clean", category: EmojiCategory::Work },
    EmojiEntry { glyph: "💡", name: "Lightbulb", keywords: "idea tip smart", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🛠️", name: "Tools", keywords: "fix build config wrench", category: EmojiCategory::Work },
    EmojiEntry { glyph: "⚙️", name: "Gear", keywords: "settings config system", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🔒", name: "Lock", keywords: "secure private encrypt", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🔑", name: "Key", keywords: "password auth secret", category: EmojiCategory::Work },
    EmojiEntry { glyph: "📌", name: "Pushpin", keywords: "pin save bookmark", category: EmojiCategory::Work },
    EmojiEntry { glyph: "📋", name: "Clipboard", keywords: "copy paste list", category: EmojiCategory::Work },
    EmojiEntry { glyph: "📁", name: "Folder", keywords: "directory files", category: EmojiCategory::Work },
    EmojiEntry { glyph: "📄", name: "Document", keywords: "file page note", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🔍", name: "Search", keywords: "find magnifier", category: EmojiCategory::Work },
    EmojiEntry { glyph: "💻", name: "Laptop", keywords: "pc computer code", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🖥️", name: "Desktop", keywords: "monitor screen pc", category: EmojiCategory::Work },
    EmojiEntry { glyph: "📺", name: "TV", keywords: "cinema tv screen", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🎮", name: "Gamepad", keywords: "game steam play", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🐛", name: "Bug", keywords: "issue error fix", category: EmojiCategory::Work },
    EmojiEntry { glyph: "🦀", name: "Crab", keywords: "rust ferris", category: EmojiCategory::Work },
    EmojiEntry { glyph: "⚠️", name: "Warning", keywords: "alert caution", category: EmojiCategory::Work },
    EmojiEntry { glyph: "✅", name: "Check Mark", keywords: "done pass ok yes", category: EmojiCategory::Work },
    EmojiEntry { glyph: "❌", name: "Cross Mark", keywords: "no fail error wrong", category: EmojiCategory::Work },
    EmojiEntry { glyph: "⏳", name: "Hourglass", keywords: "wait loading time", category: EmojiCategory::Work },
    // Symbols & Typography
    EmojiEntry { glyph: "→", name: "Right Arrow", keywords: "arrow next right", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "←", name: "Left Arrow", keywords: "arrow back left", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "↑", name: "Up Arrow", keywords: "arrow up", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "↓", name: "Down Arrow", keywords: "arrow down", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "↔", name: "Left Right Arrow", keywords: "arrow sync both", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "✓", name: "Check", keywords: "tick check yes", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "✗", name: "Cross", keywords: "x no wrong", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "—", name: "Em Dash", keywords: "dash hyphen punctuation", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "•", name: "Bullet", keywords: "dot list bullet", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "·", name: "Middle Dot", keywords: "separator dot", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "…", name: "Ellipsis", keywords: "dots more", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "°", name: "Degree", keywords: "temp angle celsius", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "±", name: "Plus Minus", keywords: "math approx", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "≈", name: "Approximately", keywords: "math almost equal", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "≠", name: "Not Equal", keywords: "math diff", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "×", name: "Multiply", keywords: "times math", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "€", name: "Euro", keywords: "money currency eur", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "£", name: "Pound", keywords: "money currency gbp", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "¥", name: "Yen", keywords: "money currency jpy", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "©", name: "Copyright", keywords: "legal symbol", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "™", name: "Trademark", keywords: "tm symbol", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "⌘", name: "Command", keywords: "key shortcut mac", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "★", name: "Star Filled", keywords: "star favorite pin", category: EmojiCategory::Symbols },
    EmojiEntry { glyph: "☆", name: "Star Outline", keywords: "star", category: EmojiCategory::Symbols },
    // Hearts & Misc
    EmojiEntry { glyph: "❤️", name: "Red Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🧡", name: "Orange Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "💛", name: "Yellow Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "💚", name: "Green Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "💙", name: "Blue Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "💜", name: "Purple Heart", keywords: "love heart", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🎉", name: "Tada", keywords: "party celebrate confetti", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🏆", name: "Trophy", keywords: "win award first", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "☕", name: "Coffee", keywords: "drink break morning", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🍕", name: "Pizza", keywords: "food slice", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🍺", name: "Beer", keywords: "drink cheers", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🎵", name: "Music", keywords: "note song audio", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "📸", name: "Camera", keywords: "photo picture", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🎬", name: "Clapper", keywords: "movie cinema film", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🏠", name: "Home", keywords: "house stue", category: EmojiCategory::Hearts },
    EmojiEntry { glyph: "🌟", name: "Glowing Star", keywords: "star shine", category: EmojiCategory::Hearts },
];

pub fn filter_entries(query: &str, cat: EmojiCategory) -> Vec<&'static EmojiEntry> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|s| s.to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut scored: Vec<(i32, usize, &'static EmojiEntry)> = ENTRIES
        .iter()
        .enumerate()
        .filter(|(_, e)| cat == EmojiCategory::All || e.category == cat)
        .filter_map(|(idx, e)| {
            if tokens.is_empty() {
                return Some((0, idx, e));
            }
            let hay = format!("{} {} {}", e.name.to_lowercase(), e.keywords, e.glyph);
            let mut total = 0;
            for tok in &tokens {
                total += fuzzy_token_score(&hay, tok)?;
            }
            Some((total, idx, e))
        })
        .collect();
    if !tokens.is_empty() {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    scored.into_iter().map(|x| x.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_emoji_and_symbols() {
        let rust = filter_entries("rust", EmojiCategory::All);
        assert!(rust.iter().any(|e| e.glyph == "🦀"));

        let typo = filter_entries("rokket", EmojiCategory::All);
        assert!(typo.iter().any(|e| e.glyph == "🚀"));

        let arrows = filter_entries("arrow", EmojiCategory::Symbols);
        assert!(arrows.iter().any(|e| e.glyph == "→"));
        assert!(!arrows.iter().any(|e| e.glyph == "😀"));
    }
}
