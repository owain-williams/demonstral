//! Demonstral desktop app.

mod assets;
mod library;
mod theme;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};

use crate::{assets::BrandAssets, library::Library};

actions!(demonstral, [Quit, CloseWindow]);

fn main() {
    gpui_platform::application()
        .with_assets(BrandAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            assets::load_fonts(cx);

            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-w", CloseWindow, None),
            ]);
            cx.set_menus([
                Menu::new("Demonstral").items([MenuItem::action("Quit Demonstral", Quit)]),
                Menu::new("Window").items([MenuItem::action("Close Window", CloseWindow)]),
            ]);

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1080.), px(720.)),
                    cx,
                ))),
                window_min_size: Some(size(px(720.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Demonstral".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let window =
                cx.open_window(options, |window, cx| cx.new(|cx| Library::new(window, cx)));
            cx.spawn(async move |cx| {
                // Without its window the app would run on with nothing to show.
                if let Err(error) = window.await {
                    eprintln!("the library window could not be opened: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
