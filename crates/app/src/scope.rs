//! The windows that are being recorded, as everything that describes them to the recording uses
//! them.

use std::sync::{Arc, Mutex, MutexGuard};

use demonstral_engine::{Scope, WindowContext};
use demonstral_platform::AppWindow;

/// In the order in which the user chose them. Clones share the same list, which only grows.
#[derive(Clone)]
pub struct Windows(Arc<Mutex<Vec<AppWindow>>>);

impl Windows {
    pub fn new(windows: Vec<AppWindow>) -> Self {
        Self(Arc::new(Mutex::new(windows)))
    }

    pub fn all(&self) -> Vec<AppWindow> {
        self.lock().clone()
    }

    pub fn add(&self, window: AppWindow) {
        self.lock().push(window);
    }

    /// How to refer to one of them, with the title that it has now. `None` if it is not one of
    /// them.
    pub fn context(&self, id: u32, title: Option<String>) -> Option<WindowContext> {
        let windows = self.lock();
        let index = windows.iter().position(|window| window.id == id)?;
        Some(context(&windows[index], title, index))
    }

    /// What a screenshot of the window with this context shows.
    pub fn scope(&self, context: &WindowContext) -> Option<Scope> {
        let index = usize::try_from(context.number).ok()?.checked_sub(1)?;
        Some(Scope::Window(self.lock().get(index)?.id))
    }

    /// How to refer to one that is about to be added.
    pub fn context_of_new(&self, window: &AppWindow) -> WindowContext {
        context(window, window.title.clone(), self.lock().len())
    }

    fn lock(&self) -> MutexGuard<'_, Vec<AppWindow>> {
        self.0.lock().expect("nothing panics while holding this")
    }
}

fn context(window: &AppWindow, title: Option<String>, index: usize) -> WindowContext {
    WindowContext {
        app: Some(window.app.name.clone()),
        title,
        number: u32::try_from(index).unwrap_or(u32::MAX - 1) + 1,
    }
}
