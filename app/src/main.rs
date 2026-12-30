//! rest-manager: a native REST client that works on Postman's own files. One GPUI Fast window, no
//! web view, built the way gcp-log-explorer is. Collections and environments are kept as the JSON
//! Postman exports (`crates/postman-collection`); requests and their scripts run in
//! `crates/rest-engine`, async on a tokio runtime beside GPUI's executor (`crates/gpui-tokio`).

// Windows: a release build opens no console window beside its own (a debug build keeps it, for logs).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod code_edit;
mod cookies;
mod curl;
mod json;
mod line_edit;
mod migration;
mod reload;
mod request;
mod response;
mod scrollbar;
mod selectable;
mod sidebar;
mod store;
mod tab;
mod theme;
mod ui;
mod widgets;

use gpui::{App, Bounds, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, point, prelude::*, px, size};

fn menus() -> Vec<Menu> {
    vec![
        Menu { name: "REST Manager".into(), items: vec![MenuItem::action("Quit REST Manager", app::Quit)], disabled: false },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Request", app::NewTab),
                MenuItem::action("Import Postman Files…", app::Import),
                MenuItem::action("Migrate from a Postman Account…", app::MigratePostman),
                MenuItem::action("Reload from Disk", app::Reload),
                MenuItem::separator(),
                MenuItem::action("Save", app::SaveTab),
                MenuItem::action("Close Tab", app::CloseTab),
                MenuItem::action("Close All Tabs", app::CloseAllTabs),
            ],
            disabled: false,
        },
        Menu {
            name: "Request".into(),
            items: vec![MenuItem::action("Send", app::SendRequest), MenuItem::action("Edit the Address", app::FocusUrl)],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Find a Request or Command…", app::CommandPalette),
                MenuItem::action("Search the Open Tabs…", app::SearchTabs),
                MenuItem::action("Toggle Sidebar", app::ToggleSidebar),
                MenuItem::action("Toggle Console", app::ToggleConsole),
                MenuItem::separator(),
                MenuItem::action("Next Tab", app::NextTab),
                MenuItem::action("Previous Tab", app::PreviousTab),
            ],
            disabled: false,
        },
    ]
}

fn main() {
    gpui_platform::application().with_assets(assets::Assets).run(|cx: &mut App| {
        // Before anything spawns a request.
        gpui_tokio::init(cx);
        cx.text_system().add_fonts(assets::fonts()).expect("bundled fonts");
        app::init(cx);
        cx.set_menus(menus());
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        // The window opens on the next turn of the loop: the task is the request.
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(900.), px(560.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("REST Manager".into()),
                    // macOS: the window's content runs under the title bar, as Zed's does, and the
                    // app's own bar sits beside the traffic lights. Elsewhere the system draws
                    // its title bar above it.
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: Some(point(px(12.), px(11.))),
                }),
                app_id: Some("rest-manager".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| app::Workspace::new(window, cx)),
        );
        cx.spawn(async move |_| {
            window.await.expect("window");
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
