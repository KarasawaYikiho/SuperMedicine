//! Persist the last view on a clean exit. Project identity is an instance,
//! never a reusable slug. Editor text, consent and pending actions are transient.
use super::{App, Library, MONITOR, PAGE_KEYS, Result, STUDIES, Screen, TEMPLATES, TOOLS, theme};
use crate::library::LibraryError;
use rusqlite::{OptionalExtension, params};

fn page_key(page: usize) -> &'static str {
    PAGE_KEYS[page]
        .split_ascii_whitespace()
        .next()
        .unwrap_or("dashboard")
}

fn available(page: usize, selected: bool) -> usize {
    match page {
        10 => 0,
        2..=6 | TOOLS | MONITOR | TEMPLATES | STUDIES if !selected => 0,
        _ => page,
    }
}

pub(super) fn load(app: &App, requested: Option<&str>) -> Result<Screen> {
    let lib = &app.library;
    let explicit = requested.map(|id| lib.workspace(id)).transpose()?;
    let (key, slug, token) = lib.transaction(None, false, |tx| {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='terminal_navigation')",
            [], |row| row.get(0))?;
        if !exists {
            return Ok(None);
        }
        Ok(tx.query_row(
            "SELECT n.page,w.id,n.instance FROM terminal_navigation n
             LEFT JOIN workspaces w ON w.instance_id=n.instance
             WHERE n.singleton=1 AND (n.instance IS NULL OR w.id IS NOT NULL)",
            [], |row| Ok((row.get::<_, String>(0)?,row.get::<_, Option<String>>(1)?,row.get::<_, Option<String>>(2)?))
        ).optional()?)
    })?.unwrap_or_default();
    let workspace = match (explicit, slug, token.as_deref()) {
        (None, Some(id), Some(instance)) => match lib.for_workspace(&id, instance).workspace(&id) {
            Ok(ws) => Some(ws),
            Err(LibraryError::StaleWorkspace) => None,
            Err(e) => return Err(e.into()),
        },
        (ws, _, _) => ws,
    };
    let page = if workspace.as_ref().map(|w| w.instance_id.as_str()) == token.as_deref() {
        (0..PAGE_KEYS.len())
            .find(|&p| page_key(p) == key)
            .unwrap_or(0)
    } else {
        0
    };
    let mut state = Screen::new(workspace);
    state.theme = theme::Theme::load(lib)?;
    state.select(available(page, state.ws.is_some()), app);
    Ok(state)
}

pub(super) fn save(lib: &Library, screen: &Screen) -> Result<()> {
    let ws = screen.ws.as_ref();
    let bound = ws.map(|w| lib.for_workspace(&w.id, &w.instance_id));
    let page = if screen.page == 10 {
        screen.previous_page
    } else {
        screen.page
    };
    let key = page_key(available(page, ws.is_some()));
    let result = bound
        .as_ref()
        .unwrap_or(lib)
        .transaction(ws.map(|w| w.id.as_str()), true, |tx| {
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS terminal_navigation(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1),
                page TEXT NOT NULL,
                instance TEXT REFERENCES workspaces(instance_id) ON DELETE CASCADE
            ) STRICT;",
            )?;
            tx.execute(
                "INSERT INTO terminal_navigation(singleton,page,instance) VALUES(1,?1,?2)
             ON CONFLICT(singleton) DO UPDATE SET page=excluded.page,instance=excluded.instance",
                params![key, ws.map(|w| &w.instance_id)],
            )?;
            Ok(())
        });
    match result {
        Ok(()) | Err(LibraryError::StaleWorkspace) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{AskOptions, Focus, THEME};

    #[test]
    fn terminal_navigation_survives_reopen_without_editor_or_consent() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let ws = app.library.create_workspace("project", None).unwrap();
        let mut state = load(&app, Some("project")).unwrap();
        state.select(4, &app);
        state.focus(Focus::Editor);
        state.insert("private draft");
        state.pending = Some(AskOptions::default());
        state.focus(Focus::Consent);
        state.insert("YES");
        save(&app.library, &state).unwrap();
        drop(state);
        drop(app);
        let app = App::isolated(dir.path()).unwrap();
        let state = load(&app, None).unwrap();
        assert_eq!(state.ws.as_ref(), Some(&ws));
        assert_eq!(state.page, 4);
        assert!(state.drafts.iter().all(String::is_empty) && state.query.is_empty());
        assert!(state.focus == Focus::Nav && state.pending.is_none() && state.task.is_none());
        assert!(!state.body.contains("private draft"));
        assert_eq!(load(&app, Some("project")).unwrap().page, 4);
    }

    #[test]
    fn stale_or_recreated_workspaces_never_inherit_terminal_state() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let lib = &app.library;
        let mut old = Screen::new(Some(lib.create_workspace("local", None).unwrap()));
        old.select(MONITOR, &app);
        save(lib, &old).unwrap();
        lib.delete_workspace("local", "local").unwrap();
        let new = lib.create_workspace("local", None).unwrap();
        let empty = load(&app, None).unwrap();
        assert!(empty.ws.is_none() && empty.page == 0);
        let mut next = load(&app, Some("local")).unwrap();
        assert_eq!(next.page, 0);
        next.select(STUDIES, &app);
        save(lib, &next).unwrap();
        save(lib, &old).unwrap();
        let restored = load(&app, None).unwrap();
        assert_eq!(restored.ws, Some(new));
        assert_eq!(restored.page, STUDIES);
    }

    #[test]
    fn explicit_workspace_and_unknown_views_fall_back_safely() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let lib = &app.library;
        let mut state = load(&app, None).unwrap();
        assert!(state.ws.is_none() && state.page == 0);
        state.select(THEME, &app);
        save(lib, &state).unwrap();
        assert_eq!(load(&app, None).unwrap().page, THEME);
        state.select(4, &app);
        save(lib, &state).unwrap();
        assert_eq!(load(&app, None).unwrap().page, 0);
        state.switch_workspace(lib.create_workspace("first", None).unwrap());
        let second = lib.create_workspace("second", None).unwrap();
        state.select(3, &app);
        state.select(10, &app);
        save(lib, &state).unwrap();
        assert_eq!(load(&app, None).unwrap().page, 3);
        let requested = load(&app, Some("second")).unwrap();
        assert_eq!(requested.ws, Some(second));
        assert_eq!(requested.page, 0);
        assert!(load(&app, Some("missing")).is_err());
        lib.transaction(None, true, |tx| {
            tx.execute("UPDATE terminal_navigation SET page='removed-view'", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(load(&app, None).unwrap().page, 0);
    }
}
