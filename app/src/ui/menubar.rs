//! The system's menu bar and right-click menus on the main window, its
//! place on the screen, and the dark frame around it. The window's own
//! drawing knows nothing of them: a choice comes back as the id of its item.

use crate::api;
use crate::ask::Owner;
use crate::host::{AppHandle, Event};
use crate::menu::{Entry, SHORTCUTS};
use crate::placement::Placement;
use gpui::{Keystroke, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::Mutex;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DT_CENTER, DT_HIDEPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, FillRect, GetMonitorInfoW, GetWindowDC, HBRUSH, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect, OffsetRect,
    ReleaseDC,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Controls::{
    CloseThemeData, DRAWITEMSTRUCT, DTT_TEXTCOLOR, DTTOPTS, DrawThemeTextEx, MENU_BARITEM, MBI_NORMAL, ODS_DISABLED, ODS_GRAYED, ODS_HOTLIGHT, ODS_INACTIVE,
    ODS_NOACCEL, ODS_SELECTED, OpenThemeData,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCSTR, w};

const SHOW_POPUP: u32 = WM_APP + 77;
const SHOW_ABOUT: u32 = WM_APP + 78;
/// The messages with which the system asks a window to draw its menu bar.
const WM_UAHDRAWMENU: u32 = 0x0091;
const WM_UAHDRAWMENUITEM: u32 = 0x0092;

const BAR: u32 = 0x28292b;
const BAR_HOT: u32 = 0x3a3b3d;
const BAR_TEXT: u32 = 0xe6e6e6;
const BAR_TEXT_OFF: u32 = 0x8a8a8a;

#[repr(C)]
struct UahMenu {
    menu: HMENU,
    hdc: windows::Win32::Graphics::Gdi::HDC,
    flags: u32,
}

#[repr(C)]
struct UahMenuItem {
    position: i32,
    metrics: [u32; 8],
    popup_metrics: [u32; 5],
}

#[repr(C)]
struct UahDrawMenuItem {
    item: DRAWITEMSTRUCT,
    menu: UahMenu,
    which: UahMenuItem,
}

struct Shared {
    app: AppHandle,
    /// The ids of the items shown; an item's command is its place here, from 1.
    ids: Vec<String>,
    /// How many of them belong to the menu bar.
    bar: usize,
    /// What the next right-click menu offers.
    popup: Vec<Entry>,
    /// The virtual-key code of the key last pressed.
    key: u32,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

fn colorref(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16 & 0xff))
}

fn append(menu: HMENU, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
    // SAFETY: the menu is one this module made and the text lives through the call.
    if let Err(e) = unsafe { AppendMenuW(menu, flags, id, &HSTRING::from(text)) } {
        eprintln!("cannot add the menu item {text}: {e}");
    }
}

/// Fills `menu` with `entries`, noting the id of each item in `ids`.
fn fill(menu: HMENU, entries: &[Entry], ids: &mut Vec<String>) {
    for entry in entries {
        match entry {
            Entry::Item { id, label, enabled, checked } => {
                ids.push(id.clone());
                let mut flags = MF_STRING;
                if !enabled {
                    flags |= MF_GRAYED;
                }
                if *checked == Some(true) {
                    flags |= MF_CHECKED;
                }
                append(menu, flags, ids.len(), label);
            }
            Entry::Submenu { label, enabled, entries } => {
                // SAFETY: making an empty menu has no preconditions.
                let Ok(child) = (unsafe { CreatePopupMenu() }) else { continue };
                fill(child, entries, ids);
                append(menu, if *enabled { MF_POPUP } else { MF_POPUP | MF_GRAYED }, child.0 as usize, label);
            }
            Entry::Separator => append(menu, MF_SEPARATOR, 0, ""),
        }
    }
}

/// Does what choosing the item `id` does.
fn choose(app: &AppHandle, id: &str) {
    match id.starts_with("field.") {
        true => app.emit(Event::Command(id.to_string())),
        false => api::on_menu(app, id),
    }
}

