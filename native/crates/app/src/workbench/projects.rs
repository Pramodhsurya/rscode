//! Projects (port feature, no upstream counterpart): one window holds several projects and shows one of them. The
//! shown project's workbench is the window's root. The others are parked: their entities stay alive with their
//! extension host, terminals and editors, and take no part in the window's frames, keys and focus. The side bar lists
//! them. `storage.json` keeps the list with the window (`windows_state.rs`), and a project loads when it is first shown.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use config::workspace::Workspace;
use gpui::prelude::FluentBuilder;
use gpui::{AnyWindowHandle, App, ClickEvent, Context, Div, Entity, FocusHandle, Global, InteractiveElement, ParentElement, Role, SharedString, StatefulInteractiveElement, Styled, Window, WindowId, div, px};
use serde_json::json;

use super::Workbench;
use super::command_line::{FileToOpen, FilesToOpen};
use super::file_dialogs::Pick;
use super::hover::{HoverContent, HoverOptions};
use crate::WindowRequest;
use crate::command_palette::MenuItem as PaletteItem;
use crate::commands::Outcome;
use crate::windows_state::WindowState;

/// The files an import found open in a project, by its path: they open when it is first shown.
const EDITORS_KEY: &str = "workbench.projects.editors:";
const COLLAPSED_KEY: &str = "workbench.projects.collapsed";
const HEADING_HEIGHT: f32 = 26.;
const ROW_HEIGHT: f32 = 22.;

/// The projects of every window that has more than the one its root shows.
#[derive(Default)]
struct ProjectWindows(HashMap<WindowId, ProjectWindow>);

impl Global for ProjectWindows {}

struct ProjectWindow {
    projects: Vec<Project>,
    /// The project whose workbench is the window's root.
    active: usize,
}

/// One project of a window. `place` is where it was when it was last shown: the shown project's own workbench knows better.
struct Project {
    place: WindowState,
    parked: Option<Parked>,
}

/// The workbench of a project that was shown before, and the element that had the focus.
struct Parked {
    workbench: Entity<Workbench>,
    focus: Option<FocusHandle>,
}

/// A row of the side bar's list.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ProjectRow {
    pub label: String,
    pub path: Option<PathBuf>,
    pub active: bool,
}

impl ProjectRow {
    fn of(place: &WindowState, active: bool) -> ProjectRow {
        let path = location(place);
        let label = match &path {
            // A `.code-workspace` file shows without its extension, as in the window title.
            Some(path) if place.workspace.is_some() => path.file_stem().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
            Some(path) => path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
            None => crate::nls::localize_args("rscode/workbench/projects#empty", "Empty Window", &[]),
        };
        ProjectRow { label, path, active }
    }
}

fn location(place: &WindowState) -> Option<PathBuf> {
    place.workspace.clone().or_else(|| place.folder.as_ref().map(|folder| PathBuf::from(folder.fs_path())))
}

fn same_place(a: &WindowState, b: &WindowState) -> bool {
    match (location(a), location(b)) {
        (Some(a), Some(b)) => super::host::same_location(&a, &b),
        (None, None) => a.backup_path == b.backup_path,
        _ => false,
    }
}

/// The parked workbenches of the window `id`, in the list's order.
pub(crate) fn parked_in(id: WindowId, cx: &App) -> Vec<Entity<Workbench>> {
    let window = cx.try_global::<ProjectWindows>().and_then(|windows| windows.0.get(&id));
    window.into_iter().flat_map(|window| &window.projects).filter_map(|project| Some(project.parked.as_ref()?.workbench.clone())).collect()
}

/// The parked workbenches of every window. The caller may be one of them, so none is read here.
pub(crate) fn parked(cx: &App) -> Vec<Entity<Workbench>> {
    let windows = cx.try_global::<ProjectWindows>();
    windows.into_iter().flat_map(|windows| windows.0.values()).flat_map(|window| &window.projects).filter_map(|project| Some(project.parked.as_ref()?.workbench.clone())).collect()
}

