use gpui::{App, AppContext as _, KeyBinding, Menu, MenuItem, QuitMode, actions};
use gpui_component::Root;
use inspector_app::{ActiveSessionGlobal, platform, state::InspectorApp};

actions!(inspector_app, [Quit]);

fn open_main_window(cx: &mut App) {
    let options = platform::main_window_options(cx);

    let opening = cx.open_window(options, |window, cx| {
        #[cfg(target_os = "macos")]
        window.on_window_should_close(cx, |window, cx| {
            let cur_id = window.window_handle().window_id();
            // Only intercept main window close while another *visible* standalone window is open;
            // hidden cached Network / ADB windows (`orderOut:`) must not prevent cleanly quitting.
            let other = cx.windows().into_iter().find(|h| {
                h.window_id() != cur_id
                    && h.update(cx, |_, w, _| platform::is_window_visible(w))
                        .unwrap_or(false)
            });
            if let Some(other_win) = other {
                // Keep event pump & active probe session alive while keeping visible standalone
                // windows (Network / ADB) open instead of hiding the entire app.
                window.minimize_window();
                cx.defer(move |cx| {
                    let _ = other_win.update(cx, |_, w, cx| {
                        w.activate_window();
                        cx.activate(true);
                    });
                });
                false
            } else {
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