/// The menus use the dark colors whatever the system's setting, as the window does.
fn darken_menus() {
    // SAFETY: the two functions are exported by ordinal from uxtheme.dll on
    // every Windows version the application runs on, with these signatures.
    unsafe {
        let Ok(theme) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        if let Some(set_mode) = GetProcAddress(theme, PCSTR(135 as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            const FORCE_DARK: i32 = 2;
            set_mode(FORCE_DARK);
        }
        if let Some(flush) = GetProcAddress(theme, PCSTR(136 as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

fn darken_frame(hwnd: HWND) {
    let on = BOOL(1);
    // SAFETY: the attribute takes a BOOL of this size.
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&raw const on).cast(), std::mem::size_of::<BOOL>() as u32) };
}

unsafe fn paint(hdc: windows::Win32::Graphics::Gdi::HDC, rect: &RECT, rgb: u32) {
    unsafe {
        let brush: HBRUSH = CreateSolidBrush(colorref(rgb));
        FillRect(hdc, rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// The menu bar's place in the window's own coordinates.
unsafe fn bar_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut info = MENUBARINFO { cbSize: std::mem::size_of::<MENUBARINFO>() as u32, ..Default::default() };
        GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut info).ok()?;
        let mut window = RECT::default();
        GetWindowRect(hwnd, &mut window).ok()?;
        let mut bar = info.rcBar;
        let _ = OffsetRect(&mut bar, -window.left, -window.top);
        Some(bar)
    }
}

/// The line the system leaves under the menu bar is drawn over in the bar's color.
unsafe fn cover_line(hwnd: HWND) {
    unsafe {
        let Some(bar) = bar_rect(hwnd) else { return };
        let line = RECT { top: bar.bottom, bottom: bar.bottom + 1, ..bar };
        let hdc = GetWindowDC(Some(hwnd));
        paint(hdc, &line, 0x38393b);
        ReleaseDC(Some(hwnd), hdc);
    }
}

unsafe fn draw_item(hwnd: HWND, draw: &UahDrawMenuItem) {
    unsafe {
        let mut text = [0u16; 256];
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STRING,
            dwTypeData: windows::core::PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32 - 1,
            ..Default::default()
        };
        if GetMenuItemInfoW(draw.menu.menu, draw.which.position as u32, true, &mut info).is_err() {
            return;
        }
        let state = draw.item.itemState;
        let hot = (state.0 & (ODS_HOTLIGHT.0 | ODS_SELECTED.0)) != 0;
        let off = (state.0 & (ODS_INACTIVE.0 | ODS_GRAYED.0 | ODS_DISABLED.0)) != 0;
        let mut format = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
        if (state.0 & ODS_NOACCEL.0) != 0 {
            format |= DT_HIDEPREFIX;
        }
        let mut rect = draw.item.rcItem;
        paint(draw.menu.hdc, &rect, if hot { BAR_HOT } else { BAR });
        let options = DTTOPTS {
            dwSize: std::mem::size_of::<DTTOPTS>() as u32,
            dwFlags: DTT_TEXTCOLOR,
            crText: colorref(if off { BAR_TEXT_OFF } else { BAR_TEXT }),
            ..Default::default()
        };
        let theme = OpenThemeData(Some(hwnd), w!("Menu"));
        let _ = DrawThemeTextEx(theme, draw.menu.hdc, MENU_BARITEM.0, MBI_NORMAL.0, &text[..info.cch as usize], format, &mut rect, Some(&options));
        let _ = CloseThemeData(theme);
    }
}

/// Runs outside the window's own handling of the message, so a menu's modal
/// loop started here never runs inside one of its callbacks.
unsafe extern "system" fn subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND if lparam.0 == 0 => {
                let chosen = crate::state::lock(&SHARED).as_ref().and_then(|s| Some((s.app.clone(), s.ids.get((wparam.0 & 0xffff).checked_sub(1)?)?.clone())));
                if let Some((app, id)) = chosen {
                    choose(&app, &id);
                }
                return LRESULT(0);
            }
            SHOW_POPUP => {
                let Ok(menu) = CreatePopupMenu() else { return LRESULT(0) };
                let app = {
                    let mut guard = crate::state::lock(&SHARED);
                    let Some(shared) = guard.as_mut() else { return LRESULT(0) };
                    let bar = shared.bar;
                    shared.ids.truncate(bar);
                    let entries = std::mem::take(&mut shared.popup);
                    fill(menu, &entries, &mut shared.ids);
                    shared.app.clone()
                };
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let _ = SetForegroundWindow(hwnd);
                let command = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD, at.x, at.y, None, hwnd, None).0 as usize;
                let _ = DestroyMenu(menu);
                let id = crate::state::lock(&SHARED).as_ref().and_then(|s| s.ids.get(command.checked_sub(1)?).cloned());
                if let Some(id) = id {
                    choose(&app, &id);
                }
                return LRESULT(0);
            }
            SHOW_ABOUT => {
                let text = HSTRING::from(format!("Abstrack {}", env!("CARGO_PKG_VERSION")));
                MessageBoxW(Some(hwnd), &text, w!("バージョン情報"), MB_OK | MB_ICONINFORMATION);
                return LRESULT(0);
            }
            WM_UAHDRAWMENU => {
                let menu = &*(lparam.0 as *const UahMenu);
                if let Some(bar) = bar_rect(hwnd) {
                    paint(menu.hdc, &bar, BAR);
                }
                return LRESULT(0);
            }
            WM_UAHDRAWMENUITEM => {
                draw_item(hwnd, &*(lparam.0 as *const UahDrawMenuItem));
                return LRESULT(0);
            }
            WM_NCPAINT | WM_NCACTIVATE => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                cover_line(hwnd);
                return result;
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                darken_frame(hwnd);
                return result;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

