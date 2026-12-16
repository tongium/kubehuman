//! kubehuman: a read-only Kubernetes viewer for humans.

mod about;
mod app;
mod assets;
mod browse;
mod clipboard;
mod cron_timeline;
mod editor;
mod info;
mod input;
mod keys;
mod logs;
mod manage;
mod nav;
mod pages;
mod scrollbar;
mod settings;
#[cfg(feature = "screenshot")]
mod shot;
mod theme;
mod ui;
mod usage;
mod view;
mod volumes;

use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px,
    size,
};
use gpui_platform::application;

fn main() {
    // Logs never include values; only names and error kinds are logged.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();

    // Apps opened from Finder get a minimal PATH; cloud login plugins live elsewhere.
    if let Some(path) = kh_kube::shell::login_shell_path() {
        // SAFETY: no other threads exist yet.
        unsafe { std::env::set_var("PATH", path) };
    }

    let backend = match kh_kube::Backend::new() {
        Ok(b) => Rc::new(b),
        Err(e) => {
            eprintln!("kubehuman: could not start the network runtime: {e}");
            std::process::exit(1);
        }
    };

    let app = application().with_assets(assets::Assets);
    // Spec UI: with Keep in Dock, clicking the Dock icon opens a fresh window.
    let reopen_backend = backend.clone();
    app.on_reopen(move |cx| {
        if cx.windows().is_empty() {
            open_main_window(reopen_backend.clone(), cx).detach_and_log_err(cx);
        }
        cx.activate(true);
    });
    app.run(move |cx: &mut App| {
        about::set_app_icon();
        input::bind_keys(cx);
        editor::bind_keys(cx);
        keys::bind_keys(cx);
        // Closing the window drops its view and stops its work. The app quits too,
        // unless Keep in Dock is set (read from disk: the view that saved it is gone).
        cx.on_window_closed(|cx, _| {
            if !settings::Settings::load().keep_running {
                cx.quit();
            }
        })
        .detach();
        let opening = open_main_window(backend.clone(), cx);
        #[allow(unused_variables)]
        cx.spawn(async move |cx| {
            let handle = opening.await?;
            #[cfg(feature = "screenshot")]
            shot::run(handle, cx).await?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

/// Opens the main KubeHuman window.
fn open_main_window(
    backend: Rc<kh_kube::Backend>,
    cx: &mut App,
) -> gpui::Task<anyhow::Result<gpui::WindowHandle<app::KubeHuman>>> {
    let bounds = Bounds::centered(None, size(px(1240.), px(780.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("KubeHuman".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(15.))),
            }),
            window_min_size: Some(size(px(900.), px(560.))),
            // The top bar moves the window itself (view.rs), so a drag in the search
            // field selects text instead of moving the window.
            app_owns_titlebar_drag: true,
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| app::KubeHuman::new(backend, window, cx)),
    )
}
