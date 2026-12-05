//! Follow the desktop appearance without changing profile-owned terminal colors.

use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, rc::Rc};

const DESKTOP_INTERFACE_SCHEMA: &str = "org.gnome.desktop.interface";
const COLOR_SCHEME_KEY: &str = "color-scheme";
const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";

struct Appearance {
    settings: gtk::Settings,
    initial_dark: bool,
    desktop_dark: Cell<Option<bool>>,
    portal_dark: Cell<Option<bool>>,
    revision: Cell<u64>,
}

impl Appearance {
    fn apply(&self) {
        self.settings.set_gtk_application_prefer_dark_theme(
            self.portal_dark
                .get()
                .or(self.desktop_dark.get())
                .unwrap_or(self.initial_dark),
        );
    }

    fn set_portal(&self, value: Option<bool>) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.portal_dark.set(value);
        self.apply();
    }
}

fn desktop_preference(value: &str) -> Option<bool> {
    match value {
        "prefer-dark" => Some(true),
        "prefer-light" => Some(false),
        _ => None,
    }
}

fn portal_preference(value: &glib::Variant) -> Option<bool> {
    let mut value = value.clone();
    // Older Settings.Read implementations wrap the result in an extra variant.
    for _ in 0..2 {
        if value.is::<glib::Variant>() {
            let Some(inner) = value.as_variant() else {
                break;
            };
            value = inner;
        }
    }
    match value.get::<u32>() {
        Some(1) => Some(true),
        Some(2) => Some(false),
        _ => None,
    }
}

fn read_portal(proxy: &gio::DBusProxy, appearance: &Rc<Appearance>) {
    let revision = appearance.revision.get();
    let appearance = appearance.clone();
    proxy.call(
        "Read",
        Some(&(APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY).to_variant()),
        gio::DBusCallFlags::NONE,
        2000,
        None::<&gio::Cancellable>,
        move |result| {
            if appearance.revision.get() != revision {
                return;
            }
            let preference = result
                .ok()
                .and_then(|reply| reply.get::<(glib::Variant,)>())
                .and_then(|(value,)| portal_preference(&value));
            appearance.set_portal(preference);
        },
    );
}

