mod app;
mod browser_downloads;
mod browser_engine;
mod browser_tabs;
mod browser_types;
mod browser_view;
mod cli;
mod content_sort;
mod csp_view;
mod events_view;
mod mods_view;
mod nav;
mod online_view;
mod replays_view;
mod setups_view;
mod text_input;
mod theme;
mod widgets;

use gpui::{
    App, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowOptions, actions,
    prelude::*, px, size,
};

actions!(cm, [Quit]);

fn main() {
    // Chromium child processes must be dispatched before the app's CLI parser.
    if let Some(code) = browser_engine::subprocess_exit() {
        std::process::exit(code);
    }
    // `cm-rs <command> ...` runs the command-line tools instead of the GUI.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        std::process::exit(cli::run(&args));
    }

    let runtime = match browser_engine::BrowserRuntime::initialize() {
        Ok(runtime) => Some(std::rc::Rc::new(runtime)),
        Err(error) => {
            eprintln!("Embedded browser unavailable: {error:#}");
            None
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        if let Some(runtime) = runtime {
            let pump = runtime.clone();
            let timer = cx.background_executor().clone();
            cx.spawn(async move |_cx| {
                loop {
                    pump.pump();
                    timer.timer(pump.next_pump_delay()).await;
                }
            })
            .detach();
            cx.on_app_quit(move |_| {
                runtime.shutdown();
                async {}
            })
            .detach();
        }
        text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::load("secondary-q", Box::new(Quit), None, false, None, cx).unwrap(),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _window_id| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Content Manager (Rust)".into()),
                    ..Default::default()
                }),
                app_id: Some("cm-rs".into()),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    #[allow(unused_mut)]
                    let mut app = app::CmApp::new(cx);
                    #[cfg(target_os = "linux")]
                    app.start_pad_nav(window, cx);
                    app.focus_root(window, cx);
                    app
                })
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = open.await {
                eprintln!("failed to open window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