/// Runs `update` in every parked workbench after the current update, which may be of one of them.
pub(crate) fn update_parked(cx: &mut App, update: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static) {
    let parked = parked(cx);
    if parked.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        for workbench in parked {
            cx.with_window(workbench.entity_id(), |window, cx| workbench.update(cx, |workbench, cx| update(workbench, window, cx)));
        }
    });
}

/// The backup folders the projects that are not shown hold, loaded or not: an empty window must not take them.
pub(crate) fn backup_folders(cx: &App) -> Vec<String> {
    let windows = cx.try_global::<ProjectWindows>();
    let hidden = windows.into_iter().flat_map(|windows| windows.0.values()).flat_map(|window| window.projects.iter().enumerate().filter(|(index, _)| *index != window.active));
    hidden.filter_map(|(_, project)| Some(project.place.backup_path.as_ref()?.file_name()?.to_string_lossy().into_owned())).collect()
}

/// The window and the index of the project on `location` that its window does not show.
pub(crate) fn hidden_on(location_: &Path, cx: &App) -> Option<(AnyWindowHandle, usize)> {
    let windows = &cx.try_global::<ProjectWindows>()?.0;
    cx.windows().into_iter().find_map(|handle| {
        let window = windows.get(&handle.window_id())?;
        let index = window.projects.iter().enumerate().position(|(index, project)| index != window.active && location(&project.place).is_some_and(|open| super::host::same_location(&open, location_)))?;
        Some((handle, index))
    })
}

/// The hidden project whose folder is the nearest above `file`, with the length of that folder's path.
pub(crate) fn hidden_on_file(file: &Path, cx: &App) -> Option<(AnyWindowHandle, usize, usize)> {
    let windows = &cx.try_global::<ProjectWindows>()?.0;
    let file = PathBuf::from(file.to_string_lossy().to_lowercase());
    let mut nearest: Option<(AnyWindowHandle, usize, usize)> = None;
    for handle in cx.windows() {
        let Some(window) = windows.get(&handle.window_id()) else { continue };
        for (index, project) in window.projects.iter().enumerate().filter(|(index, _)| *index != window.active) {
            let Some(folder) = project.place.folder.as_ref().filter(|folder| folder.scheme == "file").map(|folder| folder.fs_path()) else { continue };
            if file.starts_with(folder.to_lowercase()) && nearest.is_none_or(|(_, _, depth)| folder.len() > depth) {
                nearest = Some((handle, index, folder.len()));
            }
        }
    }
    nearest
}

/// The saved projects of a restored window, whose shown project just opened in `handle`.
pub(crate) fn restore(handle: AnyWindowHandle, projects: Vec<WindowState>, active: usize, cx: &mut App) {
    if projects.len() < 2 || active >= projects.len() {
        return;
    }
    let projects = projects.into_iter().map(|place| Project { place, parked: None }).collect();
    cx.default_global::<ProjectWindows>().0.insert(handle.window_id(), ProjectWindow { projects, active });
    forget_closed_windows(cx);
}

/// A closed window releases its parked workbenches, whose sessions end with them.
fn forget_closed_windows(cx: &mut App) {
    struct Watching;
    impl Global for Watching {}
    if cx.has_global::<Watching>() {
        return;
    }
    cx.set_global(Watching);
    cx.on_window_closed(|cx, id| {
        let closed = cx.default_global::<ProjectWindows>().0.remove(&id);
        drop(closed);
    })
    .detach();
}

/// Adds the project on `place` to the window, whose shown project is on `shown`, and returns its index.
fn add(id: WindowId, shown: WindowState, place: WindowState, cx: &mut App) -> usize {
    forget_closed_windows(cx);
    let window = cx.default_global::<ProjectWindows>().0.entry(id).or_insert_with(|| ProjectWindow { projects: vec![Project { place: shown, parked: None }], active: 0 });
    if let Some(index) = window.projects.iter().position(|project| same_place(&project.place, &place)) {
        return index;
    }
    window.projects.push(Project { place, parked: None });
    window.projects.len() - 1
}

