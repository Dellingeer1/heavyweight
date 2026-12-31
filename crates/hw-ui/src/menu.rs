//! Menú nativo de macOS. Los atajos se generan desde el keymap efectivo,
//! así AppKit los resuelve antes que la terminal (Cmd+T siempre llega).

use std::collections::HashMap;
use std::str::FromStr;

use muda::accelerator::Accelerator;
use muda::{AboutMetadata, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};

use crate::keys::{Action, Keymap};

pub struct AppMenu {
    _menu: Menu,
    pub actions: HashMap<MenuId, Action>,
}

fn item(keymap: &Keymap, actions: &mut HashMap<MenuId, Action>, action: Action) -> MenuItem {
    let accel = keymap
        .chord_for(action)
        .and_then(|c| c.to_muda())
        .and_then(|s| Accelerator::from_str(&s).ok());
    let it = MenuItem::new(action.label(), true, accel);
    actions.insert(it.id().clone(), action);
    it
}

fn item_no_accel(actions: &mut HashMap<MenuId, Action>, action: Action) -> MenuItem {
    let it = MenuItem::new(action.label(), true, None);
    actions.insert(it.id().clone(), action);
    it
}

pub fn build(keymap: &Keymap) -> AppMenu {
    let mut actions = HashMap::new();
    let menu = Menu::new();
    let go_back = item_no_accel(&mut actions, Action::GoBack);
    let go_forward = item_no_accel(&mut actions, Action::GoForward);
    let mut a = |x: Action| item(keymap, &mut actions, x);

    let app = Submenu::new("Heavyweight", true);
    let about = PredefinedMenuItem::about(
        Some("Acerca de Heavyweight"),
        Some(AboutMetadata {
            name: Some("Heavyweight".into()),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            comments: Some("Terminal nativa para programar con agentes".into()),
            ..Default::default()
        }),
    );
    let _ = app.append_items(&[
        &about,
        &a(Action::CheckUpdates),
        &a(Action::InstallUpdate),
        &PredefinedMenuItem::separator(),
        &a(Action::Settings),
        &a(Action::OpenConfig),
        &a(Action::ReloadConfig),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::services(None),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::hide(None),
        &PredefinedMenuItem::hide_others(None),
        &PredefinedMenuItem::show_all(None),
        &PredefinedMenuItem::separator(),
        &a(Action::Quit),
    ]);

    let file = Submenu::new("Archivo", true);
    let _ = file.append_items(&[
        &a(Action::NewTab),
        &a(Action::NewTask),
        &a(Action::RenameTab),
        &a(Action::NewProject),
        &a(Action::OpenFile),
        &a(Action::FileTree),
        &PredefinedMenuItem::separator(),
        &a(Action::SplitRight),
        &a(Action::SplitDown),
        &PredefinedMenuItem::separator(),
        &a(Action::Close),
        &a(Action::CloseProject),
        &a(Action::TaskCard),
        &a(Action::ReviewTask),
        &a(Action::ReviewProject),
        &a(Action::FinishTask),
    ]);

    let edit = Submenu::new("Editar", true);
    let _ = edit.append_items(&[
        &a(Action::Copy),
        &a(Action::Paste),
        &a(Action::SelectAll),
        &PredefinedMenuItem::separator(),
        &a(Action::Find),
        &a(Action::FindNext),
        &a(Action::FindPrev),
        &a(Action::SearchCode),
        &PredefinedMenuItem::separator(),
        &a(Action::Clear),
    ]);

    let view = Submenu::new("Ver", true);
    let _ = view.append_items(&[
        &a(Action::ToggleSidebar),
        &a(Action::Zoom),
        &PredefinedMenuItem::separator(),
        &a(Action::FontBigger),
        &a(Action::FontSmaller),
        &a(Action::FontReset),
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::fullscreen(None),
    ]);

    let go = Submenu::new("Ir", true);
    let _ = go.append_items(&[
        &go_back,
        &go_forward,
        &PredefinedMenuItem::separator(),
        &a(Action::Dashboard),
        &a(Action::TaskList),
        &a(Action::Palette),
        &a(Action::NavMode),
        &PredefinedMenuItem::separator(),
        &a(Action::NextAttention),
        &PredefinedMenuItem::separator(),
        &a(Action::NextTab),
        &a(Action::PrevTab),
        &a(Action::NextProject),
        &a(Action::PrevProject),
        &PredefinedMenuItem::separator(),
        &a(Action::FocusLeft),
        &a(Action::FocusRight),
        &a(Action::FocusUp),
        &a(Action::FocusDown),
    ]);
    let tabs = Submenu::new("Tabs", true);
    for n in 1..=9 {
        let _ = tabs.append(&a(Action::Tab(n)));
    }
    let projects = Submenu::new("Proyectos", true);
    for n in 1..=9 {
        let _ = projects.append(&a(Action::Project(n)));
    }
    let _ = go.append_items(&[&PredefinedMenuItem::separator(), &tabs, &projects]);

    let window = Submenu::new("Ventana", true);
    let _ = window.append_items(&[
        &PredefinedMenuItem::minimize(None),
        &PredefinedMenuItem::maximize(None),
    ]);

    let help = Submenu::new("Ayuda", true);
    let _ = help.append(&a(Action::Shortcuts));

    let _ = menu.append_items(&[&app, &file, &edit, &view, &go, &window, &help]);
    menu.init_for_nsapp();
    window.set_as_windows_menu_for_nsapp();
    AppMenu {
        _menu: menu,
        actions,
    }
}
