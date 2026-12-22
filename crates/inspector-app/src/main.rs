mod state;
mod views;

use gpui::{
    AppContext as _, Bounds, Global, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px,
    size,
};
use gpui_component::{Root, Theme, ThemeMode};
use inspector_adb::InspectorSession;
use state::InspectorApp;
use std::sync::Arc;

#[derive(Default)]
pub struct ActiveSessionGlobal(pub Option<Arc<InspectorSession>>);

impl Global for ActiveSessionGlobal {}

fn main() {
    let app = gpui_platform::application().with_quit_mode(QuitMode::LastWindowClosed);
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
        Theme::change(ThemeMode::Dark, None, cx);
        cx.activate(true);

        let bounds = Bounds::centered(None, size(px(1380.0), px(860.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Android UI Inspector".into()),
                ..Default::default()
            }),
            focus: true,
            show: true,
            ..Default::default()
        };

        let opening = cx.open_window(options, |window, cx| {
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
    });
}
