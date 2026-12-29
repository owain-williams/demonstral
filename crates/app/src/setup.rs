//! Setting up a recording: permissions, the windows to record and the excluded apps.
//!
//! The screen reads permission status and the window list, and outlines the chosen windows.
//! Nothing is recorded until the user presses Start.

use std::{any::Any, sync::Arc, time::Duration};

use demonstral_engine::SessionAction;
use demonstral_platform::{AppWindow, Frame, Permission};
use demonstral_policy::{BUILT_IN, BlockedApp, BlockedApps};
use demonstral_storage::{Error, LiveRecording, Result, SessionId};
use gpui::{
    AnyElement, Context, Div, EventEmitter, FontWeight, Role, ScrollHandle, SharedString, Task,
    Toggled, Window, div, prelude::*, px, text,
};

use crate::{
    library::recording_availability,
    scrolling::{follow, region},
    system::{Services, System},
    theme::{self, TOKENS},
    ui,
};

/// How often permissions and windows are read again while the screen is open.
const REFRESH: Duration = Duration::from_secs(1);

/// What macOS reported at one moment.
#[derive(PartialEq)]
struct Snapshot {
    missing: Vec<Permission>,
    /// Grouped by app, in an order that does not change as windows are used.
    windows: Vec<AppWindow>,
}

impl Snapshot {
    fn read(system: &dyn System) -> Self {
        let mut windows = system.windows();
        windows.sort_by_cached_key(|window| {
            let app = &window.app;
            (app.name.to_lowercase(), app.bundle_id.clone(), window.id)
        });
        Self {
            missing: Permission::ALL
                .into_iter()
                .filter(|permission| !system.is_granted(*permission))
                .collect(),
            windows,
        }
    }

    fn is_missing(&self, permission: Permission) -> bool {
        self.missing.contains(&permission)
    }
}

/// The user pressed Start, and the session is now being recorded.
pub struct Started {
    pub live: Arc<LiveRecording>,
    /// In the order in which the user chose them.
    pub windows: Vec<AppWindow>,
}

pub struct Setup {
    services: Services,
    id: SessionId,
    /// `None` until first read.
    snapshot: Option<Snapshot>,
    /// `None` until loaded. After an error no window can be chosen.
    blocked: Option<Result<BlockedApps>>,
    /// In the order in which the user chose them, which is how they are numbered.
    selected: Vec<AppWindow>,
    /// Why an earlier choice was dropped.
    deselected: Option<&'static str>,
    /// The outlines on screen, and where they are.
    outlines: Vec<(Frame, Box<dyn Any>)>,
    /// Whether the session is saved as ready.
    is_ready: bool,
    /// Whether a change to `is_ready` is being saved.
    is_saving: bool,
    save_problem: Option<SharedString>,
    is_starting: bool,
    start_problem: Option<SharedString>,
    is_changing_blocked: bool,
    block_problem: Option<SharedString>,
    /// What the screen around this scrolls with.
    scroll: ScrollHandle,
    _refresh: Task<()>,
}

impl EventEmitter<Started> for Setup {}

