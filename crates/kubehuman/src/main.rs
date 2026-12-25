//! kubehuman: a read-only Kubernetes viewer for humans.

mod about;
mod app;
mod assets;
mod browse;
mod clipboard;
mod cron_timeline;
mod editor;
mod forward;
mod info;
mod input;
mod keys;
mod logs;
mod manage;
mod nav;
mod pages;
mod rollout;
mod scrollbar;
mod sessions;
mod settings;
mod shell;
#[cfg(feature = "screenshot")]
mod shot;
mod terminal;
mod theme;
mod tray;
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
    // Logs never include values; only names and error kinds are logged. The terminal
    // crates log what a shell printed, so they're off at every level (exec X11).
    let filter = ["alacritty_terminal=off", "vte=off"].iter().fold(
        tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        |f, d| f.add_directive(d.parse().expect("valid directive")),
    );
    tracing_subscriber::fmt().with_env_filter(filter).init();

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
        terminal::bind_keys(cx);
        keys::bind_keys(cx);
        // Closing the window drops its view and stops its work. The app quits too,
        // unless Keep in Dock is set (read from disk: the view that saved it is gone).
        cx.on_window_closed(|cx, _| {
            if !settings::Settings::load().keep_running {
                cx.quit();
            }
        })
        .detach();
        // menu-bar MB1–MB3: the menu bar icon's clicks.
        if let Some(mut events) = tray::install() {
            let tray_backend = backend.clone();
            cx.spawn(async move |cx| {
                use futures::StreamExt;
                while let Some(event) = events.next().await {
                    let backend = tray_backend.clone();
                    cx.update(|cx| on_tray_event(event, backend, cx));
                }
            })
            .detach();
        }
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

/// menu-bar MB2, MB3: handles a click in the menu bar icon's menu.
fn on_tray_event(event: tray::Event, backend: Rc<kh_kube::Backend>, cx: &mut App) {
    match event {
        tray::Event::Quit => cx.quit(),
        tray::Event::Open => {
            if cx.windows().is_empty() {
                open_main_window(backend, cx).detach_and_log_err(cx);
            }
            cx.activate(true);
        }
        tray::Event::Pick(name) => {
            let view = cx
                .windows()
                .into_iter()
                .find_map(|w| w.downcast::<app::KubeHuman>());
            if let Some(view) = view {
                // Same as the picker (M10); the view re-syncs the menu as it renders.
                let _ = view.update(cx, |this, window, cx| this.pick_context(name, window, cx));
                return;
            }
            // No window: set kubectl's context, so the next window starts on it (R1).
            cx.spawn(async move |cx| {
                let n = name.clone();
                let res = cx
                    .background_executor()
                    .spawn(async move { kh_kube::kubeconfig::use_context(&n) })
                    .await;
                match res {
                    Ok(()) => tray::set_current(&name),
                    Err(e) => tracing::warn!(context = %name, kind = ?e.kind, "kubectl context not switched"),
                }
            })
            .detach();
        }
    }
}
