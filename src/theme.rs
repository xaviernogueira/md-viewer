//! base16/base24 schemes from tinted-theming (github.com/tinted-theming/schemes).
//! Drop *.yaml files (or the whole cloned repo) into ~/.config/mdv/themes/.
use std::path::{Path, PathBuf};

pub struct Theme {
    pub name: String,
    pub dark: bool,
    pub base: [String; 16], // "#rrggbb", base00..base0F
}

const MOCHA: &str = include_str!("../assets/themes/catppuccin-mocha.yaml");
const LATTE: &str = include_str!("../assets/themes/catppuccin-latte.yaml");

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"))
        .join("mdv")
}

/// Parses the scheme fields we need. Hand-rolled: the format is flat `key: "value"` lines,
/// nested under `palette:` in spec 0.11 and top-level in older files; both work here.
pub fn parse(src: &str) -> Option<Theme> {
    let mut t = Theme { name: String::new(), dark: true, base: Default::default() };
    for line in src.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = v.split(" #").next().unwrap().trim().trim_matches(['"', '\'']);
        match k.trim() {
            "name" | "scheme" => t.name = v.to_string(),
            "variant" => t.dark = v != "light",
            k if k.len() == 6 && k.starts_with("base") => {
                if let Ok(i) = usize::from_str_radix(&k[4..], 16)
                    && i < 16 {
                        t.base[i] = format!("#{}", v.trim_start_matches('#'));
                    }
            }
            _ => {}
        }
    }
    t.base.iter().all(|c| c.len() == 7 && c[1..].bytes().all(|b| b.is_ascii_hexdigit())).then_some(t)
}

/// Built-ins first, then every *.yaml/*.yml under the themes dir (recursive, sorted).
pub fn list() -> Vec<(String, Option<PathBuf>)> {
    let mut files = Vec::new();
    walk(&config_dir().join("themes"), &mut files, 4);
    files.sort();
    let mut v = vec![("catppuccin-mocha".to_string(), None), ("catppuccin-latte".to_string(), None)];
    v.extend(files.into_iter().map(|p| (p.file_stem().unwrap().to_string_lossy().into_owned(), Some(p))));
    v
}

/// Follows symlinks (a symlinked schemes checkout is normal); the depth limit stops link loops.
fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u8) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth > 0 {
                walk(&p, out, depth - 1);
            }
        } else if matches!(p.extension().and_then(|e| e.to_str()), Some("yaml" | "yml")) {
            out.push(p);
        }
    }
}

pub fn load(entry: &(String, Option<PathBuf>)) -> Option<Theme> {
    match &entry.1 {
        Some(p) => parse(&std::fs::read_to_string(p).ok()?),
        None if entry.0 == "catppuccin-latte" => parse(LATTE),
        None => parse(MOCHA),
    }
}

/// Unique id of a list entry: the file path, or the built-in's name. Stems collide (base16 vs base24).
pub fn key(entry: &(String, Option<PathBuf>)) -> String {
    entry.1.as_ref().map_or_else(|| entry.0.clone(), |p| p.to_string_lossy().into_owned())
}

/// One small file per setting in ~/.config/mdv/: `theme` (a `key`), `outline` (classes, e.g. "outline-right pinned").
pub fn setting(name: &str) -> Option<String> {
    Some(std::fs::read_to_string(config_dir().join(name)).ok()?.trim().to_string())
}

pub fn set_setting(name: &str, value: &str) {
    let d = config_dir();
    let _ = std::fs::create_dir_all(&d);
    let _ = std::fs::write(d.join(name), value);
}

/// The saved theme, loaded directly by key: no directory scan at startup.
pub fn startup() -> Theme {
    let k = setting("theme").unwrap_or_default();
    let entry = if k.starts_with('/') { (String::new(), Some(PathBuf::from(k))) } else { (k, None) };
    load(&entry).unwrap_or_else(|| parse(MOCHA).unwrap())
}

pub fn css(t: &Theme) -> String {
    let mut s = String::from(":root{");
    for (i, c) in t.base.iter().enumerate() {
        s += &format!("--b{i:02X}:{c};");
    }
    s += &format!("color-scheme:{};}}", if t.dark { "dark" } else { "light" });
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_builtins_and_legacy() {
        let m = super::parse(super::MOCHA).unwrap();
        assert_eq!(m.base[0], "#1e1e2e");
        assert!(m.dark);
        assert!(!super::parse(super::LATTE).unwrap().dark);
        let legacy: String = std::iter::once("scheme: \"Old\"\n".to_string())
            .chain((0..16).map(|i| format!("base{i:02X}: \"aabbcc\" # c\n")))
            .collect();
        let t = super::parse(&legacy).unwrap();
        assert_eq!((t.name.as_str(), t.base[15].as_str()), ("Old", "#aabbcc"));
        assert!(super::parse("name: x").is_none());
        assert!(super::parse(&legacy.replace("aabbcc", "aébcd")).is_none(), "non-hex must not reach rgb()");
    }
}
