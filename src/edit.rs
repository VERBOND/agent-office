//! The text field: a real Windows edit control in a small window over the drawn one, open only
//! while the user types. So selection, undo, the clipboard and input methods just work.
use crate::ui::wide;
use std::cell::Cell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const SUBMIT: u32 = WM_APP + 2;
pub const CLOSE: u32 = WM_APP + 3;
pub const FIELD: u32 = 0x1f372d;
const EM_SETSEL: u32 = 0xb1;
const EM_LIMITTEXT: u32 = 0xc5;
const EM_SETMARGINS: u32 = 0xd3;
const MAX: usize = 8000;

thread_local! {
    /// The frame, the control and the control's own procedure.
    static OPEN: Cell<(HWND, HWND, isize)> = const { Cell::new((null_mut(), null_mut(), 0)) };
}

fn bgr(c: u32) -> u32 {
    (c & 0xff) << 16 | c & 0xff00 | c >> 16 & 0xff
}

unsafe extern "system" fn frame(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CTLCOLOREDIT => {
            SetTextColor(wp as HDC, bgr(crate::ui::INK));
            SetBkColor(wp as HDC, bgr(FIELD));
            SetDCBrushColor(wp as HDC, bgr(FIELD));
            GetStockObject(DC_BRUSH) as LRESULT
        }
        WM_ERASEBKGND => 1,
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

unsafe extern "system" fn keys(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (f, _, old) = OPEN.get();
    let owner = GetWindow(f, GW_OWNER);
    match msg {
        WM_KEYDOWN if wp == VK_RETURN as usize && GetKeyState(VK_SHIFT as i32) >= 0 => {
            PostMessageW(owner, SUBMIT, 0, 0);
            return 0;
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            PostMessageW(owner, CLOSE, 0, 0);
            return 0;
        }
        WM_CHAR if wp == 13 && GetKeyState(VK_SHIFT as i32) >= 0 || matches!(wp, 27 | 0x7f) => return 0,
        WM_CHAR if wp == 1 => return SendMessageW(h, EM_SETSEL, 0, -1),
        WM_KILLFOCUS => drop(PostMessageW(owner, CLOSE, 0, 0)),
        _ => {}
    }
    CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(old), h, msg, wp, lp)
}

/// Opens the field. `at` is its place on the screen.
pub unsafe fn open(owner: HWND, at: (i32, i32, i32, i32), font: HFONT, text: &str) {
    if !OPEN.get().0.is_null() {
        return;
    }
    let (inst, class) = (GetModuleHandleW(null()), wide("AgentOfficeField"));
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(frame);
    (wc.hInstance, wc.lpszClassName) = (inst, class.as_ptr());
    RegisterClassW(&wc);
    let f = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class.as_ptr(), null(), WS_POPUP, at.0, at.1, at.2, at.3, owner, null_mut(), inst, null());
    let style = WS_CHILD | WS_VISIBLE | (ES_MULTILINE | ES_AUTOVSCROLL) as u32;
    let e = CreateWindowExW(0, wide("EDIT").as_ptr(), wide(&text.replace('\n', "\r\n")).as_ptr(), style, 0, 0, at.2, at.3, f, null_mut(), inst, null());
    if e.is_null() {
        DestroyWindow(f);
        return;
    }
    SendMessageW(e, WM_SETFONT, font as usize, 0);
    SendMessageW(e, EM_LIMITTEXT, MAX, 0);
    SendMessageW(e, EM_SETMARGINS, 3, 0);
    let n = GetWindowTextLengthW(e);
    SendMessageW(e, EM_SETSEL, n as usize, n as isize);
    OPEN.set((f, e, SetWindowLongPtrW(e, GWLP_WNDPROC, keys as *const () as isize)));
    ShowWindow(f, SW_SHOW);
    SetForegroundWindow(f);
    SetFocus(e);
}

pub fn text() -> Option<String> {
    let (f, e, _) = OPEN.get();
    if f.is_null() {
        return None;
    }
    let mut b = vec![0u16; MAX * 2 + 1];
    let n = unsafe { GetWindowTextW(e, b.as_mut_ptr(), b.len() as i32) };
    Some(String::from_utf16_lossy(&b[..n.max(0) as usize]).replace("\r\n", "\n"))
}

pub fn clear() {
    let e = OPEN.get().1;
    if !e.is_null() {
        unsafe { SetWindowTextW(e, wide("").as_ptr()) };
    }
}

pub fn place(at: (i32, i32, i32, i32)) {
    let (f, e, _) = OPEN.get();
    if !f.is_null() {
        unsafe {
            SetWindowPos(f, null_mut(), at.0, at.1, at.2, at.3, SWP_NOACTIVATE | SWP_NOZORDER);
            SetWindowPos(e, null_mut(), 0, 0, at.2, at.3, SWP_NOACTIVATE | SWP_NOZORDER);
        }
    }
}

/// Takes the window off the screen without taking the focus away, so that no message is sent now.
pub fn hide() {
    let f = OPEN.get().0;
    if !f.is_null() {
        unsafe { SetWindowPos(f, null_mut(), -32000, -32000, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE) };
    }
}

pub fn close() {
    let (f, ..) = OPEN.get();
    if !f.is_null() {
        // The control still needs its procedure while it is destroyed.
        unsafe { DestroyWindow(f) };
        OPEN.set((null_mut(), null_mut(), 0));
    }
}
