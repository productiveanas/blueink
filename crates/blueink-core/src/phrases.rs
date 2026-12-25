use rand_core::{OsRng, RngCore};

/// Friendly everyday 1-word phrases used for mDNS `.local` local Wi-Fi naming.
/// Zero ports, zero IP addresses — guests simply type `<phrase>.local` or just `<phrase>`.
pub const LOCAL_PHRASES: &[&str] = &[
    "imonline",
    "connectwithme",
    "senditover",
    "readytopair",
    "dropitnow",
    "grabthis",
    "sharehere",
    "openfast",
    "linkupnow",
    "filesready",
    "beamitover",
    "catchthis",
    "nearbydrop",
    "syncwithme",
    "passithere",
    "quickbeam",
];

/// Paired nouns appended to local phrases for opt-in "Anywhere Mode" blind-relay rooms.
/// Two-word rooms prevent collisions and guessing on public networks (`imonline-mango`).
pub const ANYWHERE_NOUNS: &[&str] = &[
    "mango", "cobalt", "cedar", "amber", "harbor", "river", "coral", "linen",
    "maple", "spruce", "prism", "quartz", "comet", "meadow", "breeze", "silver",
    "falcon", "summit", "canyon", "orbit", "pebble", "willow", "clover", "beacon",
];

/// Generates a random everyday 1-word local phrase (e.g., `"imonline"`).
pub fn random_local_phrase() -> String {
    let idx = (OsRng.next_u32() as usize) % LOCAL_PHRASES.len();
    LOCAL_PHRASES[idx].to_string()
}

/// Picks the next distinct local phrase after `current` so 1-click Shuffle always changes visibly.
pub fn shuffle_local_phrase(current: &str) -> String {
    let cur = sanitize_local_phrase(current);
    let mut candidate = random_local_phrase();
    if candidate == cur && LOCAL_PHRASES.len() > 1 {
        let pos = LOCAL_PHRASES.iter().position(|p| *p == cur).unwrap_or(0);
        candidate = LOCAL_PHRASES[(pos + 1) % LOCAL_PHRASES.len()].to_string();
    }
    candidate
}

/// Generates a 2-word Anywhere/Relay room phrase (e.g., `"ready-cobalt"` or `"imonline-mango"`).
pub fn random_anywhere_phrase() -> String {
    let a = LOCAL_PHRASES[(OsRng.next_u32() as usize) % LOCAL_PHRASES.len()];
    let b = ANYWHERE_NOUNS[(OsRng.next_u32() as usize) % ANYWHERE_NOUNS.len()];
    format!("{}-{}", a, b)
}

/// Shuffles the 2-word Anywhere phrase guaranteeing a different value from `current`.
pub fn shuffle_anywhere_phrase(current: &str) -> String {
    let cur = sanitize_anywhere_phrase(current);
    for _ in 0..8 {
        let next = random_anywhere_phrase();
        if next != cur {
            return next;
        }
    }
    let b = ANYWHERE_NOUNS[(OsRng.next_u32() as usize) % ANYWHERE_NOUNS.len()];
    format!("ready-{}", b)
}

/// Sanitizes user input into a valid RFC 6762 mDNS hostname label (`a-z0-9-`, 3–32 chars).
/// Strips accidental `http://`, `https://`, trailing `.local`, and port suffixes.
pub fn sanitize_local_phrase(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    for prefix in ["https://", "http://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
        }
    }
    if let Some((host, _)) = s.split_once('/') {
        s = host.to_string();
    }
    if let Some((host, _)) = s.split_once(':') {
        s = host.to_string();
    }
    if let Some(stem) = s.strip_suffix(".local.") {
        s = stem.to_string();
    } else if let Some(stem) = s.strip_suffix(".local") {
        s = stem.to_string();
    }

    let mut out = String::with_capacity(s.len().min(32));
    let mut last_dash = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() < 3 {
        random_local_phrase()
    } else {
        out
    }
}

/// Sanitizes an Anywhere/Relay 2-word phrase (`a-z0-9-`, 3–48 chars).
pub fn sanitize_anywhere_phrase(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(48));
    let mut last_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            last_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.len() < 3 {
        random_anywhere_phrase()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_urls_and_local_suffixes() {
        assert_eq!(sanitize_local_phrase("http://ImOnline.local:4310/"), "imonline");
        assert_eq!(sanitize_local_phrase("  Ready To Pair! "), "ready-to-pair");
        assert_eq!(sanitize_local_phrase("senditover.local."), "senditover");
        assert!(sanitize_local_phrase("x").len() >= 3);
    }

    #[test]
    fn shuffle_always_changes_phrase() {
        let first = "imonline";
        let next = shuffle_local_phrase(first);
        assert_ne!(next, first);
        assert!(LOCAL_PHRASES.contains(&next.as_str()));

        let aw1 = random_anywhere_phrase();
        assert!(aw1.contains('-'));
        let aw2 = shuffle_anywhere_phrase(&aw1);
        assert_ne!(aw1, aw2);
    }
}