/// Shows the project `index` of the window: its parked workbench becomes the root again, or it loads in the window. The
/// workbench shown until now is parked. An error leaves the window as it was.
pub(crate) fn show(handle: AnyWindowHandle, index: usize, cx: &mut App) -> anyhow::Result<()> {
    let Some(shown) = handle.downcast::<Workbench>().and_then(|handle| handle.entity(cx).ok()) else { return Ok(()) };
    let id = handle.window_id();
    let Some(window) = cx.try_global::<ProjectWindows>().and_then(|windows| windows.0.get(&id)) else { return Ok(()) };
    let previous = window.active;
    let Some(project) = window.projects.get(index).filter(|_| index != previous) else { return Ok(()) };
    let place = project.place.clone();
    if shown.read(cx).lifecycle.window_closed || shown.read(cx).is_shutting_down() {
        return Ok(());
    }
    let loaded = project.parked.is_some();
    if !loaded && location(&place).is_some_and(|path| !path.exists()) {
        anyhow::bail!(crate::nls::localize_args("rscode/workbench/projects#unavailable", "The project folder is unavailable.", &[]));
    }
    let (left, focus) = handle.update(cx, |_, window, cx| {
        let focus = window.focused(cx);
        let left = shown.update(cx, |workbench, cx| {
            workbench.park(window, cx);
            workbench.project_place()
        });
        (left, focus)
    })?;
    let window = cx.global_mut::<ProjectWindows>().0.get_mut(&id).expect("read above");
    window.projects[previous] = Project { place: left, parked: Some(Parked { workbench: shown.clone(), focus }) };
    window.active = index;
    let target = window.projects[index].parked.take();
    let result = match target {
        Some(parked) => unpark(handle, parked, cx),
        None => load(handle, place, cx),
    };
    if let Err(error) = result {
        // The shown workbench comes back, and the project stays in the list to be tried again.
        let window = cx.global_mut::<ProjectWindows>().0.get_mut(&id).expect("read above");
        window.active = previous;
        if let Some(parked) = window.projects[previous].parked.take() {
            unpark(handle, parked, cx)?;
        }
        return Err(error);
    }
    Ok(())
}

fn unpark(handle: AnyWindowHandle, parked: Parked, cx: &mut App) -> anyhow::Result<()> {
    let Parked { workbench, focus } = parked;
    super::host::show_workbench(handle, false, cx, |window, cx| {
        window.set_root(workbench.clone());
        workbench.update(cx, |workbench, cx| workbench.unpark(window, cx));
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
    })
}

/// main.rs `load_in_window` for the project on `place`.
fn load(handle: AnyWindowHandle, place: WindowState, cx: &mut App) -> anyhow::Result<()> {
    let files = location(&place).map(|path| take_imported_files(&path, cx)).unwrap_or_default();
    let request = WindowRequest { files, workspace: place.workspace.map(Workspace::open).or_else(|| place.folder.map(Workspace::open_uri)), backup_folder: place.backup_path, no_recent_entry: true, ..WindowRequest::default() };
    #[cfg(not(test))]
    return crate::load_in_window(handle, request, false, cx);
    #[cfg(test)]
    super::host::tests::load_request_in_window(handle, request, false, cx)
}

fn take_imported_files(project: &Path, cx: &App) -> FilesToOpen {
    let key = format!("{EDITORS_KEY}{}", project.display());
    let mut storage = cx.global::<crate::AppState>().shared_storage.lock().unwrap();
    let files: Vec<PathBuf> = storage.get(&key).and_then(|files| serde_json::from_str(files).ok()).unwrap_or_default();
    storage.delete(&key);
    FilesToOpen { open: files.into_iter().filter(|file| file.is_file()).map(|path| FileToOpen { path, line: None, column: None }).collect(), ..FilesToOpen::default() }
}

/// `show`, with an error in the window's notifications.
pub(crate) fn show_or_notify(handle: AnyWindowHandle, index: usize, cx: &mut App) {
    if let Err(error) = show(handle, index, cx) {
        notify(handle, format!("{error:#}"), cx);
    }
}

fn notify(handle: AnyWindowHandle, message: String, cx: &mut App) {
    let Some(handle) = handle.downcast::<Workbench>() else { return };
    let _ = handle.update(cx, |workbench, _, cx| {
        workbench.notify_error(message);
        cx.notify();
    });
}

