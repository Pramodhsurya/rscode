use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gpui::{AnyWindowHandle, Entity, TestAppContext, VisualTestContext};
use serde_json::json;

use super::*;
use crate::workbench::host::tests::open_request_window;

/// Folders `a`, `b`, `c` with a file `<name>.txt` each, and a window on `a`.
fn window(name: &str, cx: &mut TestAppContext) -> (PathBuf, AnyWindowHandle) {
    let dir = std::env::temp_dir().join(format!("rscode-projects-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["a", "b", "c"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        std::fs::write(dir.join(folder).join(format!("{folder}.txt")), "").unwrap();
    }
    let dir = dir.canonicalize().unwrap();
    let user_data = dir.join("user");
    std::fs::create_dir_all(user_data.join("User/globalStorage")).unwrap();
    let handle = cx.update(|cx| {
        let shared_storage = Arc::new(Mutex::new(storage::Storage::in_memory()));
        cx.set_global(crate::AppState { args: Vec::new(), runtime: exthost::Runtime::Bun, user_data: user_data.clone(), app_root: Path::new(env!("VSCODE_SRC")).to_path_buf(), builtins: Vec::new(), user_extensions_folder: user_data.join("extensions"), shared_storage });
        open_request_window(WindowRequest { workspace: Some(Workspace::open(dir.join("a"))), ..Default::default() }, cx);
        cx.windows()[0]
    });
    cx.run_until_parked();
    (dir, handle)
}

fn shown(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Entity<Workbench> {
    cx.update(|cx| handle.downcast::<Workbench>().unwrap().entity(cx).unwrap())
}

fn run(handle: AnyWindowHandle, command: &str, args: Vec<serde_json::Value>, cx: &mut TestAppContext) {
    let workbench = shown(handle, cx);
    let vcx = &mut VisualTestContext::from_window(handle, cx);
    workbench.update_in(vcx, |workbench, window, cx| _ = workbench.execute_command(command, args, window, cx));
    vcx.run_until_parked();
}

fn add_folder(handle: AnyWindowHandle, folder: &Path, cx: &mut TestAppContext) {
    run(handle, "workbench.action.projects.addProject", vec![json!(folder.to_string_lossy())], cx);
}

fn rows(handle: AnyWindowHandle, cx: &mut TestAppContext) -> Vec<(String, bool)> {
    let workbench = shown(handle, cx);
    let vcx = &mut VisualTestContext::from_window(handle, cx);
    workbench.update_in(vcx, |workbench, window, cx| workbench.project_rows(window, cx).into_iter().map(|row| (row.label, row.active)).collect())
}

fn show_row(handle: AnyWindowHandle, index: usize, cx: &mut TestAppContext) {
    cx.update(|cx| show(handle, index, cx)).unwrap();
    cx.run_until_parked();
}

fn listed(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
    rows.iter().map(|(label, active)| (label.to_string(), *active)).collect()
}

#[gpui::test]
fn a_project_added_to_the_window_is_shown_and_the_first_one_stays_alive(cx: &mut TestAppContext) {
    let (dir, handle) = window("add", cx);
    let first = shown(handle, cx);
    assert_eq!(rows(handle, cx), listed(&[("a", true)]));
    first.update_in(&mut VisualTestContext::from_window(handle, cx), |workbench, window, cx| _ = workbench.open_window(vec![super::super::workspace_actions::Openable::File(dir.join("a/a.txt"))], None, false, window, cx));
    add_folder(handle, &dir.join("b"), cx);
    let second = shown(handle, cx);
    assert_ne!(first, second);
    assert_eq!(rows(handle, cx), listed(&[("a", false), ("b", true)]));
    assert_eq!(cx.windows().len(), 1, "the project takes no window of its own");
    show_row(handle, 0, cx);
    assert_eq!(shown(handle, cx), first, "the same workbench comes back, not a new one");
    let active = first.read_with(cx, |workbench, _| workbench.editors.active().map(|editor| editor.document().path.clone()));
    assert_eq!(active, Some(dir.join("a/a.txt")));
    show_row(handle, 1, cx);
    assert_eq!(shown(handle, cx), second);
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn the_same_folder_is_listed_once_and_a_folder_of_another_window_is_refused(cx: &mut TestAppContext) {
    let (dir, handle) = window("once", cx);
    add_folder(handle, &dir.join("b"), cx);
    add_folder(handle, &dir.join("a"), cx);
    assert_eq!(rows(handle, cx), listed(&[("a", true), ("b", false)]), "a listed folder is shown");
    cx.update(|cx| open_request_window(WindowRequest { workspace: Some(Workspace::open(dir.join("c"))), ..Default::default() }, cx));
    add_folder(handle, &dir.join("c"), cx);
    assert_eq!(rows(handle, cx).len(), 2);
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn opening_the_folder_of_a_hidden_project_shows_it_in_its_window(cx: &mut TestAppContext) {
    let (dir, handle) = window("open", cx);
    add_folder(handle, &dir.join("b"), cx);
    let file = dir.join("a/a.txt").to_string_lossy().into_owned();
    cx.update(|cx| crate::workbench::host::start_open_window(vec![String::new(), file], "/".into(), false, false, cx));
    cx.run_until_parked();
    assert_eq!(rows(handle, cx), listed(&[("a", true), ("b", false)]), "a file goes to the project whose folder holds it");
    let folder = dir.join("b").to_string_lossy().into_owned();
    cx.update(|cx| crate::workbench::host::start_open_window(vec![String::new(), folder], "/".into(), false, false, cx));
    cx.run_until_parked();
    assert_eq!(rows(handle, cx), listed(&[("a", false), ("b", true)]));
    assert_eq!(cx.windows().len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn a_missing_folder_leaves_the_shown_project(cx: &mut TestAppContext) {
    let (dir, handle) = window("missing", cx);
    cx.update(|cx| restore(handle, vec![WindowState::of(Some(&Workspace::open(dir.join("a"))), None, None), WindowState::of(Some(&Workspace::open(dir.join("c"))), None, None)], 0, cx));
    std::fs::remove_dir_all(dir.join("c")).unwrap();
    let first = shown(handle, cx);
    assert!(cx.update(|cx| show(handle, 1, cx)).is_err());
    assert_eq!(shown(handle, cx), first);
    assert_eq!(rows(handle, cx), listed(&[("a", true), ("c", false)]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn next_and_previous_go_around_the_list(cx: &mut TestAppContext) {
    let (dir, handle) = window("next", cx);
    add_folder(handle, &dir.join("b"), cx);
    add_folder(handle, &dir.join("c"), cx);
    run(handle, "workbench.action.projects.nextProject", vec![], cx);
    assert_eq!(rows(handle, cx), listed(&[("a", true), ("b", false), ("c", false)]));
    run(handle, "workbench.action.projects.previousProject", vec![], cx);
    assert_eq!(rows(handle, cx), listed(&[("a", false), ("b", false), ("c", true)]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn closing_the_window_saves_its_projects_and_ends_all_of_them(cx: &mut TestAppContext) {
    let (dir, handle) = window("close", cx);
    let first = shown(handle, cx).downgrade();
    add_folder(handle, &dir.join("b"), cx);
    let second = shown(handle, cx).downgrade();
    run(handle, "workbench.action.closeWindow", vec![], cx);
    assert!(cx.windows().is_empty());
    cx.update(|_| {});
    assert!(first.upgrade().is_none() && second.upgrade().is_none(), "their extension hosts and terminals end with them");
    let (last, _) = crate::windows_state::load(&dir.join("user"));
    let last = last.expect("the closed window's state");
    assert_eq!(last.projects.iter().map(|place| location(place).unwrap()).collect::<Vec<_>>(), [dir.join("a"), dir.join("b")]);
    assert_eq!((last.active_project, location(&last)), (1, Some(dir.join("b"))));
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn a_hidden_project_with_unsaved_changes_can_keep_the_window_open(cx: &mut TestAppContext) {
    let (dir, handle) = window("veto", cx);
    let first = shown(handle, cx);
    let vcx = &mut VisualTestContext::from_window(handle, cx);
    first.update_in(vcx, |workbench, window, cx| {
        workbench.open_file(dir.join("a/a.txt"), true, window, cx);
        _ = workbench.execute_command("type", vec![json!({ "text": "unsaved" })], window, cx);
    });
    vcx.run_until_parked();
    add_folder(handle, &dir.join("b"), cx);
    let second = shown(handle, cx);
    let settings = dir.join("settings");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("settings.json"), r#"{ "files.hotExit": "off", "window.dialogStyle": "custom" }"#).unwrap();
    for workbench in [&first, &second] {
        workbench.update(cx, |workbench, _| workbench.settings = Arc::new(Mutex::new(config::service::Settings::load(config::registry::Registry::with_extensions(&[]), settings.clone(), None))));
    }
    run(handle, "workbench.action.closeWindow", vec![], cx);
    assert_eq!(cx.windows().len(), 1);
    assert_eq!(second.read_with(cx, |workbench, _| workbench.dialogs.len()), 1);
    // The question about the hidden project's file is asked in the project the window shows. Its last button is Cancel.
    second.update(cx, |workbench, cx| workbench.close_custom_dialog(2, cx));
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert!(first.read_with(cx, |workbench, _| workbench.editors.active().unwrap().is_dirty()));
    run(handle, "workbench.action.closeWindow", vec![], cx);
    second.update(cx, |workbench, cx| workbench.close_custom_dialog(0, cx));
    drop((first, second));
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("a/a.txt")).unwrap(), "unsaved", "Save writes the hidden project's file");
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn an_imported_project_opens_its_files_when_it_is_first_shown(cx: &mut TestAppContext) {
    let (dir, handle) = window("import", cx);
    let workbench = shown(handle, cx);
    let vcx = &mut VisualTestContext::from_window(handle, cx);
    let project = |name: &str| crate::settings_import::OpenProject { path: dir.join(name), files: vec![dir.join(name).join(format!("{name}.txt"))] };
    workbench.update_in(vcx, |workbench, window, cx| {
        workbench.shared_storage = cx.global::<crate::AppState>().shared_storage.clone();
        workbench.import_projects(vec![project("b"), project("c")], window, cx);
    });
    vcx.run_until_parked();
    // The import asks about extension publishers in this project after the list grew, so it stays shown.
    assert_eq!(rows(handle, cx), listed(&[("a", true), ("b", false), ("c", false)]));
    show_row(handle, 1, cx);
    let open = |cx: &mut TestAppContext| shown(handle, cx).read_with(cx, |workbench, _| workbench.editors.active().map(|editor| editor.document().path.clone()));
    assert_eq!(open(cx), Some(dir.join("b/b.txt")));
    show_row(handle, 2, cx);
    assert_eq!(open(cx), Some(dir.join("c/c.txt")));
    std::fs::remove_dir_all(dir).unwrap();
}

#[gpui::test]
fn a_hidden_project_does_not_take_the_focus(cx: &mut TestAppContext) {
    let (dir, handle) = window("focus", cx);
    let first = shown(handle, cx);
    add_folder(handle, &dir.join("b"), cx);
    let second = shown(handle, cx);
    let focus = second.read_with(cx, |workbench, _| workbench.editor_focus.clone());
    handle.update(cx, |_, window, cx| window.focus(&focus, cx)).unwrap();
    first.downgrade().update_in(cx, |workbench, window, cx| window.focus(&workbench.editor_focus.clone(), cx)).unwrap();
    assert!(handle.update(cx, |_, window, _| focus.is_focused(window)).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
}
