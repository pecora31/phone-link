use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Once;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode, SetTextColor,
    DT_LEFT, DT_SINGLELINE, DT_VCENTER, HFONT, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
    TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetCursorPos, GetMessageW, GetWindowLongPtrW, LoadCursorW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, GWLP_USERDATA, IDC_ARROW,
    MSG, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_CREATE, WM_DESTROY, WM_KEYDOWN, WM_KILLFOCUS,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

const VK_ESCAPE: u16 = 0x1B;

const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWCP_ROUND: u32 = 2;
const DWMWA_BORDER_COLOR: u32 = 34;

const POPUP_W: i32 = 176;
const PAD_Y: i32 = 8;
const HEADER_H: i32 = 26;
const ITEM_H: i32 = 32;
const SEP_H: i32 = 9;

#[derive(Clone, Copy)]
pub enum TrayAction {
    Open,
    PhoneFiles,
    CheckUpdate,
    Quit,
}

struct PopupState {
    header: String,
    hovered: Option<usize>,
    on_select: Box<dyn Fn(TrayAction) + Send>,
}

const ITEMS: [(&str, TrayAction); 4] = [
    ("Open", TrayAction::Open),
    ("Phone files", TrayAction::PhoneFiles),
    ("Check update", TrayAction::CheckUpdate),
    ("Quit", TrayAction::Quit),
];

static POPUP_OPEN: AtomicBool = AtomicBool::new(false);
static REGISTER_ONCE: Once = Once::new();

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn item_rect(idx: usize, width: i32) -> RECT {
    let extra = if idx == 3 { SEP_H } else { 0 };
    let top = PAD_Y + HEADER_H + (idx as i32) * ITEM_H + extra;
    RECT {
        left: 6,
        top,
        right: width - 6,
        bottom: top + ITEM_H,
    }
}