/// Shows the hidden project that `hidden_on` or `hidden_on_file` found, opens `files` in it and brings its window to the front.
pub(crate) fn open_in(handle: AnyWindowHandle, index: usize, files: FilesToOpen, cx: &mut App) {
    show_or_notify(handle, index, cx);
    let Some(handle) = handle.downcast::<Workbench>() else { return };
    let _ = handle.update(cx, |workbench, window, cx| {
        workbench.open_command_line_files(files, None, window, cx);
        window.refresh();
        window.activate_window();
    });
}

pub(super) const COMMAND_PREFIX: &str = "workbench.action.projects.";

/// The project commands in the Command Palette.
pub(super) fn palette_items() -> [PaletteItem; 3] {
    let category = crate::nls::localize_args("rscode/workbench/projects#title", "Projects", &[]);
    [
        ("addProject", crate::nls::localize_args("rscode/workbench/projects#addCommand", "Add Project...", &[])),
        ("nextProject", crate::nls::localize_args("rscode/workbench/projects#next", "Show Next Project", &[])),
        ("previousProject", crate::nls::localize_args("rscode/workbench/projects#previous", "Show Previous Project", &[])),
    ]
    .map(|(id, title)| PaletteItem { id: format!("{COMMAND_PREFIX}{id}"), title, category: Some(category.clone()), description: None, when: None, precondition: None, source: None })
}

/// The section's height in a window with one project, for tests that click below it.
#[cfg(test)]
pub(super) const ONE_PROJECT_HEIGHT: f32 = HEADING_HEIGHT + ROW_HEIGHT;

impl Workbench {
    pub(super) fn register_project_commands(&mut self) {
        self.commands.register("workbench.action.projects.addProject", |workbench, args, window, cx| {
            // A folder argument is added without the dialog.
            if let Some(path) = args.first().and_then(|path| path.as_str()).map(PathBuf::from) {
                workbench.add_projects(vec![path], true, window, cx);
                return Outcome::done();
            }
            let picked = workbench.pick_to_open(Pick::Folder, cx);
            cx.spawn_in(window, async move |workbench, cx| {
                let Ok(paths) = picked.await else { return };
                let _ = workbench.update_in(cx, |workbench, window, cx| workbench.add_projects(paths, true, window, cx));
            })
            .detach();
            Outcome::done()
        });
        for (id, step) in [("workbench.action.projects.nextProject", 1), ("workbench.action.projects.previousProject", -1)] {
            self.commands.register(id, move |workbench, _, window, cx| {
                let rows = workbench.project_rows(window, cx);
                let active = rows.iter().position(|row| row.active).unwrap_or(0) as isize;
                workbench.show_project((active + step).rem_euclid(rows.len() as isize) as usize, window, cx);
                Outcome::done()
            });
        }
    }

    /// Adds the folders as projects of this window and, with `show`, shows the first one.
    pub(super) fn add_projects(&mut self, paths: Vec<PathBuf>, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let handle = window.window_handle();
        let shown = self.project_place();
        // The window lookup reads every window's workbench, this one too.
        cx.defer(move |cx| {
            let mut first = None;
            for path in paths {
                let place = WindowState::of(Some(&Workspace::open(path.clone())), None, None);
                let elsewhere = super::host::window_on(&path, Some(handle), cx).is_some() || hidden_on(&path, cx).is_some_and(|(other, _)| other.window_id() != handle.window_id());
                if elsewhere {
                    notify(handle, crate::nls::localize_args("rscode/workbench/projects#openElsewhere", "This folder is already open in another window.", &[]), cx);
                    continue;
                }
                let index = add(handle.window_id(), shown.clone(), place, cx);
                first.get_or_insert(index);
            }
            if let Some(index) = first.filter(|_| show) {
                show_or_notify(handle, index, cx);
            }
            let _ = handle.update(cx, |_, window, _| window.refresh());
        });
    }

