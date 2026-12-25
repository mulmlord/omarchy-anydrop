//! Optional settings: `key = value` lines in ~/.config/anydrop/config.

#[derive(Debug, Clone, PartialEq)]
pub struct Conf {
    /// Offer a small drag handle after a file name was selected in a terminal.
    pub chip: bool,
    /// Offer the shelf at the outer screen edges during a drag.
    pub shelf: bool,
    /// Lists the files of the terminal under the pointer.
    pub pick: Option<String>,
}

const PICK: &str = "SUPER + ALT + V";

impl Conf {
    pub fn load() -> Conf {
        let home = std::env::var("HOME").unwrap_or_default();
        let dir = std::env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| format!("{home}/.config"));
        Conf::parse(&std::fs::read_to_string(format!("{dir}/anydrop/config")).unwrap_or_default())
    }

    fn parse(text: &str) -> Conf {
        let get = |key: &str| {
            text.lines().filter_map(|l| l.split('#').next()?.split_once('=')).filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim()).last()
        };
        let off = |v: &str| matches!(v.to_ascii_lowercase().as_str(), "false" | "off" | "no" | "none" | "0" | "");
        let on = |key: &str| !get(key).is_some_and(off);
        let pick = get("pick").unwrap_or(PICK).trim_matches(['"', '\'']).trim();
        Conf { chip: on("chip"), shelf: on("shelf"), pick: (!off(pick)).then(|| pick.to_owned()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_on() {
        let c = Conf::parse("# chip = off\nshelf = off # too much\n");
        assert!(c.chip && !c.shelf);
        assert_eq!(c.pick.as_deref(), Some(PICK));
    }
    #[test]
    fn the_key() {
        assert_eq!(Conf::parse("pick = SUPER + F9").pick.as_deref(), Some("SUPER + F9"));
        assert_eq!(Conf::parse("pick = off").pick, None);
        assert_eq!(Conf::parse("pick = \"SUPER + F9\"").pick.as_deref(), Some("SUPER + F9"));
        assert_eq!(Conf::parse("pick = Off").pick, None);
    }
}
