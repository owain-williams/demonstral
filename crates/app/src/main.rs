//! Demonstral desktop app: presentation only. Capture lives in `demonstral-platform`.

mod assets;
mod capture;
mod diagnostics;
mod focus;
mod library;
mod new_demonstration;
mod recorder;
mod review;
mod sampling;
mod scope;
mod scrolling;
mod session_view;
mod setup;
mod system;
mod text_input;
mod theme;
mod ui;
mod workspace;

use std::sync::Arc;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};

use demonstral_storage::{BlockedAppsStore, SessionStore, sessions_dir, settings_dir};

use crate::{
    assets::BrandAssets,
    system::{Mac, Services},
    workspace::Workspace,
};

actions!(demonstral, [Quit]);

fn main() {
    diagnostics::hide_panic_messages();
    let Some(home) = std::env::home_dir() else {
        eprintln!("Demonstral could not find your home folder, where it keeps recordings.");
        std::process::exit(1);
    };
    let services = Services {
        store: SessionStore::new(sessions_dir(&home)),
        blocked_apps: BlockedAppsStore::new(settings_dir(&home)),
        system: Arc::new(Mac),
    };

    gpui_platform::application()
        .with_assets(BrandAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.text_system()
                .add_fonts(assets::fonts())
                .expect("the bundled fonts are checked by a test");

            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            bind_keys(cx);
            cx.set_menus([
                Menu::new("Demonstral").items([MenuItem::action("Quit Demonstral", Quit)]),
                Menu::new("File").items([MenuItem::action("New Demonstration", workspace::New)]),
                Menu::new("Edit").items([
                    MenuItem::action("Undo", workspace::Undo),
                    MenuItem::action("Redo", workspace::Redo),
                ]),
            ]);

            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let opening = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(560.), px(400.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Demonstral".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| cx.new(|cx| Workspace::new(services, window, cx)),
            );
            cx.spawn(async move |cx| {
                if let Err(error) = opening.await {
                    eprintln!("Demonstral could not open its window: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}

fn bind_keys(cx: &mut App) {
    // First, so that every other binding for the same key comes before these.
    cx.bind_keys(scrolling::key_bindings());
    cx.bind_keys(workspace::key_bindings());
    cx.bind_keys(text_input::key_bindings());
    cx.bind_keys(new_demonstration::key_bindings());
    cx.bind_keys(review::key_bindings());
    cx.bind_keys(recorder::key_bindings());
}