    /// `add_projects` of what an import found open, with the files each project opens first. The window
    /// stays on its project: the import still asks there which publishers to trust and says what it did.
    pub(super) fn import_projects(&mut self, projects: Vec<crate::settings_import::OpenProject>, window: &mut Window, cx: &mut Context<Self>) {
        {
            let mut storage = self.shared_storage.lock().unwrap();
            for project in projects.iter().filter(|project| !project.files.is_empty()) {
                storage.set(&format!("{EDITORS_KEY}{}", project.path.display()), json!(project.files).to_string());
            }
        }
        self.add_projects(projects.into_iter().map(|project| project.path).collect(), false, window, cx);
    }

    pub(super) fn show_project(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        cx.defer(move |cx| show_or_notify(handle, index, cx));
    }

    /// The window's place without its bounds.
    pub(super) fn project_place(&self) -> WindowState {
        WindowState::of(self.workspace(), self.lifecycle.backups.home.clone(), None)
    }

    /// The projects of the window for `storage.json`, none for a window with one.
    pub(super) fn project_states(&self, window: &Window, cx: &App) -> (Vec<WindowState>, usize) {
        let Some(projects) = cx.try_global::<ProjectWindows>().and_then(|windows| windows.0.get(&window.window_handle().window_id())) else { return Default::default() };
        let states = projects.projects.iter().enumerate().map(|(index, project)| if index == projects.active { self.project_place() } else { project.place.clone() });
        (states.collect(), projects.active)
    }

    /// The list of the window that shows this workbench; a window without added projects lists its own.
    pub(super) fn project_rows(&self, window: &Window, cx: &App) -> Vec<ProjectRow> {
        let (states, active) = self.project_states(window, cx);
        if states.is_empty() {
            return vec![ProjectRow::of(&self.project_place(), true)];
        }
        states.iter().enumerate().map(|(index, place)| ProjectRow::of(place, index == active)).collect()
    }

    /// Another project takes the window: what floats over the window closes, what lies over it natively hides, and the
    /// extensions see the window lose the focus.
    fn park(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_keybinding_repeat();
        self.reset_keybinding_hold_mode(cx);
        self.dismiss_hover(cx);
        self.hide_context_menu(window, cx);
        self.hide_native_webviews();
        self.will_save_state();
        self.parked = true;
        window.set_background_entity(cx.entity_id(), true);
        self.host.send("ExtHostWindow", "$onDidChangeWindowFocus", vec![json!(false)]);
    }