impl Setup {
    /// `is_ready` is how the session was saved. The windows chosen then are not known, so
    /// one has to be chosen again.
    pub fn new(
        services: Services,
        id: SessionId,
        is_ready: bool,
        scroll: ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = services.blocked_apps.clone();
        let load = cx.background_spawn(async move { store.load() });
        cx.spawn(async move |this, cx| {
            let blocked = load.await;
            this.update(cx, |this, cx| {
                this.blocked = Some(blocked);
                this.changed(cx);
            })
            .ok();
        })
        .detach();

        let system = services.system.clone();
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                let system = system.clone();
                let snapshot = cx
                    .background_spawn(async move { Snapshot::read(&*system) })
                    .await;
                if this
                    .update(cx, |this, cx| this.refreshed(snapshot, cx))
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        });
        Self {
            services,
            id,
            snapshot: None,
            blocked: None,
            selected: Vec::new(),
            deselected: None,
            outlines: Vec::new(),
            is_ready,
            is_saving: false,
            save_problem: None,
            is_starting: false,
            start_problem: None,
            is_changing_blocked: false,
            block_problem: None,
            scroll,
            _refresh: refresh,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.is_ready
    }

    fn refreshed(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        if self.snapshot.as_ref() != Some(&snapshot) {
            self.snapshot = Some(snapshot);
            self.changed(cx);
        } else if self.save_problem.is_some() {
            // Try again, in case the disk has space now.
            self.save_readiness(cx);
        }
    }

    /// Brings everything that depends on the snapshot, choice or blocked apps up to date.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.check_selected();
        self.update_outlines(cx);
        self.save_readiness(cx);
        cx.notify();
    }

    /// Whether the user may choose this window. False while the exclusions are unknown.
    fn may_select(&self, window: &AppWindow) -> bool {
        matches!(&self.blocked, Some(Ok(blocked)) if blocked.exclusion(&window.app).is_none())
    }

    /// Chooses a window, or takes it back if it was chosen.
    pub fn toggle(&mut self, id: u32, cx: &mut Context<Self>) {
        if let Some(index) = self.selected.iter().position(|window| window.id == id) {
            self.selected.remove(index);
            self.deselected = None;
            self.changed(cx);
            return;
        }
        let window = self
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.windows)
            .find(|window| window.id == id && self.may_select(window));
        // It may have closed, or been excluded, since it was drawn.
        if let Some(window) = window {
            self.selected.push(window.clone());
            self.deselected = None;
            self.changed(cx);
        }
    }

    /// Follows the chosen windows, and drops those that are gone or whose app is excluded.
    fn check_selected(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let mut selected = Vec::new();
        for chosen in &self.selected {
            // macOS can reuse an ID, so the app has to be the same as well.
            let current = snapshot.windows.iter().find(|window| {
                window.id == chosen.id
                    && window.pid == chosen.pid
                    && window.app.bundle_id == chosen.app.bundle_id
            });
            match current {
                None => self.deselected = Some("A window you chose has closed."),
                Some(window) if !self.may_select(window) => {
                    self.deselected =
                        Some("A window you chose belongs to an app that is now excluded.");
                }
                Some(window) => selected.push(window.clone()),
            }
        }
        self.selected = selected;
    }

    fn update_outlines(&mut self, cx: &Context<Self>) {
        let color = theme::colors(cx).link;
        let color = [color.r, color.g, color.b].map(f64::from);
        let mut shown = std::mem::take(&mut self.outlines);
        let on_screen = self.selected.iter().filter(|window| window.is_on_screen);
        self.outlines = on_screen
            .filter_map(|window| {
                let frame = window.frame;
                match shown.iter().position(|(shown, _)| *shown == frame) {
                    Some(index) => Some(shown.swap_remove(index)),
                    None => Some((frame, self.services.system.outline(frame, color)?)),
                }
            })
            .collect();
    }

    /// What the user still has to do before recording can start. Empty when ready.
    fn remaining(&self) -> Vec<String> {
        let (Some(snapshot), Some(blocked)) = (&self.snapshot, &self.blocked) else {
            return vec!["Checking permissions and windows.".into()];
        };
        let mut remaining: Vec<String> = snapshot
            .missing
            .iter()
            .map(|permission| format!("Turn on {}.", name(*permission)))
            .collect();
        if blocked.is_err() {
            remaining.push("The list of blocked apps has to be readable.".into());
        } else {
            if self.selected.is_empty() {
                remaining.push("Choose at least one window.".into());
            }
            let hidden = self.selected.iter().filter(|window| !window.is_on_screen);
            remaining.extend(hidden.map(|window| {
                format!(
                    "Bring “{}” ({}) back on screen, or remove it. It is minimised, hidden or on \
                     another desktop.",
                    ui::window_title(window),
                    window.app.name
                )
            }));
        }
        remaining
    }

    /// Saves whether the session is ready, if that has changed.
    fn save_readiness(&mut self, cx: &mut Context<Self>) {
        let ready = self.remaining().is_empty();
        if self.is_saving || self.is_starting || self.snapshot.is_none() || self.blocked.is_none() {
            return;
        }
        if self.is_ready == ready {
            self.save_problem = None;
            return;
        }
        self.is_saving = true;
        let action = if ready {
            SessionAction::MakeReady
        } else {
            SessionAction::BackToDraft
        };
        let (store, id) = (self.services.store.clone(), self.id);
        let save = cx.background_spawn(async move { store.transition(id, action) });
        cx.spawn(async move |this, cx| {
            let saved = save.await;
            this.update(cx, |this, cx| {
                this.is_saving = false;
                match saved {
                    Ok(()) => {
                        this.is_ready = ready;
                        this.save_problem = None;
                        // Things may have changed in the meantime.
                        this.save_readiness(cx);
                    }
                    // Tried again at the next refresh.
                    Err(error) => this.save_problem = Some(error.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether pressing Start would do something.
    fn can_start(&self) -> bool {
        self.is_ready && !self.is_saving && !self.is_starting && self.remaining().is_empty()
    }

    pub fn begin(&mut self, cx: &mut Context<Self>) {
        if !self.can_start() {
            return;
        }
        // Until this is over, readiness is not saved, so the session stays ready.
        self.is_starting = true;
        self.start_problem = None;
        let (store, id) = (self.services.store.clone(), self.id);
        let system = self.services.system.clone();
        cx.spawn(async move |this, cx| {
            // What is on screen can be a second old.
            let snapshot = cx
                .background_spawn(async move { Snapshot::read(&*system) })
                .await;
            let windows = this.update(cx, |this, cx| {
                let chosen = this.selected.len();
                this.refreshed(snapshot, cx);
                // Never starts with fewer windows than the user was shown.
                if this.remaining().is_empty() && this.selected.len() == chosen {
                    return Some(this.selected.clone());
                }
                this.is_starting = false;
                this.changed(cx);
                None
            });
            let Ok(Some(windows)) = windows else {
                return;
            };
            let executor = cx.background_executor().clone();
            let started = cx
                .background_spawn(async move {
                    let recording = store.start_recording(id)?;
                    Ok(Arc::new(LiveRecording::new(recording, executor.now())))
                })
                .await;
            let live = started.as_ref().ok().cloned();
            let shown = this.update(cx, |this, cx| {
                this.is_starting = false;
                match started {
                    Ok(live) => cx.emit(Started { live, windows }),
                    Err(error) => this.failed_to_start(&error, cx),
                }
            });
            if let (Err(_), Some(live)) = (shown, live) {
                // The user left the screen, so nothing would show that it is recording.
                let now = cx.background_executor().now();
                cx.background_spawn(async move {
                    let _ = live.stop(now);
                    live.save();
                })
                .await;
            }
        })
        .detach();
        cx.notify();
    }

    fn failed_to_start(&mut self, error: &Error, cx: &mut Context<Self>) {
        self.start_problem = Some(error.to_string().into());
        cx.notify();
    }

    fn open_settings(&self, permission: Permission, cx: &mut Context<Self>) {
        // Asking is what puts Demonstral in the list that the page shows.
        let system = self.services.system.clone();
        let request = cx.background_spawn(async move { system.request(permission) });
        cx.spawn(async move |_, cx| {
            request.await;
            cx.update(|cx| cx.open_url(permission.settings_url()));
        })
        .detach();
    }

    fn block(&mut self, app: BlockedApp, cx: &mut Context<Self>) {
        let store = self.services.blocked_apps.clone();
        self.change_blocked(move || store.block(app), cx);
    }

    fn unblock(&mut self, bundle_id: String, cx: &mut Context<Self>) {
        let store = self.services.blocked_apps.clone();
        self.change_blocked(move || store.unblock(&bundle_id), cx);
    }

    fn change_blocked(
        &mut self,
        change: impl FnOnce() -> Result<BlockedApps> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        // The store takes one change at a time.
        if self.is_changing_blocked {
            return;
        }
        self.is_changing_blocked = true;
        let change = cx.background_spawn(async move { change() });
        cx.spawn(async move |this, cx| {
            let changed = change.await;
            this.update(cx, |this, cx| {
                this.is_changing_blocked = false;
                match changed {
                    Ok(blocked) => {
                        this.blocked = Some(Ok(blocked));
                        this.block_problem = None;
                    }
                    Err(error) => this.block_problem = Some(error.to_string().into()),
                }
                this.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    fn permissions(&self, snapshot: &Snapshot, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let rows = Permission::ALL
            .into_iter()
            .enumerate()
            .map(|(index, permission)| {
                let name = name(permission);
                let missing = snapshot.is_missing(permission);
                let row = row(cx)
                    .id(("permission", index))
                    .role(Role::ListItem)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_x(px(12.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .child(text!(id = "name", name)),
                                    )
                                    .child(text!(
                                        id = "status",
                                        if missing {
                                            "! Not allowed"
                                        } else {
                                            "✓ Allowed"
                                        }
                                    )),
                            )
                            .child(
                                div()
                                    .text_color(colors.muted)
                                    .child(text!(id = "reason", reason(permission))),
                            )
                            .when(missing && permission.may_need_relaunch(), |details| {
                                details.child(text!(
                                    id = "relaunch",
                                    "Already turned it on? Quit and reopen Demonstral, because \
                                     macOS may only apply it then."
                                ))
                            }),
                    )
                    .child(
                        ui::secondary_button(
                            "settings",
                            "Open Settings",
                            cx,
                            cx.listener(move |this, _, _, cx| this.open_settings(permission, cx)),
                        )
                        .aria_label(format!("Open Settings for {name}"))
                        .debug_selector(move || format!("settings-{index}")),
                    );
                follow(("permission-part", index), Some(&self.scroll), row)
            });
        section("permissions", "Permissions").child(
            div()
                .id("permission-list")
                .role(Role::List)
                .aria_label("Permissions")
                .children(rows),
        )
    }

    fn windows(&self, snapshot: &Snapshot, blocked: &BlockedApps, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let section =
            section("window", "Windows to record")
                .child(div().max_w(px(640.)).text_color(colors.muted).child(text!(
                "Choose one or more windows, of one app or several. Demonstral outlines them on \
                 screen so that you can check they are the right ones. Choose a window again to \
                 remove it. Nothing on this screen records or takes screenshots."
            )));
        // Without it macOS withholds titles, so windows could not be told apart.
        if snapshot.is_missing(Permission::ScreenRecording) {
            return section.child(text!(
                "Turn on Screen Recording to see the titles of open windows."
            ));
        }

        let is_selected = |id| self.selected.iter().any(|window| window.id == id);
        let mut apps: Vec<(&AppWindow, Vec<&AppWindow>)> = Vec::new();
        let mut excluded: Vec<&str> = Vec::new();
        for window in &snapshot.windows {
            // A minimised window stays listed only if it is chosen.
            if !window.is_on_screen && !is_selected(window.id) {
                continue;
            }
            if blocked.exclusion(&window.app).is_some() {
                if !excluded.contains(&window.app.name.as_str()) {
                    excluded.push(&window.app.name);
                }
                continue;
            }
            match apps.last_mut() {
                Some((first, windows)) if first.app == window.app => windows.push(window),
                _ => apps.push((window, vec![window])),
            }
        }

        let list = if apps.is_empty() {
            div()
                .child(text!(
                    "No windows to choose from. Open the app you want to show."
                ))
                .into_any_element()
        } else {
            div()
                .id("window-list")
                .role(Role::Group)
                .aria_label("Windows to record")
                .flex()
                .flex_col()
                .gap(px(24.))
                .children(
                    apps.into_iter()
                        .map(|(first, windows)| self.app(first, &windows, cx)),
                )
                .into_any_element()
        };
        section
            .children(
                self.deselected
                    .map(|reason| ui::notice("deselected", "Check your choice", reason, cx)),
            )
            .child(list)
            .children((!excluded.is_empty()).then(|| {
                div().text_color(colors.muted).child(text!(
                    id = "excluded",
                    format!("Not listed, because excluded: {}.", excluded.join(", "))
                ))
            }))
            .child(div().max_w(px(640.)).text_color(colors.muted).child(text!(
                "Minimised windows and windows on other desktops are not listed."
            )))
    }

    /// One app and its windows.
    fn app(&self, first: &AppWindow, windows: &[&AppWindow], cx: &Context<Self>) -> AnyElement {
        let name = first.app.name.clone();
        let block = first.app.bundle_id.clone().map(|bundle_id| {
            let app = BlockedApp {
                bundle_id: bundle_id.clone(),
                name: name.clone(),
            };
            ui::secondary_button(
                "block",
                "Block app",
                cx,
                cx.listener(move |this, _, _, cx| this.block(app.clone(), cx)),
            )
            .aria_label(format!("Block {name}"))
            .debug_selector(move || format!("block-{bundle_id}"))
        });
        div()
            // Two copies of an app can be running, each with its own windows.
            .id(("app", first.id as usize))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(follow(
                "name-part",
                Some(&self.scroll),
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .child(text!(id = "name", name.clone())),
                    )
                    .children(block),
            ))
            .children(windows.iter().map(|window| self.window(window, cx)))
            .into_any_element()
    }

    fn window(&self, window: &AppWindow, cx: &Context<Self>) -> AnyElement {
        let colors = theme::colors(cx);
        let ring = ui::focus_ring(cx);
        let id = window.id;
        let index = self.selected.iter().position(|window| window.id == id);
        let is_selected = index.is_some();
        let title = ui::window_title(window);
        let row = div()
            .id(("window", id as usize))
            .role(Role::CheckBox)
            .aria_label(format!("{title}, {}", window.app.name))
            .aria_toggled(if is_selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .focusable()
            .tab_stop(true)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .px(px(16.))
            .py(px(12.))
            .border_1()
            .border_color(if is_selected {
                colors.link
            } else {
                colors.muted
            })
            .rounded(px(TOKENS.radius.control))
            .cursor_pointer()
            .focus_visible(move |style| style.shadow(ring))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(id, cx)))
            .debug_selector(move || format!("window-{id}"))
            .child(div().min_w_0().truncate().child(text!(id = "title", title)))
            .when_some(index, |row, index| {
                row.child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::BOLD)
                        .text_color(colors.link)
                        .child(text!(
                            id = "selected",
                            format!("✓ Selected, window {}", index + 1)
                        )),
                )
            });
        follow(("window-part", id as usize), Some(&self.scroll), row).into_any_element()
    }

    fn start(&self, cx: &Context<Self>) -> Div {
        let remaining = self.remaining();
        let lead = if remaining.is_empty() {
            format!("Setup is complete. {}", recording_availability())
        } else {
            "Before you can start:".into()
        };
        section("start", "Start recording")
            .child(div().max_w(px(640.)).child(text!(
                "While recording is active, Demonstral looks at the chosen window in use about \
                 twice a second and keeps up to 3 recent frames in memory. This lets it show what was \
                 there before you clicked. Frames that are not used as evidence are never \
                 written to disk. Those that are can show private information, including text \
                 you typed."
            )))
            .children(
                self.save_problem
                    .clone()
                    .map(|problem| ui::notice("save-problem", "Not saved", problem, cx)),
            )
            .children(
                self.start_problem
                    .clone()
                    .map(|problem| ui::notice("start-problem", "Not started", problem, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(text!(id = "lead", lead))
                    .children(
                        remaining
                            .into_iter()
                            .enumerate()
                            .map(|(index, item)| text!(id = ("item", index), format!("• {item}"))),
                    ),
            )
            .child(div().flex().child(follow("start-part", Some(&self.scroll), if self.can_start() {
                ui::primary_button(
                    "start-button",
                    "Start recording",
                    cx,
                    cx.listener(|this, _, _, cx| this.begin(cx)),
                )
                .debug_selector(|| "start".into())
            } else {
                ui::unavailable_button("start-button", "Start recording", cx)
            })))
    }

    fn excluded_apps(&self, blocked: &BlockedApps, cx: &Context<Self>) -> Div {
        let colors = theme::colors(cx);
        let built_in: Vec<_> = BUILT_IN.iter().map(|app| app.name).collect();
        let users = blocked.apps().iter().enumerate().map(|(index, app)| {
            let bundle_id = app.bundle_id.clone();
            let row = row(cx)
                .id(("blocked", index))
                .role(Role::ListItem)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(text!(id = "name", app.name.clone())),
                )
                .child(
                    ui::secondary_button(
                        "unblock",
                        "Unblock",
                        cx,
                        cx.listener(move |this, _, _, cx| this.unblock(bundle_id.clone(), cx)),
                    )
                    .aria_label(format!("Unblock {}", app.name))
                    .debug_selector(move || format!("unblock-{index}")),
                );
            follow(("blocked-part", index), Some(&self.scroll), row)
        });
        section("excluded-apps", "Excluded apps")
            .child(div().max_w(px(640.)).child(text!(
                id = "built-in",
                format!(
                    "Always excluded, and cannot be removed: {}.",
                    built_in.join(", ")
                )
            )))
            .child(div().max_w(px(640.)).text_color(colors.muted).child(text!(
                "To exclude another app in every demonstration, open it and choose Block \
                         app in the list above."
            )))
            .children(
                self.block_problem
                    .clone()
                    .map(|problem| ui::notice("block-problem", "Not changed", problem, cx)),
            )
            .children((!blocked.apps().is_empty()).then(|| {
                div()
                    .id("blocked-list")
                    .role(Role::List)
                    .aria_label("Apps you blocked")
                    .children(users)
            }))
    }
}

fn section(id: &'static str, title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(ui::heading(id, 2, title))
}

fn row(cx: &Context<Setup>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .py(px(12.))
        .border_t_1()
        .border_color(theme::colors(cx).border)
}

fn name(permission: Permission) -> &'static str {
    match permission {
        Permission::ScreenRecording => "Screen Recording",
        Permission::Accessibility => "Accessibility",
        Permission::InputMonitoring => "Input Monitoring",
    }
}

fn reason(permission: Permission) -> &'static str {
    match permission {
        Permission::ScreenRecording => {
            "To take screenshots of the windows you choose, and to read window titles. System \
             Settings may call it Screen & System Audio Recording; Demonstral never records audio."
        }
        Permission::Accessibility => {
            "To name the control you click or move to, to note where text may be entered but never \
             what is typed, and to notice password fields so that recording can be suspended."
        }
        Permission::InputMonitoring => {
            "To notice clicks, drags and scrolling in the windows you choose. Demonstral never \
             listens to the keyboard."
        }
    }
}

/// Why the list of blocked apps cannot be used, and what to do about it.
fn unreadable(error: &Error) -> String {
    let mut message = format!(
        "No window can be chosen, because Demonstral cannot tell which apps you blocked. {error}"
    );
    if matches!(error, Error::Damaged(_)) {
        message.push_str(
            " To start again with an empty list, delete blocked-apps.json from Library/Application \
             Support/Demonstral in your home folder, then open this demonstration again.",
        );
    }
    message
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = div().flex().flex_col().gap(px(32.));
        let (Some(snapshot), Some(blocked)) = (&self.snapshot, &self.blocked) else {
            return screen;
        };
        // Each is a region, so that the focus stays near when a window or a blocked app goes.
        let screen = screen.child(region("permissions-region", self.permissions(snapshot, cx)));
        match blocked {
            Ok(blocked) => screen
                .child(region(
                    "windows-region",
                    self.windows(snapshot, blocked, cx),
                ))
                .child(region("start-region", self.start(cx)))
                .child(region("excluded-region", self.excluded_apps(blocked, cx))),
            Err(error) => screen
                .child(ui::notice(
                    "unreadable",
                    "Can't read the blocked apps",
                    unreadable(error),
                    cx,
                ))
                .child(self.start(cx)),
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
