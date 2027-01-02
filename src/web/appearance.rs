//! Only the embedded desktop service exposes these local preferences.
use super::{App, DefaultBodyLimit, Error, Json, Reply, Router, State, get, payload, success};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/settings/appearance", get(read).post(write))
        .layer(DefaultBodyLimit::max(1_501_024))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Appearance {
    mode: String,
    accent: String,
    background: String,
    opacity: u8,
    image: Option<String>,
    #[serde(default = "enabled")]
    glass: bool,
    #[serde(default = "enabled")]
    motion: bool,
    #[serde(default = "enabled")]
    fold: bool,
}

fn enabled() -> bool {
    true
}

fn valid_mode(mode: &str) -> bool {
    matches!(mode, "dark" | "light" | "system")
}

fn valid_color(color: &str) -> bool {
    color.is_empty()
        || (color.len() == 7
            && color.starts_with('#')
            && color[1..].bytes().all(|b| b.is_ascii_hexdigit()))
}

fn valid_image(url: &str) -> bool {
    url.is_empty()
        || (url.len() <= 1_500_000
            && url
                .strip_prefix("data:image/jpeg;base64,")
                .and_then(|s| STANDARD.decode(s).ok())
                .is_some_and(|bytes| {
                    bytes.starts_with(&[255, 216, 255]) && bytes.ends_with(&[255, 217])
                }))
}

impl Appearance {
    fn valid(&self) -> bool {
        valid_mode(&self.mode)
            && valid_color(&self.accent)
            && valid_color(&self.background)
            && self.opacity <= 100
            && self.image.as_deref().is_none_or(valid_image)
    }

    // A damaged optional field must not mask the other settings or send any
    // unvalidated URL to the webview. Recovery is read-only; an omitted image
    // on the next write still preserves the original value in SQLite.
    fn restore(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        let text = |index: usize, valid: fn(&str) -> bool, default: &str| {
            let raw = row.get_ref(index)?.as_str().unwrap_or_default();
            Ok::<_, rusqlite::Error>(if valid(raw) { raw } else { default }.to_owned())
        };
        let enabled =
            |index: usize| Ok::<_, rusqlite::Error>(row.get_ref(index)?.as_i64() != Ok(0));
        Ok(Self {
            mode: text(0, valid_mode, "system")?,
            accent: text(1, valid_color, "")?,
            background: text(2, valid_color, "")?,
            opacity: row
                .get_ref(3)?
                .as_i64()
                .ok()
                .filter(|n| (0..=100).contains(n))
                .unwrap_or(32) as u8,
            image: Some(text(4, valid_image, "")?),
            glass: enabled(5)?,
            motion: enabled(6)?,
            fold: enabled(7)?,
        })
    }
}

async fn read(State(app): State<App>) -> Reply {
    let library = app.library.clone();
    app.blocking(move || {
        let stored = library.transaction(None, false, |tx| {
            if !tx.table_exists(None, "desktop_appearance")? {
                return Ok(None);
            }
            Ok(tx
                .query_row(
                    "SELECT mode,accent,background,opacity,image,glass,motion,fold FROM desktop_appearance WHERE id=1",
                    [],
                    Appearance::restore,
                )
                .optional()?)
        })?;
        payload(stored)
    })
    .await
}

async fn write(State(app): State<App>, Json(data): Json<Appearance>) -> Reply {
    let library = app.library.clone();
    app.blocking(move || {
        if !data.valid() {
            return Err(Error::Invalid("请检查外观设置或背景图片。"));
        }
        library.transaction(None, true, |tx| {
            // Optional extension of existing libraries, kept separate from integer preferences.
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS desktop_appearance (
                     id INTEGER PRIMARY KEY CHECK(id=1), mode TEXT NOT NULL,
                     accent TEXT NOT NULL, background TEXT NOT NULL,
                     opacity INTEGER NOT NULL, image TEXT NOT NULL, glass INTEGER NOT NULL,
                     motion INTEGER NOT NULL, fold INTEGER NOT NULL
                 ) STRICT;",
            )?;
            tx.execute(
                "INSERT INTO desktop_appearance VALUES(1,?1,?2,?3,?4,coalesce(?5,''),?6,?7,?8)
                 ON CONFLICT(id) DO UPDATE SET mode=?1,accent=?2,background=?3,
                 opacity=?4,image=coalesce(?5,image),glass=?6,motion=?7,fold=?8",
                rusqlite::params![
                    data.mode,
                    data.accent,
                    data.background,
                    data.opacity,
                    data.image,
                    data.glass,
                    data.motion,
                    data.fold
                ],
            )?;
            Ok(())
        })?;
        success()
    })
    .await
}