fn hit_test_item(y: i32) -> Option<usize> {
    for i in 0..ITEMS.len() {
        let r = item_rect(i, POPUP_W);
        if y >= r.top && y < r.bottom {
            return Some(i);
        }
    }
    None
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const windows_sys::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            0
        }
        WM_ACTIVATE => {
            if (wparam & 0xFFFF) as u32 == WA_INACTIVE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_KILLFOCUS => {
            DestroyWindow(hwnd);
            0
        }
        WM_KEYDOWN => {
            if wparam as u16 == VK_ESCAPE {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
            if !state_ptr.is_null() {
                let state = &mut *state_ptr;
                let next = hit_test_item(y);
                if next != state.hovered {
                    state.hovered = next;
                    InvalidateRect(hwnd, null_mut(), 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
            if !state_ptr.is_null() {
                let state = &*state_ptr;
                if let Some(idx) = hit_test_item(y) {
                    (state.on_select)(ITEMS[idx].1);
                }
            }
            DestroyWindow(hwnd);
            0
        }
        WM_NCHITTEST => 1, // HTCLIENT
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);

            let bg_brush = CreateSolidBrush(0x000A0A0A); // #0A0A0A
            let hover_brush = CreateSolidBrush(0x001E1E1E); // #1E1E1E
            let sep_brush = CreateSolidBrush(0x001C1C1C); // #1C1C1C
            FillRect(hdc, &rc, bg_brush);

            let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PopupState;
            if !state_ptr.is_null() {
                let state = &*state_ptr;
                SetBkMode(hdc, TRANSPARENT as i32);

                let font_name = to_wide("Segoe UI");
                let font_small: HFONT = CreateFontW(
                    -12,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    font_name.as_ptr(),
                );
                let font_item: HFONT = CreateFontW(
                    -13,
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    font_name.as_ptr(),
                );

                // Header status line
                let old_font = SelectObject(hdc, font_small);
                SetTextColor(hdc, 0x007A7171); // #71717A
                let mut hdr_rc = RECT {
                    left: 14,
                    top: PAD_Y,
                    right: rc.right - 12,
                    bottom: PAD_Y + HEADER_H,
                };
                let mut hdr_w = to_wide(&state.header);
                hdr_w.pop();
                DrawTextW(
                    hdc,
                    hdr_w.as_ptr(),
                    hdr_w.len() as i32,
                    &mut hdr_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );

                SelectObject(hdc, font_item);
                for (i, (label, _)) in ITEMS.iter().enumerate() {
                    if i == 3 {
                        let sep_y = PAD_Y + HEADER_H + 3 * ITEM_H + 4;
                        let sep_rc = RECT {
                            left: 10,
                            top: sep_y,
                            right: rc.right - 10,
                            bottom: sep_y + 1,
                        };
                        FillRect(hdc, &sep_rc, sep_brush);
                    }

                    let r = item_rect(i, rc.right);
                    if state.hovered == Some(i) {
                        FillRect(hdc, &r, hover_brush);
                        SetTextColor(hdc, 0x00FFFFFF);
                    } else if i == 3 {
                        SetTextColor(hdc, 0x00A1A1AA);
                    } else {
                        SetTextColor(hdc, 0x00EDEDED);
                    }

                    let mut text_rc = RECT {
                        left: r.left + 8,
                        top: r.top,
                        right: r.right - 8,
                        bottom: r.bottom,
                    };
                    let mut w = to_wide(label);
                    w.pop();
                    DrawTextW(
                        hdc,
                        w.as_ptr(),
                        w.len() as i32,
                        &mut text_rc,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                }

                SelectObject(hdc, old_font);
                DeleteObject(font_small);
                DeleteObject(font_item);
            }

            DeleteObject(bg_brush);
            DeleteObject(hover_brush);
            DeleteObject(sep_brush);
            EndPaint(hwnd, &ps);
            0
        }
        WM_DESTROY => {
            let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PopupState;
            if !state_ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state_ptr));
            }
            POPUP_OPEN.store(false, Ordering::SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn show_vercel_tray_menu(
    header: String,
    on_select: impl Fn(TrayAction) + Send + 'static,
) {
    if POPUP_OPEN.swap(true, Ordering::SeqCst) {
        return;
    }

    std::thread::spawn(move || unsafe {
        let class_name = to_wide("TransFileTrayMenuClass");
        let hinstance = GetModuleHandleW(null_mut());

        REGISTER_ONCE.call_once(|| {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(popup_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                hbrBackground: null_mut(),
                lpszMenuName: null_mut(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            RegisterClassExW(&wc);
        });

        let total_h = PAD_Y * 2 + HEADER_H + (ITEMS.len() as i32) * ITEM_H + SEP_H;

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);

        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: std::mem::zeroed(),
            rcWork: std::mem::zeroed(),
            dwFlags: 0,
        };
        GetMonitorInfoW(hmon, &mut mi);
        let work = mi.rcWork;

        let x = (pt.x - POPUP_W / 2)
            .max(work.left + 8)
            .min(work.right - POPUP_W - 8);
        let y = if pt.y - total_h - 8 >= work.top {
            pt.y - total_h - 8
        } else {
            pt.y + 8
        }
        .min(work.bottom - total_h - 8);

        let state = Box::new(PopupState {
            header,
            hovered: None,
            on_select: Box::new(on_select),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            to_wide("").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            POPUP_W,
            total_h,
            null_mut(),
            null_mut(),
            hinstance,
            state_ptr as *mut _,
        );

        if hwnd.is_null() {
            drop(Box::from_raw(state_ptr));
            POPUP_OPEN.store(false, Ordering::SeqCst);
            return;
        }

        let round_pref = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&round_pref as *const u32) as *const _,
            size_of::<u32>() as u32,
        );
        let border_col: COLORREF = 0x00242424; // subtle #242424 hairline on Win11
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            (&border_col as *const COLORREF) as *const _,
            size_of::<COLORREF>() as u32,
        );

        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
