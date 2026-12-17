//! Standalone popup WebViews. No new Tauri permissions for the remote page.
use super::{automation, policy};
use tauri::webview::{NewWindowFeatures, NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

const BAR: f64 = 42.0;

pub fn create(
    app: &AppHandle,
    owner: &str,
    opener: &str,
    origin: &str,
    features: NewWindowFeatures,
) -> NewWindowResponse<tauri::Wry> {
    let Some(parent) = opener.strip_prefix("resource-browser-") else {
        return NewWindowResponse::Deny;
    };
    let tab = format!("native_{}", uuid::Uuid::new_v4().simple());
    let label = format!("resource-browser-{tab}");
    let nav = label.clone();
    let nested = label.clone();
    let nested_owner = owner.to_owned();
    let nested_app = app.clone();
    let loaded = tab.clone();
    if automation()
        .register_popup(owner, parent, &tab, origin)
        .is_err()
    {
        return NewWindowResponse::Deny;
    }
    // Return an empty related view. The browser supplies navigation, opener
    // and request body; loading the URL ourselves would lose that context.
    let result = WebviewWindowBuilder::new(
        app,
        &label,
        WebviewUrl::External("about:blank".parse().unwrap()),
    )
    .window_features(features)
    .title(origin)
    .min_inner_size(380., 200.)
    .on_navigation(move |url| {
        if url.as_str() == "about:blank" {
            return true;
        }
        policy::page_origin(url.as_str()).is_ok()
            && automation().allow_navigation(&nav, Some(url.as_str()))
    })
    .on_page_load(move |_, event| {
        if matches!(event.event(), PageLoadEvent::Finished) {
            automation().popup_loaded(&loaded, event.url().as_str());
        }
    })
    .on_new_window(move |url, features| {
        let Ok(target) = policy::page_origin(url.as_str()) else {
            return NewWindowResponse::Deny;
        };
        if !automation().allow_native_popup(&nested, &target) {
            return NewWindowResponse::Deny;
        }
        create(&nested_app, &nested_owner, &nested, &target, features)
    })
    .build();
    let window = match result {
        Ok(w) => w,
        Err(_) => {
            // The engine can still handle the original request manually.
            automation().popup_destroyed(&tab);
            return NewWindowResponse::Allow;
        }
    };
    let events = app.clone();
    let event_tab = tab.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Destroyed => automation().popup_destroyed(&event_tab),
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            layout(&events, &event_tab)
        }
        _ => {}
    });
    // Never synchronously create a second WebView inside NewWindowRequested.
    let app = app.clone();
    let ui = owner.to_owned();
    std::thread::spawn(move || {
        let Some(ui_url) = app.get_webview(&ui).and_then(|v| v.url().ok()) else {
            return;
        };
        let Some(parent) = app.get_window(&label) else {
            return;
        };
        let locale = crate::store::load_settings().locale;
        let locale = if locale
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            locale
        } else {
            String::new()
        };
        let toolbar = WebviewBuilder::new(
            format!("popup-controls-{tab}"),
            WebviewUrl::App(format!("index.html#/browser-controls/{locale}").into()),
        )
        .on_navigation(move |url| {
            url.scheme() == ui_url.scheme()
                && url.host_str() == ui_url.host_str()
                && url.port_or_known_default() == ui_url.port_or_known_default()
                && url
                    .fragment()
                    .is_some_and(|hash| hash.starts_with("/browser-controls/"))
        })
        .on_new_window(|_, _| NewWindowResponse::Deny);
        if parent
            .add_child(
                toolbar,
                LogicalPosition::new(0., 0.),
                LogicalSize::new(380., BAR),
            )
            .is_ok()
        {
            if let Some(view) = app.get_webview(&label) {
                let _ = view.set_auto_resize(false);
            }
            layout(&app, &tab);
        }
    });
    NewWindowResponse::Create { window }
}

fn layout(app: &AppHandle, tab: &str) {
    let Some(bar) = app.get_webview(&format!("popup-controls-{tab}")) else {
        return;
    };
    let Some(page) = app.get_webview(&format!("resource-browser-{tab}")) else {
        return;
    };
    let window = page.window();
    let (Ok(scale), Ok(size)) = (window.scale_factor(), window.inner_size()) else {
        return;
    };
    let size = size.to_logical::<f64>(scale);
    if size.width < 1.0 || size.height <= BAR {
        return;
    }
    let _ = bar.set_size(LogicalSize::new(size.width, BAR));
    let _ = page.set_position(LogicalPosition::new(0., BAR));
    let _ = page.set_size(LogicalSize::new(size.width, size.height - BAR));
}