pub fn follow_system_appearance(app: &gtk::Application) {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let appearance = Rc::new(Appearance {
        initial_dark: settings.is_gtk_application_prefer_dark_theme(),
        settings,
        desktop_dark: Cell::new(None),
        portal_dark: Cell::new(None),
        revision: Cell::new(0),
    });
    if let Some(schema) = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(DESKTOP_INTERFACE_SCHEMA, true))
        .filter(|schema| schema.has_key(COLOR_SCHEME_KEY))
    {
        let desktop = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None);
        appearance
            .desktop_dark
            .set(desktop_preference(&desktop.string(COLOR_SCHEME_KEY)));
        appearance.apply();
        let state = appearance.clone();
        desktop.connect_changed(Some(COLOR_SCHEME_KEY), move |settings, _| {
            state
                .desktop_dark
                .set(desktop_preference(&settings.string(COLOR_SCHEME_KEY)));
            state.apply();
        });
        app.connect_shutdown(move |_| {
            let _ = &desktop;
        });
    }

    let app = app.downgrade();
    gio::DBusProxy::for_bus(
        gio::BusType::Session,
        gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES,
        None,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
        None::<&gio::Cancellable>,
        move |result| {
            let (Ok(proxy), Some(app)) = (result, app.upgrade()) else {
                return;
            };
            let state = appearance.clone();
            proxy.connect_local("g-signal", false, move |values| {
                let signal = values[2].get::<String>().ok()?;
                let parameters = values[3].get::<glib::Variant>().ok()?;
                if signal == "SettingChanged" {
                    if let Some((namespace, key, value)) =
                        parameters.get::<(String, String, glib::Variant)>()
                    {
                        if namespace == APPEARANCE_NAMESPACE && key == COLOR_SCHEME_KEY {
                            state.set_portal(portal_preference(&value));
                        }
                    }
                }
                None
            });
            let state = appearance.clone();
            proxy.connect_notify_local(Some("g-name-owner"), move |proxy, _| {
                state.set_portal(None);
                if proxy.name_owner().is_some() {
                    read_portal(proxy, &state);
                }
            });
            read_portal(&proxy, &appearance);
            app.connect_shutdown(move |_| {
                let _ = &proxy;
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_distinguish_explicit_light_from_no_preference() {
        assert_eq!(desktop_preference("prefer-dark"), Some(true));
        assert_eq!(desktop_preference("prefer-light"), Some(false));
        assert_eq!(desktop_preference("default"), None);
        assert_eq!(desktop_preference("future-value"), None);
        for (value, expected) in [(0u32, None), (1, Some(true)), (2, Some(false)), (99, None)] {
            let plain = value.to_variant();
            assert_eq!(portal_preference(&plain), expected);
            assert_eq!(
                portal_preference(&glib::Variant::from_variant(&plain)),
                expected
            );
            assert_eq!(
                portal_preference(&glib::Variant::from_variant(&glib::Variant::from_variant(
                    &plain
                ))),
                expected
            );
        }
        assert_eq!(portal_preference(&"dark".to_variant()), None);
    }

    #[test]
    fn memory_backed_gtk_setting_follows_initial_and_live_preference_changes() {
        if std::env::var_os("CORE_TERMINAL_TEST_GSETTINGS_MEMORY").is_none() {
            return;
        }
        gtk::init().expect("isolated display must initialize GTK");
        let settings = gtk::Settings::builder().build();
        let state = Appearance {
            settings: settings.clone(),
            initial_dark: false,
            desktop_dark: Cell::new(None),
            portal_dark: Cell::new(None),
            revision: Cell::new(0),
        };
        state.set_portal(Some(true));
        assert!(settings.is_gtk_application_prefer_dark_theme());
        state.desktop_dark.set(Some(false));
        state.apply();
        assert!(
            settings.is_gtk_application_prefer_dark_theme(),
            "sandbox default must not override portal"
        );
        state.set_portal(Some(false));
        assert!(!settings.is_gtk_application_prefer_dark_theme());
        state.desktop_dark.set(Some(true));
        state.set_portal(None);
        assert!(
            settings.is_gtk_application_prefer_dark_theme(),
            "portal loss must restore desktop fallback"
        );
        state.desktop_dark.set(None);
        state.apply();
        assert!(!settings.is_gtk_application_prefer_dark_theme());
    }

    #[test]
    #[ignore = "requires scripts/check-appearance-portal.py and an isolated GTK display"]
    fn portal_subscription_reads_and_follows_host_preferences() {
        assert!(std::env::var_os("CORE_TERMINAL_TEST_PORTAL").is_some());
        gtk::init().expect("GTK display");
        let settings = gtk::Settings::default().expect("GTK settings");
        let app = gtk::Application::builder()
            .application_id("io.github.ksudo_dev.CoreTerminal.AppearanceTest")
            .build();
        follow_system_appearance(&app);
        let wait_for_dark = |dark| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while std::time::Instant::now() < deadline {
                while glib::MainContext::default().iteration(false) {}
                if settings.is_gtk_application_prefer_dark_theme() == dark {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("portal did not apply dark={dark}");
        };
        wait_for_dark(true);
        let proxy = gio::DBusProxy::for_bus_sync(
            gio::BusType::Session,
            gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES,
            None,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            None::<&gio::Cancellable>,
        )
        .unwrap();
        for (value, dark) in [(2u32, false), (1, true), (0, false), (1, true), (99, false)] {
            proxy
                .call_sync(
                    "SetForTest",
                    Some(&(value,).to_variant()),
                    gio::DBusCallFlags::NONE,
                    2000,
                    None::<&gio::Cancellable>,
                )
                .unwrap();
            wait_for_dark(dark);
        }
    }
}
