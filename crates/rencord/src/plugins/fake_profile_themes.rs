//! Port of Vencord's FakeProfileThemes: a profile's two theme colours without
//! Nitro. They travel at the end of the bio in characters nobody sees, in the
//! form Vencord's plugin reads and writes: `[#primary,#accent]` in
//! hexadecimal, each letter moved to Unicode's invisible tag characters.

use crate::{Category, Plugin, PluginMeta, SettingDef};

pub const ID: &str = "FakeProfileThemes";
pub const NITRO_FIRST: &str = "nitroFirst";

/// From a letter to its invisible twin.
const HIDDEN: u32 = 0xE0000;

pub struct FakeProfileThemes;

impl Plugin for FakeProfileThemes {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID,
            name: ID,
            description: "Profile colours without Nitro: Settings → Profiles hides them in your bio, and you see everyone else's. Only people with this plugin, or Vencord's, see them.",
            authors: &["RustCord", "Qssaf"],
            vencord_equivalent: Some(ID),
            default_enabled: false,
            category: Category::Appearance,
        }
    }

    fn settings(&self) -> Vec<SettingDef> {
        vec![SettingDef::bool(NITRO_FIRST, "Nitro colours first", "When a profile has both, its Nitro colours show instead of the hidden ones.", true)]
    }
}

/// The invisible words for a theme, to end a bio with.
pub fn hide([primary, accent]: [u32; 2]) -> String {
    format!("[#{:x},#{:x}]", primary & 0xFF_FFFF, accent & 0xFF_FFFF).chars().filter_map(|c| char::from_u32(c as u32 + HIDDEN)).collect()
}

/// A bio without its hidden theme, and that theme.
pub fn split(bio: &str) -> (String, Option<[u32; 2]>) {
    let seen = |c: char| (c as u32).checked_sub(HIDDEN).filter(|c| (0x20..0x7F).contains(c)).and_then(char::from_u32);
    let open = char::from_u32(HIDDEN + u32::from(b'[')).unwrap_or_default();
    // (Flags such as England's are spelt in the same characters: only what
    // reads as two colours is taken out.)
    for (at, _) in bio.match_indices(open) {
        let words: String = bio[at..].chars().map_while(seen).collect();
        let Some(end) = words.find(']') else { continue };
        let colour = |s: &str| s.strip_prefix('#').filter(|h| (1..=6).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u32::from_str_radix(h, 16).ok());
        let Some([Some(a), Some(b)]) = words[1..end].split_once(',').map(|(a, b)| [colour(a), colour(b)]) else { continue };
        let after: String = bio[at..].chars().skip(end + 1).collect();
        return (format!("{}{after}", &bio[..at]), Some([a, b]));
    }
    (bio.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_comes_back_out_of_a_bio() {
        let bio = format!("I like crabs 🦀{}", hide([0x5865F2, 0x00000A]));
        assert_eq!(split(&bio), ("I like crabs 🦀".into(), Some([0x5865F2, 0x00000A])));
        assert_eq!(split(&format!("a{}b", hide([1, 2]))), ("ab".into(), Some([1, 2])), "in the middle too");
    }

    /// `[#5865f2,#a]` as Vencord writes it.
    #[test]
    fn it_is_written_as_vencord_writes_it() {
        let hidden = hide([0x5865F2, 0xA]);
        assert_eq!(hidden.chars().map(|c| c as u32 - 0xE0000).collect::<Vec<_>>(), b"[#5865f2,#a]".iter().map(|b| u32::from(*b)).collect::<Vec<_>>());
        assert!(hidden.chars().all(|c| c as u32 > 0xE0000));
    }

    #[test]
    fn other_bios_are_left_alone() {
        let england = "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
        let odd: String = "[#zz,#1]".chars().filter_map(|c| char::from_u32(c as u32 + HIDDEN)).collect();
        for bio in ["", "[#ff0000,#00ff00]", england, odd.as_str(), "\u{E005B}"] {
            assert_eq!(split(bio), (bio.to_string(), None));
        }
        assert_eq!(split(&format!("{england}{}", hide([1, 2]))), (england.to_string(), Some([1, 2])));
        assert_eq!(split(&format!("{odd}{}", hide([1, 2]))), (odd.clone(), Some([1, 2])), "a broken one before it");
    }
}
