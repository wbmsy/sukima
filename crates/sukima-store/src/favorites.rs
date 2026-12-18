//! Task favorites ("よく使う"): titles entered by hand, with the estimate,
//! place, energy and priority to fill in. Kept per device, never synced.

use serde::{Deserialize, Serialize};
use sukima_core::{Energy, Place, Priority};

use crate::codec::{energy_from, energy_to, place_from, place_to, priority_from};
use crate::edit::rejected;
use crate::{Result, Store};

/// At most this many favorites.
pub const MAX_FAVORITES: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFavorite {
    pub title: String,
    pub estimate_min: u32,
    pub place: Place,
    pub energy: Energy,
    pub priority: Priority,
}

impl Store {
    /// The favorites, in the order they were added.
    pub fn task_favorites(&self) -> Result<Vec<TaskFavorite>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT title, estimate_min, place, energy, priority
             FROM task_favorites ORDER BY position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, u8>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (title, estimate_min, place, energy, priority) = row?;
            Ok(TaskFavorite {
                title,
                estimate_min,
                place: place_from(&place)?,
                energy: energy_from(&energy)?,
                priority: priority_from(priority)?,
            })
        })
        .collect()
    }

    /// Adds a favorite at the end; one with the same title is replaced
    /// (keeping its place in the list). Returns the list.
    pub fn add_task_favorite(&mut self, favorite: &TaskFavorite) -> Result<Vec<TaskFavorite>> {
        let title = favorite.title.trim();
        if title.is_empty() {
            return Err(rejected("タイトルを入力してから登録してください"));
        }
        if !(1..=24 * 60).contains(&favorite.estimate_min) {
            return Err(rejected("所要時間は1〜1440分にしてください"));
        }
        let list = self.task_favorites()?;
        if list.len() >= MAX_FAVORITES && !list.iter().any(|f| f.title == title) {
            return Err(rejected(format!(
                "よく使うリストは{MAX_FAVORITES}件までです。使わないものを外してください"
            )));
        }
        self.conn.execute(
            "INSERT INTO task_favorites (title, position, estimate_min, place, energy, priority)
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM task_favorites), ?2, ?3, ?4, ?5)
             ON CONFLICT (title) DO UPDATE SET
               estimate_min = excluded.estimate_min, place = excluded.place,
               energy = excluded.energy, priority = excluded.priority",
            rusqlite::params![
                title,
                favorite.estimate_min,
                place_to(favorite.place),
                energy_to(favorite.energy),
                favorite.priority.level(),
            ],
        )?;
        self.task_favorites()
    }

    /// Takes a favorite off the list. Returns the list.
    pub fn remove_task_favorite(&mut self, title: &str) -> Result<Vec<TaskFavorite>> {
        self.conn
            .execute("DELETE FROM task_favorites WHERE title = ?1", [title])?;
        self.task_favorites()
    }
}
