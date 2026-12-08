//! Classic menu bar. Item ids are the same command strings app.js sends over IPC.
use muda::accelerator::Accelerator;
use crate::theme;
use muda::{CheckMenuItem, Menu, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu};
use std::path::PathBuf;

fn item(id: &str, label: &str, accel: Option<&str>) -> MenuItem {
    MenuItem::with_id(id, label, true, accel.map(|a| a.parse::<Accelerator>().expect("accelerator")))
}

pub fn build() -> (Menu, ThemeMenu) {
    let sep = PredefinedMenuItem::separator;
    let file = Submenu::with_items(
        "&File",
        true,
        &[
            &item("open", "&Open…", Some("Ctrl+O")),
            &item("reload", "&Reload", Some("Ctrl+R")),
            &sep(),
            &item("quit", "&Close Window", Some("Ctrl+W")),
        ],
    )
    .unwrap();
    let view = Submenu::with_items(
        "&View",
        true,
        &[
            &item("back", "&Back", Some("Alt+Left")),
            &item("forward", "&Forward", Some("Alt+Right")),
            &sep(),
            &item("zoom+", "Zoom &In", Some("Ctrl+Equal")),
            &item("zoom-", "Zoom &Out", Some("Ctrl+Minus")),
            &item("zoom0", "&Actual Size", Some("Ctrl+Digit0")),
            &sep(),
            &item("outline:pin", "&Pin Outline   (o)", None),
            &item("outline:side", "Outline on Other &Side", None),
        ],
    )
    .unwrap();
    let themes = ThemeMenu::new();
    let menu = Menu::with_items(&[&file, &view, &themes.root]).unwrap();
    (menu, themes)
}

/// Theme menu, bookmark style: favourites as a checklist on top, everything else one level deeper.
/// Item ids: `fav:<i>` / `theme:<i>` (index into theme::list()), plus fixed commands.
pub struct ThemeMenu {
    root: Submenu,
    all: Submenu,
    fav_toggle: MenuItem,
    checks: Vec<(String, CheckMenuItem)>, // (theme key, item); favourites and the full list
    n_favs: usize,
}

impl ThemeMenu {
    fn new() -> Self {
        let all = Submenu::new("&All Themes", true);
        let fav_toggle = item("fav", "★ Add to &Favorites", None);
        let root = Submenu::with_items(
            "&Theme",
            true,
            &[
                &PredefinedMenuItem::separator(),
                &fav_toggle,
                &all,
                &PredefinedMenuItem::separator(),
                &item("import", "&Import Theme Files…", None),
                &item("themes-dir", "Open Themes &Folder", None),
            ],
        )
        .unwrap();
        ThemeMenu { root, all, fav_toggle, checks: Vec::new(), n_favs: 0 }
    }

    /// (Re)build All Themes: one submenu per folder (Built-in, base16, base24, …).
    pub fn fill_all(&mut self, list: &[(String, Option<PathBuf>)], current: &str) {
        while self.all.remove_at(0).is_some() {}
        self.checks.clear(); // callers always follow with set_favorites, which re-adds favourite items
        let mut groups: Vec<(String, Submenu)> = Vec::new();
        for (i, entry) in list.iter().enumerate() {
            let group = match entry.1.as_ref().and_then(|p| p.parent()?.file_name()) {
                Some(g) if g != "themes" => g.to_string_lossy().into_owned(),
                Some(_) => "Custom".into(),
                None => "Built-in".into(),
            };
            if groups.last().is_none_or(|(g, _)| *g != group) {
                groups.push((group.clone(), Submenu::new(&group, true)));
            }
            let key = theme::key(entry);
            // `&&` keeps a literal ampersand; muda treats single `&` as a mnemonic marker.
            let c = CheckMenuItem::with_id(format!("theme:{i}"), entry.0.replace('&', "&&"), true, key == current, None);
            let _ = groups.last().unwrap().1.append(&c);
            self.checks.push((key, c));
        }
        for (_, sub) in &groups {
            let _ = self.all.append(sub);
        }
    }

    /// favs: (index into list, key, display name).
    pub fn set_favorites(&mut self, favs: &[(usize, String, String)], current: &str) {
        for _ in 0..self.n_favs {
            if let Some(MenuItemKind::Check(c)) = self.root.remove_at(0) {
                self.checks.retain(|(_, x)| x.id() != c.id());
            }
        }
        for (pos, (i, key, name)) in favs.iter().enumerate() {
            let c = CheckMenuItem::with_id(format!("fav:{i}"), name.replace('&', "&&"), true, key == current, None);
            let _ = self.root.insert(&c, pos);
            self.checks.push((key.clone(), c));
        }
        self.n_favs = favs.len();
    }

    /// Tick exactly the current theme (GTK toggles items on click, so this also re-ticks a clicked current one).
    pub fn check(&self, current: &str, is_fav: bool) {
        for (k, c) in &self.checks {
            if (k == current) != c.is_checked() {
                c.set_checked(k == current);
            }
        }
        self.fav_toggle.set_text(if is_fav { "☆ Remove from &Favorites" } else { "★ Add to &Favorites" });
    }
}
