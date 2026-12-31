mod state;
mod views;

use gpui::{
    App, AppContext as _, Bounds, Global, KeyBinding, Menu, MenuItem, QuitMode, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, actions, point, px, size,
};
use gpui_component::Root;
use inspector_adb::InspectorSession;
use state::InspectorApp;
use std::sync::Arc;

actions!(inspector_app, [Quit]);

const DEFAULT_WINDOW_WIDTH: f32 = 1380.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 860.0;
const MIN_WINDOW_WIDTH: f32 = 960.0;
const MIN_WINDOW_HEIGHT: f32 = 640.0;

#[derive(Default)]
pub struct ActiveSessionGlobal(pub Option<Arc<InspectorSession>>);

impl Global for ActiveSessionGlobal {}

fn open_main_window(cx: &mut App) {
    let bounds = Bounds::centered(
        None,
        size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
        titlebar: Some(TitlebarOptions {
            title: Some("Android UI Inspector".into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(14.0), px(15.0))),
        }),
        window_background: if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        focus: true,
        show: true,
        ..Default::default()
    };

    let opening = cx.open_window(options, |window, cx| {
        #[cfg(target_os = "macos")]
        window.on_window_should_close(cx, |window, cx| {
            let cur_id = window.window_handle().window_id();
            let other = cx.windows().into_iter().find(|h| h.window_id() != cur_id);
            if let Some(other_win) = other {
                // Keep event pump & active probe session alive while keeping standalone windows
                // (Network / ADB) visible instead of hiding the entire app.
                window.minimize_window();
                cx.defer(move |cx| {
                    let _ = other_win.update(cx, |_, w, cx| {
                        w.activate_window();
                        cx.activate(true);
                    });
                });
                false
            } else {
                // Single window open: close and quit cleanly.
                cx.quit();
                true
            }
        });
        window.activate_window();
        let view = cx.new(|cx| InspectorApp::new(window, cx));
        cx.new(|cx| Root::new(view, window, cx))
    });

    cx.spawn(async move |cx| match opening.await {
        Ok(_) => {
            cx.update(|cx| cx.activate(true));
        }
        Err(err) => {
            eprintln!("[inspector-app] failed to open window: {err:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

fn main() {
    let app = gpui_platform::application().with_quit_mode(QuitMode::Default);
    app.on_reopen(|cx| {
        if let Some(handle) = cx.windows().first().copied() {
            let _ = handle.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            });
        } else {
            open_main_window(cx);
        }
    });
    app.run(|cx| {
        cx.set_global(ActiveSessionGlobal::default());
        cx.on_app_quit(|cx| {
            let session = cx
                .try_global::<ActiveSessionGlobal>()
                .and_then(|g| g.0.clone());
            async move {
                if let Some(s) = session {
                    s.close_sync();
                }
            }
        })
        .detach();
        gpui_component::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        #[cfg(target_os = "macos")]
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Android UI Inspector".into(),
            items: vec![MenuItem::action("退出 Android UI Inspector", Quit)],
            disabled: false,
        }]);
        cx.activate(true);

        open_main_window(cx);
    });
}
