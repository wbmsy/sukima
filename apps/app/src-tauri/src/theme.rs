//! The app's look (a color theme), chosen per device. The colors are in
//! `app.css`; this keeps the list and the choice.

use serde::Serialize;
use sukima_store::Store;

use crate::AppError;

/// `local_state` key (per device, never synced).
const KEY: &str = "ui_theme";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Theme {
    /// `data-theme` in the page.
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
}

pub const THEMES: &[Theme] = &[
    Theme {
        id: "standard",
        name: "標準",
        note: "白地に青。いつもの見た目",
    },
    Theme {
        id: "kinari",
        name: "生成り",
        note: "和紙のような生成り色に藍。見出しは明朝",
    },
    Theme {
        id: "matcha",
        name: "抹茶",
        note: "抹茶と白茶。落ち着いた緑",
    },
    Theme {
        id: "sakura",
        name: "桜鼠",
        note: "灰みの桜色に青磁",
    },
    Theme {
        id: "ai",
        name: "藍",
        note: "藍染めの深い青と白",
    },
    Theme {
        id: "kusumi",
        name: "くすみ",
        note: "グレージュにくすんだ青と緑",
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThemeView {
    pub current: &'static str,
    pub themes: &'static [Theme],
}

pub fn view(store: &Store) -> Result<ThemeView, AppError> {
    let saved = store.local_value(KEY)?;
    let current = THEMES
        .iter()
        .find(|t| Some(t.id) == saved.as_deref())
        .unwrap_or(&THEMES[0]);
    Ok(ThemeView {
        current: current.id,
        themes: THEMES,
    })
}

pub fn set(store: &mut Store, id: &str) -> Result<ThemeView, AppError> {
    if !THEMES.iter().any(|t| t.id == id) {
        return Err(AppError::new(format!("「{id}」というテーマはありません")));
    }
    store.set_local_value(KEY, id)?;
    view(store)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_choice_is_kept() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(view(&store).unwrap().current, "standard");
        assert_eq!(set(&mut store, "kinari").unwrap().current, "kinari");
        assert_eq!(view(&store).unwrap().current, "kinari");
        assert!(set(&mut store, "neon").is_err());
        assert_eq!(view(&store).unwrap().current, "kinari");
    }
}
