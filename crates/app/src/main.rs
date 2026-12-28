//! Demonstral desktop app: presentation only. Capture lives in `demonstral-platform`.

mod assets;
mod library;
mod theme;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions, WindowBounds,
    WindowOptions, actions, prelude::*, px, size,
};

use crate::{assets::BrandAssets, library::Library};

actions!(demonstral, [Quit]);

fn main() {
    gpui_platform::application()
        .with_assets(BrandAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            cx.text_system()
                .add_fonts(assets::fonts())
                .expect("the bundled fonts are checked by a test");

            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus([
                Menu::new("Demonstral").items([MenuItem::action("Quit Demonstral", Quit)])
            ]);

            let bounds = Bounds::centered(None, size(px(960.), px(640.)), cx);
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
                |window, cx| cx.new(|cx| Library::new(window, cx)),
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
