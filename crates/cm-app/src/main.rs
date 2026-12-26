mod app;
mod apps_view;
mod browser_downloads;
mod browser_engine;
mod browser_tabs;
mod browser_types;
mod browser_view;
mod cli;
mod content_sort;
mod csp_view;
mod drive_grid;
mod events_view;
mod icons;
mod ipc;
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

#[cfg(not(feature = "inspector"))]
actions!(cm, [Quit]);
#[cfg(feature = "inspector")]
actions!(cm, [Quit, ToggleInspector]);

fn main() {
    // Chromium child processes must be dispatched before the app's CLI parser.
    if let Some(code) = browser_engine::subprocess_exit() {
        std::process::exit(code);
    }
    // `cm-rs acmanager://...` opens the GUI on that invite/mod link (or forwards to a running instance).
    // Any other argument runs the command-line tools instead of the GUI.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let initial_uri = match args.as_slice() {
        [] => None,
        [raw] if ac_core::uri::is_uri(raw) => match ac_core::uri::parse(raw) {
            Ok(parsed) => {
                if ipc::try_forward(raw) {
                    std::process::exit(0);
                }
                Some(parsed)
            }
            Err(e) => {
                eprintln!("error: {e:#}");
                std::process::exit(1);
            }
        },
        _ => std::process::exit(cli::run(&args)),
    };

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
            #[cfg(feature = "inspector")]
            KeyBinding::load(
                "secondary-shift-i",
                Box::new(ToggleInspector),
                None,
                false,
                None,
                cx,
            )
            .unwrap(),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        #[cfg(feature = "inspector")]
        {
            cx.on_action(|_: &ToggleInspector, cx| {
                if let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) {
                    let _ = window.update(cx, |_, window, cx| window.toggle_inspector(cx));
                }
            });
            cx.set_inspector_renderer(Box::new(|inspector, window, cx| {
                use gpui::{FontWeight, div};
                let picking = inspector.is_picking();
                let active_label = match inspector.active_element_id() {
                    Some(id) => format!(
                        "{}:{} (#{})",
                        id.path.source_location.file(),
                        id.path.source_location.line(),
                        id.instance_id,
                    ),
                    None => "Click an element to inspect".to_string(),
                };
                let mut body = div()
                    .id("gpui-inspector-panel")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .min_w(px(300.))
                    .max_w(px(460.))
                    .bg(theme::surface())
                    .border_l_1()
                    .border_color(theme::border())
                    .text_color(theme::text())
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Element Inspector"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(
                                        widgets::button(
                                            "inspector-pick",
                                            if picking { "Picking…" } else { "Pick" },
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_picking();
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        widgets::button("inspector-close", "Close").on_click(
                                            |_event, window, cx| window.toggle_inspector(cx),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded(px(theme::RADIUS_SM))
                            .bg(theme::surface())
                            .border_1()
                            .border_color(theme::border())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_middle()
                            .child(active_label),
                    );
                for el in inspector.render_inspector_states(window, cx) {
                    body = body.child(el);
                }
                body.into_any_element()
            }));
        }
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
            move |window, cx| {
                cx.new(|cx| {
                    #[allow(unused_mut)]
                    let mut app = app::CmApp::new(cx);
                    #[cfg(target_os = "linux")]
                    app.start_pad_nav(window, cx);
                    app.start_uri_listener(window, cx);
                    if let Some(uri) = initial_uri {
                        app.handle_uri(uri, window, cx);
                    }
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
