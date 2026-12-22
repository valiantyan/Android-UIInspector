mod state;
mod views;

use gpui::{
    AppContext as _, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, Theme, ThemeMode};
use state::InspectorApp;

fn main() {
    let app = gpui_platform::application().with_quit_mode(QuitMode::LastWindowClosed);
    app.run(|cx| {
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
                eprintln!("[inspector-app] window opened and activated");
                let _ = cx.update(|cx| cx.activate(true));
            }
            Err(err) => {
                eprintln!("[inspector-app] failed to open window: {err:#}");
                let _ = cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