    /// The window shows this workbench again: its title, edited dot and represented file are set again by the next frame.
    fn unpark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.parked = false;
        window.set_background_entity(cx.entity_id(), false);
        self.lifecycle.title.clear();
        self.lifecycle.document_edited = false;
        self.lifecycle.represented_filename = None;
        window.set_background_appearance(self.theme.window_background());
        self.host.send("ExtHostWindow", "$onDidChangeWindowFocus", vec![json!(window.is_window_active())]);
        self.recently_opened_changed(window, cx);
        cx.notify();
    }

    /// The webviews that lie over the window natively; GPUI hides an element's view itself in a frame without it.
    fn hide_native_webviews(&self) {
        for panel in &self.webview_panels.panels {
            panel.webview.iter().for_each(|webview| webview.hide());
        }
        for inset in &self.webview_panels.insets {
            inset.webview.iter().for_each(|webview| webview.hide());
            inset.clip.iter().for_each(|clip| clip.hide());
        }
        for view in self.notebook_views.views.values() {
            view.webview.iter().for_each(|back_layer| back_layer.clip.hide());
        }
        for editor in &self.extension_editors {
            editor.webview.iter().for_each(|(_, webview)| webview.hide());
        }
        self.welcome.media.iter().for_each(|media| media.webview.hide());
    }

    fn projects_collapsed(&self) -> bool {
        self.shared_storage.lock().unwrap().get(COLLAPSED_KEY) == Some("true")
    }

    /// The height of `projects_section` in a side bar of `side_bar_height`: at most a third of it.
    pub(super) fn projects_section_height(&self, side_bar_height: f32, window: &Window, cx: &App) -> f32 {
        let rows = if self.projects_collapsed() { 0 } else { self.project_rows(window, cx).len() };
        (HEADING_HEIGHT + rows as f32 * ROW_HEIGHT).min((side_bar_height / 3.).max(HEADING_HEIGHT))
    }

    /// The list over the side bar's view: a heading that collapses it with a button that adds a project, and a row for
    /// each project. It takes at most a third of the side bar and scrolls then.
    pub(super) fn projects_section(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let collapsed = self.projects_collapsed();
        let rows = self.project_rows(window, cx);
        let foreground = self.foreground_or("sideBarSectionHeader.foreground");
        let hover = self.color("list.hoverBackground");
        let title = crate::nls::localize_args("rscode/workbench/projects#title", "Projects", &[]);
        let add = crate::nls::localize_args("rscode/workbench/projects#add", "Add Project", &[]);
        let toggle = div()
            .id("projects-toggle")
            .debug_selector(|| "projects-toggle".into())
            .role(Role::Button)
            .aria_label(title.clone())
            .aria_expanded(!collapsed)
            .flex_1()
            .min_w_0()
            .h(px(ROW_HEIGHT))
            .px(px(4.))
            .gap(px(5.))
            .flex()
            .items_center()
            .cursor_pointer()
            .rounded(px(4.))
            .hover(|toggle| toggle.bg(hover))
            .text_size(px(11.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(self.icon(if collapsed { "chevron-right" } else { "chevron-down" }, 16., 16., foreground))
            .child(title.to_uppercase())
            .on_click(cx.listener(move |workbench, _: &ClickEvent, _, cx| {
                workbench.shared_storage.lock().unwrap().set(COLLAPSED_KEY, (!collapsed).to_string());
                cx.notify();
            }));
        let add = div()
            .id("projects-add")
            .debug_selector(|| "projects-add".into())
            .role(Role::Button)
            .aria_label(add.clone())
            .relative()
            .flex_none()
            .size(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .rounded(px(4.))
            .hover(|add| add.bg(hover))
            .child(self.icon("add", 16., 16., foreground))
            .child(self.hover_target("projects-add-hover", HoverContent::Text(add), HoverOptions::action_item()))
            .on_click(cx.listener(|workbench, _: &ClickEvent, window, cx| _ = workbench.execute_command("workbench.action.projects.addProject", vec![], window, cx)));
        let heading = div().h(px(HEADING_HEIGHT)).flex_none().px(px(6.)).flex().items_center().text_color(foreground).child(toggle).child(add);
        let list = div().id("projects-rows").role(Role::ListBox).aria_label(title).min_h_0().overflow_y_scroll().children(rows.into_iter().enumerate().map(|(index, row)| self.project_row(index, row, cx)));
        div().flex_none().h(px(self.projects_height)).flex().flex_col().overflow_hidden().child(heading).when(!collapsed, |section| section.child(list))
    }

    fn project_row(&self, index: usize, row: ProjectRow, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let color = if row.active { self.foreground_or("list.inactiveSelectionForeground") } else { self.foreground_or("sideBar.foreground") };
        let hover = self.color("list.hoverBackground");
        let selected = self.color("list.inactiveSelectionBackground");
        let title = row.path.as_ref().map_or_else(|| row.label.clone(), |path| path.to_string_lossy().into_owned());
        div()
            .id(("projects-row", index))
            .debug_selector(move || format!("projects-row-{index}"))
            .role(Role::ListBoxOption)
            .aria_label(row.label.clone())
            .aria_selected(row.active)
            .relative()
            .h(px(ROW_HEIGHT))
            .flex_none()
            .pl(px(18.))
            .pr(px(8.))
            .gap(px(5.))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(color)
            .map(|line| if row.active { line.bg(selected) } else { line.hover(|line| line.bg(hover)) })
            .child(self.icon("folder", 16., 16., color))
            .child(div().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(SharedString::from(row.label)))
            .child(self.hover_target(("projects-row-hover", index), HoverContent::Text(title), HoverOptions::mouse()))
            .on_click(cx.listener(move |workbench, _: &ClickEvent, window, cx| workbench.show_project(index, window, cx)))
    }
}

#[cfg(test)]
mod tests;
