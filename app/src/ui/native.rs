//! What the window asks the system for directly: the order of names as
//! Japanese readers expect it, and the color picker.

use crate::ask::Owner;
use std::cmp::Ordering;

/// Compares two names as lists in Japanese order them.
#[cfg(windows)]
pub fn collate(a: &str, b: &str) -> Ordering {
    use windows::Win32::Globalization::{COMPARE_STRING_FLAGS, CSTR_EQUAL, CSTR_GREATER_THAN, CSTR_LESS_THAN, CompareStringEx};
    use windows::core::w;
    let (wide_a, wide_b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
    // SAFETY: both strings are passed with their lengths and outlive the call.
    let order = unsafe { CompareStringEx(w!("ja-JP"), COMPARE_STRING_FLAGS(0), &wide_a, &wide_b, None, None, None) };
    match order {
        CSTR_LESS_THAN => Ordering::Less,
        CSTR_EQUAL => Ordering::Equal,
        CSTR_GREATER_THAN => Ordering::Greater,
        _ => a.cmp(b),
    }
}

#[cfg(not(windows))]
pub fn collate(a: &str, b: &str) -> Ordering {
    a.cmp(b)
}

/// Shows the system's color picker starting from `initial` (0xrrggbb);
/// `then` gets the color chosen, on the picker's own thread. The window
/// waits behind the picker, as behind the other dialogs.
#[cfg(windows)]
pub fn choose_color(owner: Option<Owner>, initial: u32, then: impl FnOnce(u32) + Send + 'static) {
    use raw_window_handle::RawWindowHandle;
    use std::sync::Mutex;
    use windows::Win32::Foundation::{COLORREF, HWND};
    use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};

    // The colors the user keeps in the picker's own row, for as long as the program runs.
    static CUSTOM: Mutex<[u32; 16]> = Mutex::new([0x00ff_ffff; 16]);
    // A COLORREF is 0x00bbggrr.
    let swap = |c: u32| (c & 0xff) << 16 | (c & 0xff00) | (c >> 16 & 0xff);
    let owner = match owner.map(|o| o.0) {
        Some(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    };
    let picker = move || {
        let mut custom = crate::state::lock(&CUSTOM).map(COLORREF);
        let mut choice = CHOOSECOLORW {
            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: HWND(owner as *mut _),
            rgbResult: COLORREF(swap(initial)),
            lpCustColors: custom.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN,
            ..Default::default()
        };
        // SAFETY: the structure and the custom colors it points to live until the call returns.
        let chosen = unsafe { ChooseColorW(&mut choice) }.as_bool();
        *crate::state::lock(&CUSTOM) = custom.map(|c| c.0);
        if chosen {
            then(swap(choice.rgbResult.0));
        }
    };
    if let Err(e) = std::thread::Builder::new().name("color".into()).spawn(picker) {
        eprintln!("cannot start the color thread: {e}");
    }
}

#[cfg(not(windows))]
pub fn choose_color(_: Option<Owner>, _: u32, _: impl FnOnce(u32) + Send + 'static) {}