fn hwnd_of(window: &Window) -> Option<(HWND, RawWindowHandle)> {
    let raw = HasWindowHandle::window_handle(window).ok()?.as_raw();
    match raw {
        RawWindowHandle::Win32(handle) => Some((HWND(handle.hwnd.get() as *mut _), raw)),
        _ => None,
    }
}

/// "CmdOrCtrl+Shift+Equal" as Ctrl, Shift, Alt and a virtual-key code. The
/// keys are told apart by that code, not by the character: with Shift, or
/// on another keyboard layout, the key with "+" on it types something else.
fn parse(keys: &str) -> Option<(bool, bool, bool, u32)> {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let name = parts.pop()?;
    let code = match name {
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "End" => 0x23,
        "Home" => 0x24,
        "Equal" => 0xbb,
        "Minus" => 0xbd,
        _ if name.len() == 1 => u32::from(name.as_bytes()[0].to_ascii_uppercase()),
        _ => 0x6f + name.strip_prefix('F')?.parse::<u32>().ok()?,
    };
    Some((parts.contains(&"CmdOrCtrl"), parts.contains(&"Shift"), parts.contains(&"Alt"), code))
}

/// Notes each key as the window's thread takes it from its queue, which is
/// before the window acts on it.
unsafe extern "system" fn key_taken(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let pressed = lparam.0 >> 31 & 1 == 0;
    if code == HC_ACTION as i32
        && pressed
        && let Some(shared) = crate::state::lock(&SHARED).as_mut()
    {
        shared.key = wparam.0 as u32;
    }
    // SAFETY: passing the call on as received.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

pub struct MenuBar {
    hwnd: Option<HWND>,
}

impl MenuBar {
    /// Takes the window as the one that carries the menu bar and owns the dialogs.
    pub fn attach(window: &Window, app: &AppHandle) -> MenuBar {
        let Some((hwnd, raw)) = hwnd_of(window) else { return MenuBar { hwnd: None } };
        app.set_window(Owner(raw));
        *crate::state::lock(&SHARED) = Some(Shared { app: app.clone(), ids: Vec::new(), bar: 0, popup: Vec::new(), key: 0 });
        darken_menus();
        darken_frame(hwnd);
        // SAFETY: the window lives until the program ends, and so does the procedure.
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(subclass), 1, 0);
            let _ = SetWindowsHookExW(WH_KEYBOARD, Some(key_taken), None, GetCurrentThreadId());
        }
        MenuBar { hwnd: Some(hwnd) }
    }

    /// Shows `entries` as the menu bar.
    pub fn show(&self, entries: &[Entry]) {
        let Some(hwnd) = self.hwnd else { return };
        // SAFETY: the menus are made here and given to the window, which
        // owns them from then on; the one it had is no longer in use.
        unsafe {
            let Ok(bar) = CreateMenu() else { return };
            let mut ids = Vec::new();
            fill(bar, entries, &mut ids);
            if let Some(shared) = crate::state::lock(&SHARED).as_mut() {
                shared.bar = ids.len();
                shared.ids = ids;
            }
            let old = GetMenu(hwnd);
            if SetMenu(hwnd, Some(bar)).is_ok() {
                let _ = DrawMenuBar(hwnd);
                if !old.is_invalid() {
                    let _ = DestroyMenu(old);
                }
            }
        }
    }

    /// Shows `entries` as a menu at the pointer, once the window's handling of the click is over.
    pub fn popup(&self, entries: &[Entry]) {
        let Some(hwnd) = self.hwnd.filter(|_| !entries.is_empty()) else { return };
        if let Some(shared) = crate::state::lock(&SHARED).as_mut() {
            shared.popup = entries.to_vec();
        }
        // SAFETY: posting a message to the application's own window.
        let _ = unsafe { PostMessageW(Some(hwnd), SHOW_POPUP, WPARAM(0), LPARAM(0)) };
    }

    pub fn about(&self) {
        let Some(hwnd) = self.hwnd else { return };
        // SAFETY: as above.
        let _ = unsafe { PostMessageW(Some(hwnd), SHOW_ABOUT, WPARAM(0), LPARAM(0)) };
    }

    /// The menu item whose keys were just pressed.
    pub fn item_for(&self, keystroke: &Keystroke) -> Option<&'static str> {
        let m = keystroke.modifiers;
        let key = crate::state::lock(&SHARED).as_ref().map(|s| s.key)?;
        if m.platform || key == 0 {
            return None;
        }
        SHORTCUTS.iter().find(|(_, keys)| parse(keys) == Some((m.control, m.shift, m.alt, key))).map(|(id, _)| *id)
    }

    /// The window's current placement. While maximized, the bounds it had
    /// before (from `previous`) are kept, so that un-maximizing after a
    /// restart returns there.
    pub fn placement(&self, _: &Window, previous: Option<Placement>) -> Option<Placement> {
        let hwnd = self.hwnd?;
        // SAFETY: plain queries about the application's own window.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                return previous;
            }
            if IsZoomed(hwnd).as_bool() {
                return previous.map(|p| Placement { maximized: true, ..p });
            }
            let (mut outer, mut inner) = (RECT::default(), RECT::default());
            GetWindowRect(hwnd, &mut outer).ok()?;
            GetClientRect(hwnd, &mut inner).ok()?;
            Some(Placement { x: outer.left, y: outer.top, width: inner.right as u32, height: inner.bottom as u32, maximized: false })
        }
    }

    /// Puts the window where it was last, unless its title bar would land
    /// outside every monitor, and shows it.
    pub fn place(&self, saved: Option<Placement>) {
        let Some(hwnd) = self.hwnd else { return };
        // SAFETY: plain queries and moves of the application's own window.
        unsafe {
            let reachable = saved.filter(|p| p.width >= 400 && p.height >= 300).filter(|p| {
                // The top 40 pixels of the window, where the title bar is, must be on a monitor.
                let bar = RECT { left: p.x + 100, top: p.y, right: p.x + p.width as i32 - 100, bottom: p.y + 40 };
                let monitor = MonitorFromRect(&bar, MONITOR_DEFAULTTONULL);
                let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool() && p.y >= info.rcMonitor.top && p.y + 40 < info.rcMonitor.bottom
            });
            let Some(p) = reachable else {
                show_at_once(hwnd, SW_SHOW);
                return;
            };
            // The frame and the menu bar take a different share on a monitor
            // of another scale: the size is corrected once the window is there.
            for _ in 0..2 {
                let (mut outer, mut inner) = (RECT::default(), RECT::default());
                if GetWindowRect(hwnd, &mut outer).is_err() || GetClientRect(hwnd, &mut inner).is_err() {
                    break;
                }
                let (extra_w, extra_h) = (outer.right - outer.left - inner.right, outer.bottom - outer.top - inner.bottom);
                if (outer.left, outer.top, inner.right, inner.bottom) == (p.x, p.y, p.width as i32, p.height as i32) {
                    break;
                }
                let _ = SetWindowPos(hwnd, None, p.x, p.y, p.width as i32 + extra_w, p.height as i32 + extra_h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            show_at_once(hwnd, if p.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        }
    }
}

/// Shows the window without the system's opening animation, which would keep
/// the first page blended with the desktop for about a quarter of a second.
///
/// # Safety
/// `hwnd` must be the application's own window.
unsafe fn show_at_once(hwnd: HWND, how: SHOW_WINDOW_CMD) {
    unsafe {
        let still = |on: bool| {
            let on = BOOL::from(on);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, (&raw const on).cast(), std::mem::size_of::<BOOL>() as u32);
        };
        still(true);
        let _ = ShowWindow(hwnd, how);
        let _ = SetForegroundWindow(hwnd);
        // Minimizing and restoring later animate as in any other window.
        still(false);
    }
}
