//! Colours of the current Omarchy theme, read again every time something is shown.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgb(pub f64, pub f64, pub f64);

#[derive(Debug, Clone)]
pub struct Theme {
    pub bg: Rgb,
    pub raised: Rgb,
    pub fg: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub good: Rgb,
    pub bad: Rgb,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme::parse("")
    }
}

impl Theme {
    pub fn load() -> Theme {
        let home = std::env::var("HOME").unwrap_or_default();
        let state = std::env::var("XDG_STATE_HOME").unwrap_or_else(|_| format!("{home}/.local/state"));
        let read = |p: String| std::fs::read_to_string(p).ok();
        let text = read(format!("{state}/omarchy/current/theme/colors.toml"))
            .or_else(|| read(format!("{home}/.config/omarchy/current/theme/colors.toml")));
        Theme::parse(&text.unwrap_or_default())
    }

    fn parse(text: &str) -> Theme {
        let get = |keys: &[&str], default: &str| {
            keys.iter()
                .find_map(|k| {
                    text.lines().find_map(|l| {
                        let (name, v) = l.split_once('=')?;
                        (name.trim() == *k).then(|| hex(v.trim().trim_matches(['"', '\''])))?
                    })
                })
                .unwrap_or_else(|| hex(default).unwrap())
        };
        Theme {
            bg: get(&["background"], "#1f1e1d"),
            raised: get(&["lighter_background", "selection", "color0"], "#2b2a28"),
            fg: get(&["foreground"], "#faf9f5"),
            dim: get(&["dark_foreground", "muted", "color8"], "#b0aea5"),
            accent: get(&["accent", "blue", "color4"], "#6a9bcc"),
            good: get(&["green", "color2"], "#8faa6e"),
            bad: get(&["red", "color1"], "#e0685a"),
        }
    }
}

fn hex(s: &str) -> Option<Rgb> {
    let s = s.strip_prefix('#')?;
    let n = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    let c = |shift: u32| (n >> shift & 255) as f64 / 255.0;
    Some(Rgb(c(16), c(8), c(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_colours_and_falls_back() {
        let t = Theme::parse("mode = \"dark\"\naccent = \"#ff0000\"\nbackground = \"#00ff00\"\nred = \"nonsense\"\n");
        assert_eq!(t.accent, Rgb(1.0, 0.0, 0.0));
        assert_eq!(t.bg, Rgb(0.0, 1.0, 0.0));
        assert_eq!(t.bad, hex("#e0685a").unwrap());
    }
}
